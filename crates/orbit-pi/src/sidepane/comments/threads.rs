//! Threads as the reader sees them: the card with its comments, reply and
//! state, the **Not in this view** section above the diff, and the count in the
//! pane's header.

use gpui::Role;

use super::draw::Place;
use super::*;
use crate::app::review_comments_ui::lines_suffix;
use crate::review_comments::Author;
use crate::theme::Tone;
use crate::transcript_view::{code_excerpt, render_review_comment, CommentFolds};
use crate::ui::chip::Badge;
use crate::ui::list::RevealOnFocus;
use crate::ui::prelude::disclosure_chevron;
use crate::ui::style::control::{ControlExt, TextTipExt};

/// Lines of the original code on show before the reader asks for the rest.
const CODE_LINES: usize = 4;
/// Characters of a comment on one line.
const FIRST_LINE_CHARS: usize = 200;
/// Below this width a resolved thread's line leaves out who wrote it.
const NARROW_W: f32 = 340.;
/// The same for one that is also outdated, which is one more word. It leaves out
/// that it is resolved too: Reopen beside it says so.
const NARROW_OUTDATED_W: f32 = 460.;
/// The tallest the open **Not in this view** section gets, and the share of the
/// window it leaves to the diff.
const AWAY_MAX_H: f32 = 280.;
const AWAY_WINDOW_SHARE: f32 = 0.4;

fn author_name(author: Author) -> String {
    match author {
        Author::You => tr!("sidepane.comment_by_you"),
        Author::Agent => tr!("sidepane.comment_by_agent"),
    }
}

/// The digits of a thread's id as a number, which tells its blocks from another
/// thread's and stays when threads before it come and go.
fn thread_number(id: &str) -> usize {
    let digits = id.get(1..).unwrap_or_default();
    usize::from_str_radix(digits, 36).unwrap_or_default()
}

/// Room for the blocks of one comment, so that no two comments share a number.
const COMMENT_BLOCKS: u64 = 4096;

/// The first line of a comment that says something.
fn first_line(thread: &Thread) -> Option<(Author, String)> {
    let comment = thread.comments.first()?;
    let mut lines = comment.body.lines().map(str::trim);
    let line = lines.find(|line| !line.is_empty()).unwrap_or_default();
    let line = line.chars().take(FIRST_LINE_CHARS).collect();
    Some((comment.author, line))
}

/// Move the list with what grew or shrank above it, so that its text stays
/// where it is on screen. Rows without a height yet are not walked over.
fn keep_in_place(list: &ListState, grown: Pixels) {
    let top = list.logical_scroll_top();
    if grown == px(0.) || top.item_ix >= list.item_count() {
        return;
    }
    let mut item_ix = top.item_ix;
    let mut offset_in_item = top.offset_in_item + grown;
    if offset_in_item < px(0.) {
        list.scroll_by(grown);
        return;
    }
    while let Some(row) = list.bounds_for_item(item_ix) {
        if offset_in_item < row.size.height || item_ix + 1 >= list.item_count() {
            break;
        }
        offset_in_item -= row.size.height;
        item_ix += 1;
    }
    list.scroll_to(ListOffset {
        item_ix,
        offset_in_item,
    });
}

/// A control in a card, which can be taller than the pane.
pub(super) fn reachable(id: &str, place: Place, control: impl IntoElement) -> RevealOnFocus {
    let id = gpui::ElementId::Name(format!("{id}-reveal").into());
    RevealOnFocus::new(id, control)
        .below(covered(place))
        .ringed()
}

/// What the file's pinned header hides at the top of the diff.
fn covered(place: Place) -> Pixels {
    match place {
        Place::Away => px(0.),
        _ => px(REVIEW_FILE_HEADER_HEIGHT),
    }
}

impl Comments {
    /// What a screen reader says when the reader is brought to a thread.
    pub(super) fn words_for(&self, id: &str) -> String {
        let Some(thread) = self.thread(id) else {
            return String::new();
        };
        let place = format!("{}{}", thread.anchor.path, lines_suffix(&thread.anchor));
        match first_line(thread) {
            Some((author, line)) => format!("{place} {}: {line}", author_name(author)),
            None => place,
        }
    }

