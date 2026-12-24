//! Settings → Shortcuts: every command with its keys, and the editor for them.
//!
//! The commands come from the registry (`crate::commands`) and the keys from
//! the merged map (`crate::keybindings`), so the page never shows a key the
//! keymap does not bind. A key is recorded by an interceptor, which sees it
//! before the shortcut it already is.

use std::sync::mpsc::{Receiver, TryRecvError};

use gpui::{Keystroke, KeystrokeEvent, OperatingSystem, Role};

use super::*;
use crate::commands::{self, Category, CommandId, CommandSpec, BINDINGS};
use crate::keybindings::{self, store, Changes, Check, Problem, ProblemKind, Reserved, Row};
use crate::platform::shortcuts as keys;
use crate::theme::tokens::{ButtonSize, DynamicSpacing, TextSize};
use crate::ui::a11y::announcer;
use crate::ui::banner::{Banner, BannerTone};
use crate::ui::button::{Button, ButtonVariant, IconButton};
use crate::ui::feedback::{empty_state, EmptyFill};
use crate::ui::field::page_search_field;
use crate::ui::kbd::chord_keycap;
use crate::ui::popover::PopoverExt as _;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum RecordTarget {
    Command(CommandId),
    /// Search by keys.
    Filter,
}

/// A change that takes keys from other commands, waiting for an answer.
#[derive(Clone, Debug)]
pub(super) struct Pending {
    pub id: CommandId,
    /// The key to add, or `None` to put the command's defaults back.
    pub chord: Option<String>,
    pub used_by: Vec<CommandId>,
    /// The keys in question, as labels.
    pub keys: String,
}

pub(super) struct ShortcutEditor {
    pub recording: Option<RecordTarget>,
    pub pending: Option<Pending>,
    /// Why the last key was turned down, already translated.
    pub refused: Option<String>,
    /// Show only the commands with this key. The search field's text and this
    /// clear each other.
    pub key_filter: Option<String>,
    /// Saves on their way to disk, read on the heartbeat.
    saves: Vec<Receiver<Result<(), String>>>,
    /// The last key the recorder took, until it is released: the system
    /// repeats a key that stays down, and by then it may be a shortcut.
    held: Option<Keystroke>,
    /// What was recorded last, and the focus it keeps.
    at: Option<RecordTarget>,
    focus: FocusHandle,
}

impl ShortcutEditor {
    pub(super) fn new(cx: &mut gpui::App) -> Self {
        Self {
            recording: None,
            pending: None,
            refused: None,
            key_filter: None,
            saves: Vec::new(),
            held: None,
            at: None,
            focus: cx.focus_handle(),
        }
    }

    /// Whether the recorder has this key: the other interceptors run after a
    /// key is stopped too, and must leave it alone.
    pub(super) fn takes(&self, keystroke: &Keystroke) -> bool {
        self.recording.is_some() || self.held.as_ref() == Some(keystroke)
    }
}

impl OrbitApp {
    // ── recording ────────────────────────────────────────────────────

    pub(super) fn start_recording(
        &mut self,
        target: RecordTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if target != RecordTarget::Filter && keybindings::active().unreadable.is_some() {
            return;
        }
        let editor = &mut self.shortcut_editor;
        editor.recording = Some(target);
        editor.at = Some(target);
        editor.pending = None;
        editor.refused = None;
        // Off the button: Enter and Space are keys to record now.
        window.focus(&editor.focus, cx);
        cx.notify();
    }

    pub(super) fn stop_recording(&mut self, cx: &mut Context<Self>) {
        let editor = &mut self.shortcut_editor;
        if editor.recording.take().is_some() {
            editor.refused = None;
            cx.notify();
        }
    }

    /// Drop everything half done: the page is being left.
    pub(super) fn leave_shortcut_editor(&mut self, cx: &mut Context<Self>) {
        self.stop_recording(cx);
        self.shortcut_editor.pending = None;
        self.shortcut_editor.at = None;
    }

