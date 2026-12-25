//! Session details: the branch's pull request and the access mode in force.
//!
//! The pull request is the Git page's own reading ([`GitPanel::branch_pull_view`]),
//! so the two surfaces always agree.
//!
//! [`GitPanel::branch_pull_view`]: crate::git_panel::GitPanel::branch_pull_view

use super::session::{SESSION_DETAILS_ROW_H, SESSION_DETAILS_TEXT};
use super::*;
use gpui::{Div, Stateful};

use crate::gh::GhPull;
use crate::git_panel::branch_pull::{
    pull_blocker, pull_checks, pull_merge, pull_state, BranchPullView,
};
use crate::git_panel::review_parts;
use crate::theme::tokens::{context_menu, picker, popover, ButtonSize, DynamicSpacing, IconSize};
use crate::ui::button::{Button, ButtonVariant, IconButton};
use crate::ui::popover::{dropdown_below, popover_picker, DropdownAlign, PopoverExt};
use crate::ui::prelude::*;
use crate::ui::row::{list_row, picker_entry, RowState};

/// What a button, the row or its menu does.
#[derive(Clone)]
enum PullAction {
    Open(u64),
    Browse(String),
    CopyLink(String),
    Create,
    Retry,
}

impl OrbitApp {
    /// Bring the panel's pull request up to date, if the panel is open.
    /// `opened` is the reader opening it; anything else is background work and
    /// follows the background GitHub checks setting. Inside the throttle that
    /// work is put off, not dropped, so a pull request the agent just opened
    /// still shows up; it asks here again when due, as the panel may have
    /// closed or the setting changed by then.
    pub(super) fn refresh_details_pull(&mut self, opened: bool, cx: &mut Context<Self>) {
        if !self.session_details_open
            || self.remote.is_some()
            || !(opened || self.git_activity_store.github_checks)
        {
            return;
        }
        let Some(branch) = self.branch.as_ref().map(|branch| branch.name.clone()) else {
            return;
        };
        let wait = self.git_panel.read(cx).branch_pull_wait(&branch);
        if wait.is_zero() {
            self.git_panel
                .update(cx, |panel, cx| panel.refresh_branch_pull(branch, false, cx));
        } else if self.git_activity_store.github_checks && self.details_pull_timer.is_none() {
            self.details_pull_timer = Some(cx.spawn(async move |this, cx| {
                cx.background_executor().timer(wait).await;
                let _ = this.update(cx, |app, cx| {
                    app.details_pull_timer = None;
                    app.refresh_details_pull(false, cx);
                });
            }));
        }
    }

    /// The access mode this session runs under. A remote host's launch script
    /// pins Supervised, whatever this Mac's mode is.
    pub(super) fn session_access_mode(&self) -> AccessMode {
        if self.remote.is_some() {
            AccessMode::Supervised
        } else {
            self.access_mode
        }
    }

    /// Whether commands on this Mac run confined: the switch is on and the
    /// extension that does it is installed.
    pub(super) fn sandbox_active(&self) -> bool {
        self.sandbox_on && crate::sandbox::supported() && self.extensions.guard().is_some()
    }

    /// Whether this session's commands do. A remote host has no sandbox yet.
    pub(super) fn session_sandboxed(&self) -> bool {
        self.remote.is_none() && self.sandbox_active()
    }

    /// The access mode with what the sandbox adds to it, for this session.
    pub(super) fn access_label(&self) -> String {
        let mode = self.session_access_mode().label();
        if !self.session_sandboxed() {
            mode
        } else if self.execution.sandbox_failed {
            tr!("sandbox.mode_failed", mode = mode)
        } else {
            tr!("sandbox.mode_on", mode = mode)
        }
    }

    pub(super) fn access_row(&self, theme: Theme) -> Stateful<Div> {
        let mode = self.session_access_mode();
        let tip = match &self.remote {
            Some(host) => tr!("remote.access_chip_tip", host = host.name.clone()),
            None if self.session_sandboxed() && self.execution.sandbox_failed => {
                tr!("sandbox.failed_hint")
            }
            None => mode.description_in(self.session_sandboxed()),
        };
        Self::details_row(
            "sess-access",
            mode.icon(),
            tr!("session.access"),
            Some(self.access_label()),
            theme,
        )
        .debug_selector(|| "sess-access".into())
        .tip(tip)
    }