    /// Take what the diff has no place for. The entry at the top of the section
    /// stays there.
    pub(super) fn set_away(&mut self, items: Vec<(Item, String)>) {
        let before = std::mem::replace(&mut self.away.items, items);
        self.away.field_at = self.replying_to().and_then(|id| self.away_at(id));
        if before.is_empty() && self.away.items.is_empty() {
            return;
        }
        let list = &self.away.list;
        let top = list.logical_scroll_top();
        let now_at = |at: usize| before.get(at).and_then(|(_, id)| self.away_at(id));
        let kept = now_at(top.item_ix);
        let cursor = self.away.cursor.get();
        let last = self.away.items.len().saturating_sub(1);
        self.away.cursor.set(now_at(cursor).unwrap_or(cursor.min(last)));
        let focus = (0..self.away.items.len()).map(|at| self.away_focus(at));
        list.splice_focusable(0..list.item_count(), focus);
        list.scroll_to(match kept {
            Some(item_ix) => ListOffset { item_ix, ..top },
            None => ListOffset {
                item_ix: top.item_ix.min(last),
                offset_in_item: px(0.),
            },
        });
    }

    /// What the list watches for the keyboard in an entry.
    fn away_focus(&self, at: usize) -> Option<FocusHandle> {
        if self.away.cursor.get() == at {
            return Some(self.away.holder.clone());
        }
        // The field keeps the keyboard, and what is typed, wherever the arrows
        // have been since.
        let field = self.field.as_ref().filter(|_| self.away.field_at == Some(at));
        field.map(|field| field.focus.clone())
    }

    fn remeasure_away(&self, at: usize) {
        let list = &self.away.list;
        let top = list.logical_scroll_top();
        list.splice_focusable(at..at + 1, [self.away_focus(at)]);
        list.scroll_to(top);
    }

    fn set_away_cursor(&self, at: usize) {
        let before = self.away.cursor.replace(at);
        if before != at {
            for at in [before, at] {
                if at < self.away.items.len() {
                    self.remeasure_away(at);
                }
            }
        }
    }
}

// ── what the reader does ───────────────────────────────────────────────────

impl SidePane {
    /// Open an entry under **Not in this view**, with the section.
    pub(super) fn show_away(&mut self, at: usize) {
        let away = &mut self.comments.away;
        away.open = true;
        if away.shown.insert(away.items[at].1.clone()) {
            self.comments.remeasure_away(at);
        }
        self.comments.set_away_cursor(at);
        self.comments.away.list.scroll_to(ListOffset {
            item_ix: at,
            offset_in_item: px(0.),
        });
    }

    /// Take the keyboard to an entry, from the one before or after it. Above the
    /// first is the section's own row.
    fn move_away_cursor(&mut self, to: isize, window: &mut Window, cx: &mut Context<Self>) {
        let away = &self.comments.away;
        if !away.open {
            cx.propagate();
            return;
        }
        let Ok(at) = usize::try_from(to) else {
            window.focus(&away.header_focus, cx);
            return;
        };
        let at = at.min(away.items.len().saturating_sub(1));
        let view = away.list.viewport_bounds();
        match away.list.bounds_for_item(at) {
            Some(bounds) if bounds.top() >= view.top() => {
                let bottom = bounds.top() + Self::away_row_height(theme::get(cx));
                away.list.scroll_by((bottom - view.bottom()).max(px(0.)));
            }
            _ => away.list.scroll_to(ListOffset {
                item_ix: at,
                offset_in_item: px(0.),
            }),
        }
        self.comments.set_away_cursor(at);
        window.focus(&self.comments.away.focus, cx);
        cx.notify();
    }

    /// `t` from inside the threads: the keyboard goes along to the card.
    fn step_from_card(&mut self, direction: isize, window: &mut Window, cx: &mut Context<Self>) {
        self.move_thread(direction, cx);
        let current = self.comments.current.as_ref();
        let drawn = |id: &String| self.row_of(id).is_some() || self.comments.away_at(id).is_some();
        if current.is_some_and(drawn) {
            window.focus(&self.comments.card_focus, cx);
        }
    }