    /// Esc on a question under a row answers no.
    pub(super) fn cancel_shortcut_change(&mut self, cx: &mut Context<Self>) -> bool {
        let asked = self.shortcut_page_open() && self.shortcut_editor.pending.take().is_some();
        if asked {
            cx.notify();
        }
        asked
    }

    fn shortcut_page_open(&self) -> bool {
        self.settings_open && self.settings_section == SettingsSection::Shortcuts
    }

    /// Every key, before anything else sees it.
    pub(super) fn intercept_recorded_key(
        &mut self,
        event: &KeystrokeEvent,
        cx: &mut Context<Self>,
    ) {
        if self.shortcut_editor.recording.is_some() && !self.shortcut_page_open() {
            self.leave_shortcut_editor(cx);
        }
        if !self.shortcut_editor.takes(&event.keystroke) {
            self.shortcut_editor.held = None;
            return;
        }
        cx.stop_propagation();
        if self.shortcut_editor.recording.is_some() {
            self.shortcut_editor.held = Some(event.keystroke.clone());
            self.record_keystroke(&event.keystroke, cx);
        }
    }

    /// A key or a modifier was released, so the next press is a new one. macOS
    /// does not report the release of a key pressed with ⌘, only ⌘'s own.
    pub(super) fn release_recorded_key(&mut self) {
        self.shortcut_editor.held = None;
    }

    fn record_keystroke(&mut self, keystroke: &Keystroke, cx: &mut Context<Self>) {
        let Some(target) = self.shortcut_editor.recording else {
            return;
        };
        if keystroke.key == "escape" && !keystroke.modifiers.modified() {
            self.stop_recording(cx);
            return;
        }
        let os = cx.platform_info().os;
        let Some(chord) = keybindings::chord_of(keystroke, os) else {
            return;
        };
        let id = match target {
            RecordTarget::Command(id) => id,
            RecordTarget::Filter => {
                self.stop_recording(cx);
                self.shortcut_filter.update(cx, |input, cx| input.clear(cx));
                self.shortcut_editor.key_filter = Some(chord);
                cx.notify();
                return;
            }
        };
        let active = keybindings::active();
        match keybindings::check(id, &chord, &active.rows, &Reserved::new(cx), os) {
            Check::Ok => {
                self.stop_recording(cx);
                self.change_shortcuts(
                    |changes| keybindings::add(changes, id, &chord, &[], os),
                    cx,
                );
            }
            Check::Same => self.stop_recording(cx),
            Check::UsedBy(used_by) => {
                self.stop_recording(cx);
                self.shortcut_editor.pending = Some(Pending {
                    id,
                    keys: keys::label(&chord),
                    chord: Some(chord),
                    used_by,
                });
            }
            Check::Reserved => {
                self.shortcut_editor.refused =
                    Some(tr!("shortcut.reserved", keys = keys::label(&chord)));
            }
            Check::NeedsModifier => self.shortcut_editor.refused = Some(needs_modifier()),
        }
        cx.notify();
    }

    // ── changing ─────────────────────────────────────────────────────

    /// Put the change in force now and save it, in the order it was asked for.
    fn change_shortcuts(&mut self, edit: impl FnOnce(&mut Changes), cx: &mut Context<Self>) {
        let active = keybindings::active();
        if active.unreadable.is_some() {
            return;
        }
        self.shortcut_editor.pending = None;
        let mut changes = active.changes.clone();
        edit(&mut changes);
        let ids: std::collections::BTreeSet<CommandId> =
            active.changes.keys().chain(changes.keys()).copied().collect();
        let edited: Vec<_> = ids
            .into_iter()
            .filter(|id| active.changes.get(id) != changes.get(id))
            .map(|id| (id, changes.get(&id).cloned()))
            .collect();
        if edited.is_empty() {
            return;
        }
        keybindings::apply(changes, cx);
        let path = store::path();
        let save = crate::small_store::ask(move || store::save(&path, edited));
        self.shortcut_editor.saves.push(save);
        cx.notify();
    }