    fn details_pull<'a>(&self, cx: &'a Context<Self>) -> BranchPullView<'a> {
        if self.remote.is_some() {
            return BranchPullView::Hidden;
        }
        let branch = self.branch.as_ref().map(|branch| branch.name.as_str());
        self.git_panel.read(cx).branch_pull_view(branch)
    }

    /// Whether Changes has a pull request to show.
    pub(super) fn details_pull_found(&self, cx: &Context<Self>) -> bool {
        matches!(self.details_pull(cx), BranchPullView::Found(_))
    }

    /// What pushing would be called, while this branch has commits its
    /// upstream lacks. A branch without an upstream counts only on GitHub and
    /// without a pull request: elsewhere there may be nowhere to push it.
    pub(super) fn details_push_label(&self, cx: &Context<Self>) -> Option<String> {
        match self.branch.as_ref()?.ahead_behind {
            Some((ahead, _)) => (ahead > 0).then(|| tr!("git_panel.push")),
            None => matches!(self.details_pull(cx), BranchPullView::None { .. })
                .then(|| tr!("git_panel.publish_branch")),
        }
    }

    /// The pull request's place in Changes, or `None` where there is nothing
    /// to say.
    pub(super) fn pull_block(&self, theme: Theme, cx: &Context<Self>) -> Option<Div> {
        let view = self.details_pull(cx);
        let line = |text: String, tip: Option<String>, action: Option<PullAction>| {
            div()
                .min_h(theme.ui_px(SESSION_DETAILS_ROW_H))
                .px(DynamicSpacing::Base12.px(&theme))
                .py(DynamicSpacing::Base04.px(&theme))
                .flex()
                .items_center()
                .gap(DynamicSpacing::Base12.px(&theme))
                .child(icon(
                    "icons/git-pull-request.svg",
                    IconSize::Medium.px(&theme),
                    theme.text_muted,
                ))
                .child(
                    div()
                        .id("sess-pull-note")
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .when_some(tip, |note, tip| note.tip(tip))
                        .child(Self::details_meta_left(text, theme)),
                )
                .children(action.map(|action| self.pull_button(action, theme, cx)))
                .into_any_element()
        };
        let row = match &view {
            BranchPullView::Hidden => return None,
            BranchPullView::Loading => line(tr!("git_panel.loading"), None, None),
            BranchPullView::Missing => line(
                tr!("git_panel.gh_missing_title"),
                Some(tr!("git_panel.gh_missing_body")),
                Some(PullAction::Retry),
            ),
            BranchPullView::SignedOut => line(
                tr!("git_panel.gh_auth_title"),
                Some(tr!("session.pull_sign_in_hint")),
                Some(PullAction::Retry),
            ),
            BranchPullView::Failed(error) => line(
                tr!("session.pull_read_failed"),
                Some(error.trim().to_string()),
                Some(PullAction::Retry),
            ),
            BranchPullView::None { can_create } => line(
                tr!("session.pull_none"),
                None,
                can_create.then_some(PullAction::Create),
            ),
            BranchPullView::Found(pull) => self.pull_row(pull, theme, cx),
        };
        let auto_fix = match view {
            BranchPullView::Found(pull) => self.auto_fix_row(pull, theme, cx),
            _ => None,
        };
        Some(
            div()
                .debug_selector(|| "sess-pull".into())
                .child(row)
                .children(auto_fix),
        )
    }

    /// The pull request on two lines: its title, then its number, size and how
    /// far its checks are. A third line appears only while something blocks
    /// it; the rest is in the tooltip. A click opens it on the Git page.
    fn pull_row(&self, pull: &GhPull, theme: Theme, cx: &Context<Self>) -> AnyElement {
        let (state, color, glyph) = pull_state(pull, theme);
        let number = pull.number;
        let mut facts = vec![pull.title.clone(), state.clone()];
        let checks = pull_checks(pull, theme);
        if pull.is_open() {
            let named = [
                (tr!("git_panel.checks"), checks.clone()),
                (tr!("git_panel.review"), review_parts(pull, theme)),
                (tr!("git_panel.merge"), pull_merge(pull, theme)),
            ];
            facts.extend(
                named
                    .into_iter()
                    .filter_map(|(name, status)| Some(format!("{name}: {}", status?.0))),
            );
        }
        // Under the title, past the glyph.
        let under = || {
            div()
                .pl(IconSize::Medium.px(&theme) + DynamicSpacing::Base12.px(&theme))
                .flex()
                .items_center()
                .gap(DynamicSpacing::Base08.px(&theme))
        };
        let figure = |id: &'static str, text: String, ink: Hsla| {
            div()
                .flex_none()
                .text_color(ink)
                .child(crate::ui::text::number(id, text))
        };
        let exact = crate::usage::format::exact;
        let title = div()
            .flex()
            .items_center()
            .gap(DynamicSpacing::Base12.px(&theme))
            .child(icon(glyph, IconSize::Medium.px(&theme), color))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_color(theme.text_primary)
                    .child(pull.title.clone()),
            )
            .child(self.pull_more(pull, theme, cx));
        let summary = under()
            .flex_wrap()
            .child(
                div()
                    .flex_none()
                    .text_color(theme.text_muted)
                    .child(format!("#{number}")),
            )
            // An open pull request says so with its glyph; any other state is
            // worth a word.
            .when(!pull.is_open() || pull.is_draft, |line| {
                line.child(div().flex_none().text_color(color).child(state))
            })
            .child(figure("sess-pull-add", format!("+{}", exact(pull.additions)), theme.success))
            .child(figure("sess-pull-remove", format!("−{}", exact(pull.deletions)), theme.error))
            .children(checks.filter(|_| pull.is_open()).map(|(_, ink, glyph)| {
                let (done, total) = pull.checks_progress();
                div()
                    .debug_selector(|| "sess-pull-checks".into())
                    .flex_none()
                    .ml_auto()
                    .flex()
                    .items_center()
                    .gap(DynamicSpacing::Base06.px(&theme))
                    .text_color(theme.text_muted)
                    .child(icon(glyph, IconSize::XSmall.px(&theme), ink))
                    .child(crate::ui::text::number("sess-pull-progress", format!("{done}/{total}")))
            }));
        let blocker = pull_blocker(pull, theme).map(|(text, ink, glyph)| {
            under()
                .debug_selector(|| "sess-pull-blocker".into())
                .child(icon(glyph, IconSize::XSmall.px(&theme), ink))
                .child(div().min_w_0().truncate().text_color(ink).child(text))
        });
        let this = cx.entity();
        let row = div()
            .id("sess-pull-row")
            .debug_selector(|| "sess-pull-row".into())
            .px(DynamicSpacing::Base12.px(&theme))
            .py(DynamicSpacing::Base04.px(&theme))
            .flex()
            .flex_col()
            .text_size(SESSION_DETAILS_TEXT.px(&theme))
            .tip(facts.join("\n"))
            .child(title)
            .child(summary)
            .children(blocker)
            .on_click(move |_, _, cx| {
                this.update(cx, |app, cx| {
                    // The click that closed the menu only closes it.
                    if !app.menu_dismissed_at.swallows() {
                        app.run_pull_action(PullAction::Open(number), cx);
                    }
                });
            });
        list_row(row, "sess-pull-row", RowState::Rest, &theme)
    }

    /// The row's "…" button and its menu.
    fn pull_more(&self, pull: &GhPull, theme: Theme, cx: &Context<Self>) -> Div {
        let number = pull.number;
        let open = self.details_pull_menu == Some(number);
        let menu = open.then(|| self.pull_menu(pull, theme, cx));
        let this = cx.entity();
        // A press here is the button's, not the row's.
        div()
            .flex_none()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                IconButton::new("sess-pull-more", "icons/more.svg")
                    .size(ButtonSize::Compact)
                    .open(open)
                    .tip(tr!("sidebar.more_actions"))
                    .on_mouse_up(&theme, move |_, _, cx| {
                        cx.stop_propagation();
                        this.update(cx, |app, cx| {
                            if app.menu_dismissed_at.swallows() {
                                return;
                            }
                            app.details_pull_menu =
                                (app.details_pull_menu != Some(number)).then_some(number);
                            cx.notify();
                        });
                    })
                    .relative()
                    .debug_selector(|| "sess-pull-more".into())
                    .children(menu),
            )
    }

    fn pull_menu(&self, pull: &GhPull, theme: Theme, cx: &Context<Self>) -> AnyElement {
        let theme = theme.for_floating();
        let this = cx.entity();
        let mut entries = vec![(
            "sess-pull-open",
            "icons/git-pull-request.svg",
            tr!("session.pull_open"),
            PullAction::Open(pull.number),
        )];
        if !pull.url.is_empty() {
            entries.push((
                "sess-pull-browse",
                "icons/github.svg",
                tr!("git_panel.open_on_github"),
                PullAction::Browse(pull.url.clone()),
            ));
            entries.push((
                "sess-pull-copy",
                "icons/copy.svg",
                tr!("session.pull_copy_link"),
                PullAction::CopyLink(pull.url.clone()),
            ));
        }
        entries.push((
            "sess-pull-refresh",
            "icons/refresh.svg",
            tr!("common.refresh"),
            PullAction::Retry,
        ));
        let rows = entries.into_iter().map(|(id, glyph, label, action)| {
            let this = this.clone();
            let row = picker_entry(div().id(id), &theme)
                .debug_selector(move || id.into())
                .h(picker::entry_height(&theme))
                .flex_none()
                .cursor_pointer()
                .child(icon(glyph, context_menu::ICON.px(&theme), theme.text_muted))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_color(theme.text_secondary)
                        .child(label),
                )
                .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                    cx.stop_propagation();
                    this.update(cx, |app, cx| app.run_pull_action(action.clone(), cx));
                });
            crate::motion::hover(row, id, &theme, crate::motion::Hover::wash(&theme))
        });
        let dismiss = this.clone();
        let popup = popover_picker(div(), &theme)
            .debug_selector(|| "sess-pull-menu".into())
            .min_w(context_menu::MIN_WIDTH)
            .dismiss_on_outside(move |_, _, cx| {
                dismiss.update(cx, |app, cx| {
                    app.menu_dismissed_at.arm();
                    app.details_pull_menu = None;
                    cx.notify();
                })
            })
            .child(
                div()
                    .py(picker::list_padding_y(&theme))
                    .flex()
                    .flex_col()
                    .children(rows),
            );
        dropdown_below(
            DropdownAlign::End,
            popover::MENU_OFFSET,
            popup,
            "sess-pull-menu-in",
            &theme,
        )
    }

    fn pull_button(&self, action: PullAction, theme: Theme, cx: &Context<Self>) -> AnyElement {
        let (id, label) = match action {
            PullAction::Create => ("sess-pull-create", tr!("git_panel.create_pr")),
            _ => ("sess-pull-retry", tr!("common.retry")),
        };
        let this = cx.entity();
        Button::keyed(gpui::ElementId::Name(id.into()), ButtonVariant::Secondary)
            .label(label)
            .on_click(&theme, move |_, _, cx| {
                this.update(cx, |app, cx| app.run_pull_action(action.clone(), cx));
            })
            .debug_selector(move || id.to_string())
            .into_any_element()
    }

    fn run_pull_action(&mut self, action: PullAction, cx: &mut Context<Self>) {
        self.details_pull_menu = None;
        match action {
            PullAction::Browse(url) => cx.open_url(&url),
            PullAction::CopyLink(url) => {
                cx.write_to_clipboard(ClipboardItem::new_string(url));
                self.toast_success(tr!("common.copied"));
            }
            PullAction::Open(number) => {
                self.open_git(cx);
                self.git_panel
                    .update(cx, |panel, cx| panel.open_branch_pull(number, cx));
            }
            PullAction::Create => {
                self.open_git(cx);
                self.git_panel
                    .update(cx, |panel, cx| panel.create_branch_pull(cx));
            }
            PullAction::Retry => {
                if let Some(branch) = self.branch.as_ref().map(|branch| branch.name.clone()) {
                    self.git_panel
                        .update(cx, |panel, cx| panel.refresh_branch_pull(branch, true, cx));
                }
            }
        }
        cx.notify();
    }
}