    /// The keys that work on a thread's controls: `t`, Escape and, in entry
    /// `away` of **Not in this view** (its own row is -1), the arrows. Never put
    /// this around a text field: it would lose its letters.
    pub(super) fn thread_keys<E: InteractiveElement>(
        &self,
        el: E,
        away: Option<isize>,
        cx: &mut Context<Self>,
    ) -> E {
        let el = el
            .key_context("ReviewThread")
            .on_action(cx.listener(|this, _: &crate::ReviewThreadNext, window, cx| {
                this.step_from_card(1, window, cx)
            }))
            .on_action(cx.listener(|this, _: &crate::ReviewThreadPrev, window, cx| {
                this.step_from_card(-1, window, cx)
            }));
        let Some(at) = away else {
            return el;
        };
        el.on_action(cx.listener(move |this, _: &crate::ReviewTreeNext, window, cx| {
            this.move_away_cursor(at + 1, window, cx)
        }))
        .on_action(cx.listener(move |this, _: &crate::ReviewTreePrev, window, cx| {
            this.move_away_cursor((at - 1).max(-1), window, cx)
        }))
    }

    fn toggle_away(&mut self, cx: &mut Context<Self>) {
        self.comments.away.open = !self.comments.away.open;
        cx.notify();
    }

    fn toggle_away_entry(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(at) = self.comments.away_at(id) else {
            return;
        };
        let shown = &mut self.comments.away.shown;
        if !shown.remove(id) {
            shown.insert(id.to_string());
        }
        self.comments.remeasure_away(at);
        self.comments.set_away_cursor(at);
        cx.notify();
    }

    /// A thread's card changed its height where it stands.
    fn remeasure_thread(&self, id: &str) {
        match (self.row_of(id), self.comments.away_at(id)) {
            (Some(row), _) => self.remeasure_rows([row], Change::Reader),
            (None, Some(at)) => self.comments.remeasure_away(at),
            (None, None) => {}
        }
    }

    /// What is open in comment `at` of a thread.
    fn comment_folds(&self, id: &str, at: usize, cx: &mut Context<Self>) -> CommentFolds {
        let mut expanded = self.comments.expanded.borrow_mut();
        let expanded = expanded.entry((id.to_string(), at)).or_default().clone();
        let (pane, id) = (cx.entity().downgrade(), id.to_string());
        let toggled = Rc::new(move |cx: &mut gpui::App| {
            // A pane that is gone has no row to measure.
            let _ = pane.update(cx, |this, cx| {
                this.remeasure_thread(&id);
                cx.notify();
            });
        });
        CommentFolds { expanded, toggled }
    }

    fn toggle_thread(&mut self, id: &str, cx: &mut Context<Self>) {
        let unfolded = &mut self.comments.unfolded;
        if !unfolded.remove(id) {
            unfolded.insert(id.to_string());
        }
        self.remeasure_thread(id);
        cx.notify();
    }

    fn toggle_whole_code(&mut self, id: &str, cx: &mut Context<Self>) {
        let whole = &mut self.comments.whole_code;
        if !whole.remove(id) {
            whole.insert(id.to_string());
        }
        self.remeasure_thread(id);
        cx.notify();
    }

    /// Open the field under a thread, on the reply it has if there is one.
    pub(super) fn reply_to(&mut self, thread: &str, window: &mut Window, cx: &mut Context<Self>) {
        let id = ReviewDraft::reply_id(thread);
        let comments = &self.comments;
        if let Some(field) = comments.field.as_ref().filter(|field| field.id == id) {
            window.focus(&field.focus, cx);
            return;
        }
        if comments.view.drafts.iter().any(|draft| draft.id == id) {
            self.edit_draft(&id, window, cx);
        } else if self.has_room_for_a_draft(cx) {
            let thread = thread.to_string();
            self.open_field(id, DraftKind::Reply { thread }, None, window, cx);
        }
    }

    /// Why this thread cannot be resolved or reopened now.
    fn state_off(&self, thread: &str) -> Option<String> {
        let view = &self.comments.view;
        match view.state_off {
            Some(StateOff::NotRunning) => Some(tr!("sidepane.comment_state_no_pi")),
            Some(StateOff::Unsupported) => Some(tr!("sidepane.comment_state_unsupported")),
            None if view.unstored.contains(thread) => Some(tr!("sidepane.comment_state_saving")),
            None => None,
        }
    }
}

// ── a thread ───────────────────────────────────────────────────────────────