    fn reset_shortcut(&mut self, id: CommandId, cx: &mut Context<Self>) {
        self.stop_recording(cx);
        let os = cx.platform_info().os;
        let rows = &keybindings::active().rows;
        let used_by = keybindings::reset_conflicts(id, rows, os);
        if used_by.is_empty() {
            self.change_shortcuts(|changes| keybindings::reset(changes, id, &[], os), cx);
            return;
        }
        let mut taken: Vec<String> = BINDINGS
            .iter()
            .filter(|binding| binding.id == id)
            .map(|binding| keys::label(binding.chord))
            .filter(|label| {
                rows.iter()
                    .any(|row| used_by.contains(&row.id) && keys::label(&row.chord) == *label)
            })
            .collect();
        taken.dedup();
        self.shortcut_editor.pending = Some(Pending {
            id,
            chord: None,
            used_by,
            keys: taken.join(", "),
        });
        cx.notify();
    }

    fn replace_shortcut(&mut self, cx: &mut Context<Self>) {
        let Some(pending) = self.shortcut_editor.pending.take() else {
            return;
        };
        let os = cx.platform_info().os;
        self.change_shortcuts(
            |changes| match &pending.chord {
                Some(chord) => {
                    keybindings::add(changes, pending.id, chord, &pending.used_by, os)
                }
                None => keybindings::reset(changes, pending.id, &pending.used_by, os),
            },
            cx,
        );
    }

    pub(super) fn reset_all_shortcuts(&mut self, cx: &mut Context<Self>) {
        self.leave_shortcut_editor(cx);
        keybindings::clear(cx);
        let path = store::path();
        let save = crate::small_store::ask(move || store::reset_all(&path));
        self.shortcut_editor.saves.push(save);
        cx.notify();
    }

    /// Heartbeat: say when a change did not reach the file.
    pub(super) fn tick_shortcut_saves(&mut self, cx: &mut Context<Self>) {
        let mut failed = Vec::new();
        self.shortcut_editor.saves.retain(|save| match save.try_recv() {
            Ok(saved) => {
                failed.extend(saved.err());
                false
            }
            Err(error) => error == TryRecvError::Empty,
        });
        for error in failed {
            self.toast_error(tr!("shortcut.not_saved", error = error));
            cx.notify();
        }
    }

    // ── the page ─────────────────────────────────────────────────────

    /// Reset all, in the page's header while there is something to reset.
    pub(super) fn shortcuts_header_action(
        &self,
        theme: Theme,
        this: Entity<OrbitApp>,
    ) -> Option<AnyElement> {
        let active = keybindings::active();
        if active.changes.is_empty() && active.problems.is_empty() && active.unreadable.is_none() {
            return None;
        }
        Some(
            Button::new("shortcuts-reset-all", ButtonVariant::Secondary)
                .size(ButtonSize::Large)
                .label(tr!("shortcut.reset_all"))
                .on_click(&theme, move |_, _, cx| {
                    this.update(cx, |app, cx| {
                        app.stop_recording(cx);
                        app.request_confirm(confirm_ui::PendingConfirm::ResetShortcuts, cx)
                    });
                })
                .focusable()
                .tab_stop(true)
                .debug_selector(|| "shortcuts-reset-all".into())
                .into_any_element(),
        )
    }

    /// Search by name, or by pressing the keys.
    pub(super) fn shortcuts_toolbar(&self, theme: Theme, this: Entity<OrbitApp>) -> AnyElement {
        let editor = &self.shortcut_editor;
        let recording = editor.recording == Some(RecordTarget::Filter);
        let keys = editor.key_filter.as_ref().map(|chord| {
            let this = this.clone();
            div()
                .flex_none()
                .flex()
                .items_center()
                .gap(DynamicSpacing::Base04.px(&theme))
                .child(chord_keycap(keys::label(chord), DynamicSpacing::Base06, &theme))
                .child(
                    IconButton::new("shortcuts-clear-keys", "icons/x.svg")
                        .size(ButtonSize::Compact)
                        .ink(theme.text_muted)
                        .tip(tr!("common.clear"))
                        .on_click(&theme, move |_, _, cx| {
                            this.update(cx, |app, cx| {
                                app.stop_recording(cx);
                                app.shortcut_editor.key_filter = None;
                                cx.notify();
                            });
                        })
                        .focusable()
                        .tab_stop(true)
                        .debug_selector(|| "shortcuts-clear-keys".into()),
                )
                .into_any_element()
        });
        let trailing = if recording {
            Some(recorder(&theme, &this))
        } else {
            keys
        };
        let by_keys = IconButton::new("shortcuts-search-keys", "icons/keyboard.svg")
            .size(ButtonSize::Medium)
            .open(recording)
            .tip(tr!("shortcut.search_by_keys"))
            .on_click(&theme, move |_, window, cx| {
                this.update(cx, |app, cx| app.start_recording(RecordTarget::Filter, window, cx));
            })
            .focusable()
            .tab_stop(true)
            .debug_selector(|| "shortcuts-search-keys".into());
        div()
            .id("shortcuts-toolbar")
            .w_full()
            .when(editor.at == Some(RecordTarget::Filter), |bar| {
                bar.role(Role::Group)
                    .aria_label(tr!("shortcut.search_by_keys"))
                    .track_focus(&editor.focus)
            })
            .child(
                page_search_field(self.shortcut_filter.clone(), &theme)
                    .w_full()
                    .children(trailing)
                    .child(by_keys),
            )
            .into_any_element()
    }

    /// The search field's text, lowercased, or the keys searched for.
    fn shortcut_search(&self, cx: &gpui::App) -> Search {
        match &self.shortcut_editor.key_filter {
            Some(chord) => Search::Keys(chord.clone(), cx.platform_info().os),
            None => Search::Text(self.shortcut_filter.read(cx).text().trim().to_lowercase()),
        }
    }

    /// Every command, grouped by the surface it acts on. The composer's
    /// text-entry keys are not commands; they are listed literally, because
    /// their labels depend on live preferences.
    pub(super) fn shortcut_rows(
        &self,
        theme: Theme,
        this: &Entity<OrbitApp>,
        cx: &gpui::App,
    ) -> Vec<AnyElement> {
        let active = keybindings::active();
        let search = self.shortcut_search(cx);
        let mut found = false;
        let mut rows: Vec<AnyElement> = Vec::new();
        if active.unreadable.is_some() {
            rows.push(
                Banner::note(BannerTone::Error, tr!("shortcut.unreadable"), &theme)
                    .debug_selector(|| "shortcuts-unreadable".into())
                    .into_any_element(),
            );
        }
        if !active.problems.is_empty() {
            let entries: Vec<String> = active.problems.iter().map(describe).collect();
            let text = tr!(
                "shortcut.skipped",
                count = entries.len(),
                entries = entries.join("\n")
            );
            rows.push(
                Banner::note(BannerTone::Warning, text, &theme)
                    .debug_selector(|| "shortcuts-skipped".into())
                    .into_any_element(),
            );
        }
        let editable = active.unreadable.is_none();
        for category in Category::ORDER {
            let section: Vec<AnyElement> = commands::COMMANDS
                .iter()
                .filter(|spec| spec.category == category && search.finds(spec, &active.rows))
                .map(|spec| self.command_row(theme, this, spec, editable))
                .collect();
            if !section.is_empty() {
                found = true;
                rows.push(self.settings_section(theme, &tr!(category.group_key()), section));
            }
            if category == Category::Agent {
                let section = self.composer_shortcut_section(theme, &search);
                found |= section.is_some();
                rows.extend(section);
            }
        }
        if !found {
            rows.push(
                div()
                    .debug_selector(|| "shortcuts-none".into())
                    .child(empty_state(
                        theme,
                        "icons/keyboard.svg",
                        &tr!("shortcut.no_match"),
                        None,
                        EmptyFill::Grow,
                    ))
                    .into_any_element(),
            );
        }
        // Last and out of the flow, so it takes no gap between sections.
        rows.push(announcer("shortcut-status", self.shortcut_status()).into_any_element());
        rows
    }