impl SidePane {
    /// The code a thread or draft was written about, where the diff does not
    /// show it.
    pub(super) fn original_code(
        &self,
        id: &str,
        anchor: &Anchor,
        place: Place,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let whole = self.comments.whole_code.contains(id);
        let hidden = anchor.quote.len().saturating_sub(CODE_LINES);
        let limit = if whole { usize::MAX } else { CODE_LINES };
        let selector = format!("review-code-{id}");
        let more_id = format!("review-code-more-{id}");
        let thread = id.to_string();
        div()
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .items_start()
            .gap(DynamicSpacing::Base04.px(&theme))
            .child(
                code_excerpt(&anchor.quote, limit, theme)
                    .w_full()
                    .debug_selector(move || selector.clone()),
            )
            .children((hidden > 0).then(|| {
                Button::new(more_id.clone(), ButtonVariant::Ghost)
                    .size(ButtonSize::Default)
                    .label(if whole {
                        tr!("transcript.show_less")
                    } else {
                        tr!("transcript_view.show_remaining_lines", count = hidden)
                    })
                    .on_click(
                        &theme,
                        cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.toggle_whole_code(&thread, cx)
                        }),
                    )
                    .aria_expanded(whole)
                    .tab_index(0)
                    .debug_selector(move || more_id.clone())
            })
            .map(|more| reachable(&format!("review-code-more-{id}"), place, more)))
            .into_any_element()
    }

    pub(super) fn thread_card(
        &self,
        ix: usize,
        place: Place,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let comments = &self.comments;
        let thread = &comments.view.threads[ix];
        let id = &thread.id;
        let replying = comments.replying_to() == Some(&**id);
        // An entry under Not in this view folds as a whole.
        let folds = thread.resolved && place != Place::Away;
        let full = !folds || replying || comments.unfolded.contains(id);
        let reply_id = ReviewDraft::reply_id(id);
        let drafts = &comments.view.drafts;
        let draft = drafts.iter().position(|draft| draft.id == reply_id);
        let draft = draft.filter(|_| !replying);
        let selector = format!("review-thread-{id}");

        let current = comments.current.as_ref() == Some(id);
        let frame = Self::card(gpui::ElementId::Name(selector.clone().into()), &theme)
            .debug_selector(move || selector.clone())
            .relative()
            .when(current, |card| card.border_color(theme.accent))
            .flex()
            .flex_col()
            .children(self.measured(id));
        // All of the card but the field.
        let at = comments.away_at(id).filter(|_| place == Place::Away);
        let mut card = div()
            .id("review-thread-controls")
            .role(Role::Group)
            .aria_label(tr!(
                "sidepane.comment_thread",
                lines = lines_name(&thread.anchor)
            ))
            .when(current, |card| {
                card.track_focus(&comments.card_focus)
                    // The keyboard gets here by `t`, not by a press on the text.
                    .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
            })
            .flex()
            .flex_col();
        card = self.thread_keys(card, at.map(|at| at as isize), cx);
        if folds {
            card = card.child(self.resolved_line(thread, place, full, draft.is_some(), theme, cx));
        }
        if !full {
            return frame.child(card).into_any_element();
        }

        let mut body = div()
            .w_full()
            .min_w_0()
            .px(DynamicSpacing::Base12.px(&theme))
            .py(DynamicSpacing::Base08.px(&theme))
            .flex()
            .flex_col()
            .gap(DynamicSpacing::Base08.px(&theme));
        if folds {
            body = body.pt(px(0.));
        }
        if place == Place::Outdated {
            body = body.child(
                div()
                    .flex()
                    .items_center()
                    .gap(DynamicSpacing::Base08.px(&theme))
                    .text_color(theme.text_muted)
                    .child(
                        Badge::new(tr!("sidepane.comment_outdated"), Tone::Warning).render(&theme),
                    )
                    .child(lines_name(&thread.anchor)),
            );
        }
        if place != Place::Line {
            body = body.child(self.original_code(id, &thread.anchor, place, theme, cx));
        }
        for (at, comment) in thread.comments.iter().enumerate() {
            let author = author_name(comment.author);
            let typed = comment.author == Author::You;
            // Its own id: two comments' blocks share the renderer's.
            let comment_id = format!("review-comment-{id}-{at}");
            body = body.child(
                div()
                    .id(gpui::ElementId::Name(comment_id.clone().into()))
                    .debug_selector(move || comment_id.clone())
                    .role(Role::Group)
                    .aria_label(author.clone())
                    .w_full()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme.text_secondary)
                            .child(author),
                    )
                    .child(render_review_comment(
                        &comment.body,
                        typed,
                        covered(place),
                        thread_number(id),
                        at as u64 * COMMENT_BLOCKS,
                        self.comment_folds(id, at, cx),
                        theme,
                    )),
            );
        }
        body = body.children(draft.map(|ix| self.draft_card(ix, Place::Thread, theme, cx)));
        // While a reply is written, its own buttons are the ones there are.
        if replying {
            let field = div()
                .px(DynamicSpacing::Base12.px(&theme))
                .pb(DynamicSpacing::Base08.px(&theme))
                .children(self.field_card(theme, cx));
            return frame
                .child(card.child(body))
                .child(field)
                .into_any_element();
        }
        let reply = draft.is_none().then(|| {
            let selector = format!("review-reply-{id}");
            let thread = id.clone();
            Button::new(selector.clone(), ButtonVariant::Ghost)
                .size(ButtonSize::Default)
                .label(tr!("sidepane.comment_reply"))
                .on_click(
                    &theme,
                    cx.listener(move |this, _: &ClickEvent, window, cx| {
                        this.reply_to(&thread, window, cx)
                    }),
                )
                .tab_index(0)
                .debug_selector(move || selector.clone())
        });
        let reply = reply.map(|reply| reachable(&format!("review-reply-{id}"), place, reply));
        frame.child(card.child(
            body.child(
                div()
                    .w_full()
                    .flex()
                    .flex_wrap()
                    .justify_end()
                    .gap(DynamicSpacing::Base04.px(&theme))
                    .children(reply)
                    .child(self.state_button(thread, place, theme, cx)),
            ),
        ))
        .into_any_element()
    }

    /// Resolve or Reopen. It is dimmed, and says why, while pi cannot take it.
    fn state_button(
        &self,
        thread: &Thread,
        place: Place,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let off = self.state_off(&thread.id);
        let selector = format!("review-state-{}", thread.id);
        let (id, resolved) = (thread.id.clone(), !thread.resolved);
        let mut button = Button::new(selector.clone(), ButtonVariant::Ghost)
            .size(ButtonSize::Default)
            .label(if resolved {
                tr!("sidepane.comment_resolve")
            } else {
                tr!("sidepane.comment_reopen")
            })
            .disabled(off.is_some());
        if let Some(reason) = off {
            button = button.tip(reason);
        }
        let button = button
            .on_click(
                &theme,
                cx.listener(move |_, _: &ClickEvent, _, cx| {
                    let thread = id.clone();
                    cx.emit(ReviewCommentEvent::SetResolved { thread, resolved });
                }),
            )
            // Also while it is off: the reason is read there.
            .tab_index(0)
            .debug_selector(move || selector.clone());
        reachable(&format!("review-state-{}", thread.id), place, button).into_any_element()
    }

    /// The line a resolved thread folds to, and its heading while it is open.
    fn resolved_line(
        &self,
        thread: &Thread,
        place: Place,
        full: bool,
        has_draft: bool,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = thread.id.clone();
        let selector = format!("review-thread-toggle-{id}");
        let outdated = place == Place::Outdated;
        let (author, line) = match first_line(thread) {
            Some((author, line)) => (author_name(author), line),
            None => Default::default(),
        };
        let mut states = vec![tr!("sidepane.comment_resolved")];
        states.extend(outdated.then(|| tr!("sidepane.comment_outdated")));
        let name = format!("{} {author}: {line}", states.join(" "));
        // Open, the badge stands above the original code.
        let outdated = outdated && !full;
        // In a narrow pane the room goes to what was said.
        let narrow_w = if outdated { NARROW_OUTDATED_W } else { NARROW_W };
        let narrow = self.comments.width.get() < theme.ui_px(narrow_w);
        let outdated_badge = outdated.then(|| {
            let selector = format!("review-thread-outdated-{id}");
            Badge::new(tr!("sidepane.comment_outdated"), Tone::Warning)
                .element(&theme)
                .debug_selector(move || selector.clone())
        });
        let resolved_badge = (!outdated || !narrow)
            .then(|| Badge::new(tr!("sidepane.comment_resolved"), Tone::Neutral).render(&theme));
        let line_selector = format!("review-thread-line-{id}");
        let toggle = div()
            .id(gpui::ElementId::Name(selector.clone().into()))
            .debug_selector(move || selector.clone())
            .role(Role::Button)
            .aria_label(name)
            .aria_expanded(full)
            .tab_index(0)
            .focus_ring_reserved(&theme)
            .flex_1()
            .min_w_0()
            .h(ButtonSize::Large.height(&theme))
            .px(DynamicSpacing::Base12.px(&theme))
            .rounded(Radius::Large.px(&theme))
            .flex()
            .items_center()
            .gap(DynamicSpacing::Base08.px(&theme))
            .cursor_pointer()
            .lift(&theme, Lift::glass(&theme))
            .on_click(cx.listener({
                let id = id.clone();
                move |this, _: &ClickEvent, _, cx| this.toggle_thread(&id, cx)
            }))
            .child(disclosure_chevron(
                format!("review-thread-caret-{id}"),
                full,
                IconSize::XSmall.px(&theme),
                theme.text_muted,
                &theme,
            ))
            .when(!full, |row| {
                row.children((!narrow).then(|| {
                    div()
                        .flex_none()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme.text_secondary)
                        .child(author)
                }))
                .child(
                    div()
                        .debug_selector(move || line_selector.clone())
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_color(theme.text_muted)
                        .child(line),
                )
            })
            .children((has_draft && !full).then(|| {
                Badge::new(tr!("sidepane.comment_draft"), Tone::Neutral).render(&theme)
            }))
            .children(outdated_badge)
            .children(resolved_badge);
        div()
            .w_full()
            .min_w_0()
            .flex()
            .items_center()
            .child(reachable(&format!("review-thread-toggle-{id}"), Place::Line, toggle).grow())
            // Open, it has the button below, with Reply.
            .children((!full).then(|| {
                div()
                    .flex_none()
                    .px(DynamicSpacing::Base08.px(&theme))
                    .child(self.state_button(thread, Place::Line, theme, cx))
            }))
            .into_any_element()
    }
}