    /// What the row being edited says, for a screen reader.
    fn shortcut_status(&self) -> String {
        let editor = &self.shortcut_editor;
        match (&editor.pending, &editor.refused, editor.recording) {
            (Some(pending), ..) => pending.question(),
            (_, Some(reason), _) => reason.clone(),
            (_, _, Some(_)) => tr!("shortcut.recording"),
            _ => String::new(),
        }
    }

    fn command_row(
        &self,
        theme: Theme,
        this: &Entity<OrbitApp>,
        spec: &'static CommandSpec,
        editable: bool,
    ) -> AnyElement {
        let id = spec.id;
        let title = tr!(spec.title_key);
        let editor = &self.shortcut_editor;
        // A command nothing can be done to shows its keys as they are named.
        let fixed = !editable || keybindings::is_fixed(id, "");
        let control = if fixed {
            keycaps(&spec.shortcuts(), &theme)
        } else {
            self.shortcut_controls(theme, this, id, &title)
        };
        let recording = editor.recording == Some(RecordTarget::Command(id));
        let line = match &editor.pending {
            Some(pending) if pending.id == id => Some(pending_line(pending, &theme, this)),
            _ => editor
                .refused
                .as_ref()
                .filter(|_| recording)
                .map(|reason| Banner::note(BannerTone::Warning, reason.clone(), &theme)),
        };
        div()
            .id(format!("shortcut-row-{id:?}"))
            .debug_selector(move || format!("shortcut-row-{id:?}"))
            .w_full()
            .flex()
            .flex_col()
            .when(editor.at == Some(RecordTarget::Command(id)), |row| {
                row.role(Role::Group)
                    .aria_label(title.clone())
                    .track_focus(&editor.focus)
            })
            .child(self.setting_row(theme, &title, None, None, Some(control)))
            .children(line.map(|line| {
                line.mx(DynamicSpacing::Base16.px(&theme))
                    .mb(DynamicSpacing::Base12.px(&theme))
                    .debug_selector(move || format!("shortcut-line-{id:?}"))
            }))
            .into_any_element()
    }

    /// The keys with their ×, then Reset on a changed command, then +.
    fn shortcut_controls(
        &self,
        theme: Theme,
        this: &Entity<OrbitApp>,
        id: CommandId,
        title: &str,
    ) -> AnyElement {
        let chords = commands::chords(id);
        let none = chords.is_empty();
        let caps = chords.into_iter().enumerate().map(|(ix, chord)| {
            let label = keys::label(&chord);
            let name = format!("shortcut-remove-{id:?}-{ix}");
            let remove = (!keybindings::is_fixed(id, &chord)).then(|| {
                let this = this.clone();
                IconButton::new(SharedString::from(name.clone()), "icons/x.svg")
                    .size(ButtonSize::Compact)
                    .ink(theme.text_muted)
                    .tip(tr!("shortcut.remove", keys = label.clone(), command = title))
                    .on_click(&theme, move |_, _, cx| {
                        this.update(cx, |app, cx| {
                            app.stop_recording(cx);
                            let os = cx.platform_info().os;
                            app.change_shortcuts(
                                |changes| keybindings::remove(changes, id, &chord, os),
                                cx,
                            );
                        });
                    })
                    .focusable()
                    .tab_stop(true)
                    .debug_selector(move || name)
            });
            div()
                .flex()
                .items_center()
                .gap(DynamicSpacing::Base04.px(&theme))
                .child(chord_keycap(label, DynamicSpacing::Base06, &theme))
                .children(remove)
        });
        let changed = commands::is_changed(id).then(|| {
            let this = this.clone();
            div()
                .flex()
                .items_center()
                .gap(DynamicSpacing::Base04.px(&theme))
                .child(
                    div()
                        .text_size(TextSize::Small.px(&theme))
                        .text_color(theme.text_muted)
                        .child(tr!("shortcut.changed")),
                )
                .child(
                    Button::new(format!("shortcut-reset-{id:?}"), ButtonVariant::Ghost)
                        .label(tr!("shortcut.reset"))
                        .tip(title.to_string())
                        .on_click(&theme, move |_, _, cx| {
                            this.update(cx, |app, cx| app.reset_shortcut(id, cx));
                        })
                        .focusable()
                        .tab_stop(true)
                        .debug_selector(move || format!("shortcut-reset-{id:?}")),
                )
        });
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .justify_end()
            .gap(DynamicSpacing::Base08.px(&theme))
            .children(caps)
            .children(changed)
            .child(self.add_control(theme, this, id, title, none))
            .into_any_element()
    }

    /// +, or its name while the command has no keys, or the recorder.
    fn add_control(
        &self,
        theme: Theme,
        this: &Entity<OrbitApp>,
        id: CommandId,
        title: &str,
        named: bool,
    ) -> AnyElement {
        let target = RecordTarget::Command(id);
        if self.shortcut_editor.recording == Some(target) {
            return recorder(&theme, this);
        }
        let this = this.clone();
        let start = move |_: &gpui::ClickEvent, window: &mut Window, cx: &mut gpui::App| {
            this.update(cx, |app, cx| app.start_recording(target, window, cx));
        };
        let name = format!("shortcut-add-{id:?}");
        let tip = tr!("shortcut.add_for", command = title);
        let button = if named {
            Button::new(name.clone(), ButtonVariant::Ghost)
                .icon("icons/plus.svg")
                .label(tr!("shortcut.add"))
                .tip(tip)
                .on_click(&theme, start)
        } else {
            IconButton::new(SharedString::from(name.clone()), "icons/plus.svg")
                .size(ButtonSize::Medium)
                .tip(tip)
                .on_click(&theme, start)
        };
        button
            .focusable()
            .tab_stop(true)
            .debug_selector(move || name)
            .into_any_element()
    }

    /// The composer's text-entry conventions — not commands, so kept out of
    /// the registry — with the live send-mode labels the preference drives.
    fn composer_shortcut_section(&self, theme: Theme, search: &Search) -> Option<AnyElement> {
        let row = |title: String, labels: &[String]| {
            search.finds_row(&title, labels).then(|| {
                self.setting_row(theme, &title, None, None, Some(keycaps(labels, &theme)))
            })
        };
        let mode = theme.ui.composer_send_mode;
        let running = |mode: SendMode| tr!("shortcut.send_while_running", mode = mode.label());
        let rows: Vec<AnyElement> = [
                row(tr!("shortcut.send_idle"), &[keys::label(keys::SEND)]),
                row(
                    running(SendMode::FollowUp),
                    &[SendMode::FollowUp.shortcut_label(mode).to_string()],
                ),
                row(
                    running(SendMode::Steer),
                    &[
                        SendMode::Steer.shortcut_label(mode).to_string(),
                        keys::label(keys::STEER),
                    ],
                ),
                row(tr!("shortcut.newline"), &[keys::label(keys::NEWLINE)]),
                row(tr!("shortcut.accept"), &[keys::label(keys::ACCEPT)]),
                row(tr!("shortcut.stop"), &[keys::label(keys::STOP)]),
        ]
        .into_iter()
        .flatten()
        .collect();
        (!rows.is_empty())
            .then(|| self.settings_section(theme, &tr!("shortcut.group_composer"), rows))
    }
}

enum Search {
    Text(String),
    Keys(String, OperatingSystem),
}

impl Search {
    fn finds(&self, spec: &CommandSpec, rows: &[Row]) -> bool {
        match self {
            Self::Text(needle) => {
                spec.keywords.contains(needle)
                    || std::iter::once(spec.title_key)
                        .chain(spec.alt_title_key)
                        .any(|key| tr!(key).to_lowercase().contains(needle))
            }
            Self::Keys(chord, os) => rows
                .iter()
                .any(|row| row.id == spec.id && keybindings::same_key(&row.chord, chord, *os)),
        }
    }