// ── above the diff ─────────────────────────────────────────────────────────

impl SidePane {
    /// The open threads in the session, in the pane's header. A press goes to
    /// the next one, as `t` does.
    pub(in crate::sidepane) fn thread_count(
        &self,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let count = self.comments.open_threads;
        if self.embedded || count == 0 {
            return None;
        }
        let name = if count == 1 {
            tr!("sidepane.comment_open_one", count = count)
        } else {
            tr!("sidepane.comment_open_other", count = count)
        };
        Some(
            Button::new("review-open-threads", ButtonVariant::Ghost)
                .size(ButtonSize::Default)
                .icon("icons/chat.svg")
                .label(count.to_string())
                .tip(tr!("sidepane.comment_next"))
                .on_click(
                    &theme,
                    cx.listener(|this, _: &ClickEvent, _, cx| this.move_thread(1, cx)),
                )
                .aria_label(name)
                .tab_index(0)
                .debug_selector(|| "review-open-threads".to_string())
                .into_any_element(),
        )
    }

    /// What stands between the toolbar and the diff: the open field when its
    /// lines are not on show, and what the diff has no place for. When it grows
    /// or shrinks, the diff's text stays where it is.
    pub(in crate::sidepane) fn above_diff(
        &self,
        window: &Window,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if self.embedded {
            return None;
        }
        // Rows cannot ask: the list is borrowed while it draws them.
        let width = self.diff_list.viewport_bounds().size.width;
        self.comments.width.set(width);
        let (above, list) = (self.comments.above.clone(), self.diff_list.clone());
        // It is laid out before the diff, so this counts in the same frame.
        let measure = gpui::canvas(
            move |bounds, _, _| {
                let height = bounds.size.height;
                if let Some(before) = above.replace(Some(height)) {
                    keep_in_place(&list, height - before);
                }
            },
            |_, _, _, _| {},
        );
        Some(
            div()
                .relative()
                .flex_none()
                .w_full()
                .child(measure.absolute().size_full())
                .children(self.loose_field(theme, cx))
                .children(self.away_section(window, theme, cx))
                .into_any_element(),
        )
    }