    /// The same for a row that is no command.
    fn finds_row(&self, title: &str, labels: &[String]) -> bool {
        match self {
            Self::Text(needle) => title.to_lowercase().contains(needle),
            Self::Keys(chord, _) => labels.contains(&keys::label(chord)),
        }
    }
}

impl Pending {
    fn question(&self) -> String {
        let commands: Vec<String> = self
            .used_by
            .iter()
            .map(|id| commands::title(*id, false))
            .collect();
        tr!(
            "shortcut.used_by",
            keys = self.keys.clone(),
            commands = commands.join(", ")
        )
    }
}

fn needs_modifier() -> String {
    // ⌘ here, the Windows or Super key elsewhere.
    tr!("shortcut.needs_modifier", modifier = keys::label("cmd"))
}

/// A skipped entry of the file: its name, and what is wrong with it.
fn describe(problem: &Problem) -> String {
    let entry = &problem.entry;
    let reason = match &problem.kind {
        ProblemKind::UnknownCommand | ProblemKind::BadShape => return entry.clone(),
        ProblemKind::BadKey(text) => return format!("{entry}: “{text}”"),
        ProblemKind::Fixed(chord) => tr!("shortcut.reserved", keys = keys::label(chord)),
        ProblemKind::NeedsModifier(chord) => {
            format!("{}. {}", keys::label(chord), needs_modifier())
        }
        ProblemKind::Taken { chord, by } => tr!(
            "shortcut.used_by",
            keys = keys::label(chord),
            commands = commands::title(*by, false)
        ),
    };
    format!("{entry}: {reason}")
}

fn keycaps(labels: &[String], theme: &Theme) -> AnyElement {
    div()
        .flex()
        .items_center()
        .gap(DynamicSpacing::Base04.px(theme))
        .children(
            labels
                .iter()
                .map(|label| chord_keycap(label.clone(), DynamicSpacing::Base06, theme)),
        )
        .into_any_element()
}

/// The box that waits for a key. A click anywhere else ends the wait.
fn recorder(theme: &Theme, this: &Entity<OrbitApp>) -> AnyElement {
    let this = this.clone();
    div()
        .debug_selector(|| "shortcut-recorder".into())
        .h(ButtonSize::Medium.height(theme))
        .px(DynamicSpacing::Base08.px(theme))
        .flex()
        .items_center()
        .rounded(crate::theme::tokens::Radius::Small.px(theme))
        .border_1()
        .border_color(theme.focus_ring)
        .text_size(TextSize::Small.px(theme))
        .text_color(theme.text_secondary)
        .child(tr!("shortcut.recording"))
        .dismiss_on_outside(move |_, _, cx| {
            this.update(cx, |app, cx| app.stop_recording(cx));
        })
        .into_any_element()
}

/// The question under a row, with its answers.
fn pending_line(pending: &Pending, theme: &Theme, this: &Entity<OrbitApp>) -> gpui::Div {
    let id = pending.id;
    let answer = |name: &str, label: String, variant, act: fn(&mut OrbitApp, &mut Context<OrbitApp>)| {
        let this = this.clone();
        let name = format!("shortcut-{name}-{id:?}");
        Button::new(name.clone(), variant)
            .label(label)
            .on_click(theme, move |_, _, cx| this.update(cx, act))
            .focusable()
            .tab_stop(true)
            .debug_selector(move || name)
    };
    Banner::note(BannerTone::Warning, pending.question(), theme)
        .items_center()
        .child(answer(
            "cancel",
            tr!("view.cancel"),
            ButtonVariant::Ghost,
            |app, cx| {
                app.cancel_shortcut_change(cx);
            },
        ))
        .child(answer(
            "replace",
            tr!("shortcut.replace"),
            ButtonVariant::Secondary,
            OrbitApp::replace_shortcut,
        ))
}