    fn away_section(
        &self,
        window: &Window,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let away = &self.comments.away;
        if away.items.is_empty() {
            return None;
        }
        let header = self
            .thread_keys(div().id("review-away"), Some(-1), cx)
            .debug_selector(|| "review-away".to_string())
            .role(Role::Button)
            .aria_expanded(away.open)
            .track_focus(&away.header_focus)
            .focus_ring_reserved(&theme)
            .w_full()
            .h(ButtonSize::Large.height(&theme))
            .px(DynamicSpacing::Base12.px(&theme))
            .flex()
            .items_center()
            .gap(DynamicSpacing::Base08.px(&theme))
            .text_size(TextSize::Small.px(&theme))
            .font_weight(FontWeight::MEDIUM)
            .text_color(theme.text_secondary)
            .cursor_pointer()
            .lift(&theme, Lift::state(&theme))
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.toggle_away(cx)))
            .child(disclosure_chevron(
                "review-away-caret",
                away.open,
                IconSize::XSmall.px(&theme),
                theme.text_muted,
                &theme,
            ))
            .child(tr!(
                "sidepane.comment_not_in_view",
                count = away.items.len()
            ));
        self.place_away_cursor(window, cx);
        let entries = away.open.then(|| {
            let rows = Self::away_row_height(&theme) * away.items.len() as f32;
            let height = match away.height {
                Some(height) if !away.shown.is_empty() => height,
                _ => rows,
            };
            let most = theme
                .ui_px(AWAY_MAX_H)
                .min(window.viewport_size().height * AWAY_WINDOW_SHARE);
            let entity = cx.entity().downgrade();
            let list = virtual_list(away.list.clone(), move |at, _, cx| {
                entity
                    .update(cx, |this, cx| this.away_entry(at, cx))
                    .unwrap_or_else(|_| div().into_any_element())
            });
            div()
                .id("review-away-list")
                .debug_selector(|| "review-away-list".to_string())
                .relative()
                .w_full()
                .h(height.min(most))
                .child(list.w_full())
                .child(Self::settle_after_draw(cx))
        });
        Some(
            div()
                .w_full()
                .flex()
                .flex_col()
                .border_b_1()
                .border_color(theme.hairline())
                .child(header)
                .children(entries)
                .into_any_element(),
        )
    }

    /// Tab always finds an entry: the cursor's, or the first on show if the
    /// wheel has taken that away.
    fn place_away_cursor(&self, window: &Window, cx: &Context<Self>) {
        let away = &self.comments.away;
        if away.holder.contains_focused(window, cx) || away.focus.is_focused(window) {
            return;
        }
        let (top, at) = (away.list.logical_scroll_top(), away.cursor.get());
        let view = away.list.viewport_bounds();
        let last = away.items.len().saturating_sub(1);
        let first = top.item_ix + usize::from(top.offset_in_item > px(0.));
        let bounds = away.list.bounds_for_item(at);
        let on_show = bounds.is_none_or(|bounds| bounds.top() < view.bottom());
        if at < first || !on_show {
            self.comments.set_away_cursor(first.min(last));
        }
    }

    fn away_row_height(theme: &Theme) -> Pixels {
        ButtonSize::Medium.height(theme)
    }

    /// How tall the entries are is known once they are drawn.
    fn settle_after_draw(cx: &mut Context<Self>) -> impl IntoElement {
        let pane = cx.weak_entity();
        gpui::canvas(
            move |_, _, cx| {
                cx.defer(move |cx| {
                    let _ = pane.update(cx, |pane, cx| pane.settle_away(cx));
                })
            },
            |_, _, _, _| {},
        )
        .absolute()
        .size_0()
    }

    fn settle_away(&mut self, cx: &mut Context<Self>) {
        let away = &mut self.comments.away;
        let Some(last) = away.items.len().checked_sub(1) else {
            return;
        };
        let view = away.list.viewport_bounds();
        let scrolled = -away.list.scroll_px_offset_for_scrollbar().y;
        // An end that was not even measured is far past the section's.
        let height = match away.list.bounds_for_item(last) {
            Some(bounds) => bounds.bottom() - view.top() + scrolled,
            None => px(f32::MAX),
        };
        if away.height != Some(height) {
            away.height = Some(height);
            cx.notify();
        } else if let Some(at) = away.follow.take() {
            if let Some(bounds) = away.list.bounds_for_item(at) {
                away.list.scroll_by((bounds.bottom() - view.bottom()).max(px(0.)));
                cx.notify();
            }
        }
    }

    /// One thread or draft the diff has no place for: where it is, and all of it
    /// once it is opened.
    fn away_entry(&self, at: usize, cx: &mut Context<Self>) -> AnyElement {
        let theme = *theme::get(cx);
        let comments = &self.comments;
        let Some((item, id)) = comments.away.items.get(at) else {
            return div().into_any_element();
        };
        let (anchor, resolved, drafted) = match item {
            Item::Thread(ix) => {
                let thread = &comments.view.threads[*ix];
                let reply = ReviewDraft::reply_id(id);
                let drafted = comments.view.drafts.iter().any(|draft| draft.id == reply);
                (Some(&thread.anchor), thread.resolved, drafted)
            }
            Item::Draft(ix) => {
                let kind = &comments.view.drafts[*ix].kind;
                (comments.anchor_of(kind), false, true)
            }
            Item::Field => return div().into_any_element(),
        };
        let shown = comments.away.shown.contains(id);
        let (name, folder, lines) = match anchor {
            Some(anchor) => {
                let (folder, name) = anchor.path.rsplit_once('/').unwrap_or(("", &anchor.path));
                (name.to_string(), folder.to_string(), lines_suffix(anchor))
            }
            None => (tr!("transcript.review_reply"), String::new(), String::new()),
        };
        let place = match anchor {
            Some(anchor) => format!("{}{lines}", anchor.path),
            None => name.clone(),
        };
        let mut states = Vec::new();
        if drafted {
            states.push(tr!("sidepane.comment_draft"));
        }
        if resolved {
            states.push(tr!("sidepane.comment_resolved"));
        }
        let selector = format!("review-away-{id}");
        let toggled = id.clone();
        let cursor = comments.away.cursor.get() == at;
        let row = self
            .thread_keys(
                div().id(gpui::ElementId::Name(selector.clone().into())),
                Some(at as isize),
                cx,
            )
            .when(cursor, |row| row.track_focus(&comments.away.focus))
            .debug_selector(move || selector.clone())
            .role(Role::Button)
            .aria_label(format!("{place} {}", states.join(" ")))
            .aria_expanded(shown)
            .focus_ring_reserved(&theme)
            .w_full()
            .min_w_0()
            .h(Self::away_row_height(&theme))
            .pl(DynamicSpacing::Base24.px(&theme))
            .pr(DynamicSpacing::Base12.px(&theme))
            .flex()
            .items_center()
            .gap(DynamicSpacing::Base08.px(&theme))
            .text_size(TextSize::Small.px(&theme))
            .cursor_pointer()
            .lift(&theme, Lift::glass(&theme))
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                this.toggle_away_entry(&toggled, cx);
                window.focus(&this.comments.away.focus, cx);
            }))
            .child(disclosure_chevron(
                format!("review-away-caret-{id}"),
                shown,
                IconSize::XSmall.px(&theme),
                theme.text_muted,
                &theme,
            ))
            .child(
                div()
                    .min_w_0()
                    .flex()
                    .text_color(theme.text_primary)
                    .text_tip(place)
                    .child(div().min_w_0().truncate().child(name))
                    .child(div().flex_none().child(lines)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_color(theme.text_muted)
                    .child(folder),
            )
            .children(
                states
                    .into_iter()
                    .map(|state| Badge::new(state, Tone::Neutral).render(&theme)),
            );
        let card = shown.then(|| match item {
            Item::Thread(ix) => self.thread_card(*ix, Place::Away, theme, cx),
            Item::Draft(ix) => self.draft_card(*ix, Place::Away, theme, cx),
            Item::Field => div().into_any_element(),
        });
        div()
            .w_full()
            .min_w_0()
            .when(cursor, |entry| {
                entry
                    .track_focus(&comments.away.holder)
                    // It only holds what is in it.
                    .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
            })
            .child(if cursor {
                let reveal = gpui::ElementId::Name(format!("review-away-{id}-reveal").into());
                RevealOnFocus::new(reveal, row)
                    .focused_by(&comments.away.focus)
                    .into_any_element()
            } else {
                row.into_any_element()
            })
            .children(card.map(|card| {
                div()
                    .w_full()
                    .min_w_0()
                    .px(DynamicSpacing::Base12.px(&theme))
                    .pt(DynamicSpacing::Base04.px(&theme))
                    .pb(DynamicSpacing::Base08.px(&theme))
                    .child(card)
            }))
            .into_any_element()
    }
}
