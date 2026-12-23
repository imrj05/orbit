//! Review comments and replies held in the composer until the next message:
//! the controller that saves and removes them, the rows above the input, and
//! the blocks a send folds into the prompt. The shape they travel in is
//! `crate::review_comments::format`.

use super::*;
use crate::review_comments::{
    format, Anchor, Block, Side, MAX_BODY_CHARS, MAX_DRAFTS, MAX_LINES,
};
use crate::theme::tokens::{ButtonSize, DynamicSpacing, IconSize, Radius, TextSize};
use crate::ui::button::IconButton;
use crate::ui::prelude::*;
use crate::ui::style::control::TextTipExt;

/// Rows on show at once; the rest scroll, so the message box stays in place.
const VISIBLE_ROWS: usize = 4;
/// Characters of a comment that its row, its tooltip and its name carry.
const ROW_CHARS: usize = 200;

/// One comment or reply waiting in the composer.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ReviewDraft {
    /// A comment's id is its thread's. A reply's is `reply-<thread>`, so a
    /// thread has one reply draft at most.
    pub id: String,
    pub kind: DraftKind,
    pub body: String,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum DraftKind {
    Comment(Anchor),
    Reply { thread: String },
}

impl From<Block> for ReviewDraft {
    fn from(block: Block) -> Self {
        match block {
            Block::Comment {
                thread,
                anchor,
                body,
            } => Self {
                id: thread,
                kind: DraftKind::Comment(anchor),
                body,
            },
            Block::Reply { thread, body } => Self {
                id: format!("reply-{thread}"),
                kind: DraftKind::Reply { thread },
                body,
            },
        }
    }
}

impl ReviewDraft {
    fn block(&self) -> Block {
        let body = self.body.clone();
        match &self.kind {
            DraftKind::Comment(anchor) => Block::Comment {
                thread: self.id.clone(),
                anchor: anchor.clone(),
                body,
            },
            DraftKind::Reply { thread } => Block::Reply {
                thread: thread.clone(),
                body,
            },
        }
    }
}

impl OrbitApp {
    /// Hold a comment or reply for the next message; one with the same id is
    /// replaced where it stands. Returns whether it was saved: past a limit it
    /// is refused with a toast, never cut, and an empty one is not a draft.
    #[allow(dead_code)] // Called by the Review pane's comment field.
    pub(crate) fn save_review_draft(
        &mut self,
        mut draft: ReviewDraft,
        cx: &mut Context<Self>,
    ) -> bool {
        draft.body = draft.body.trim().to_string();
        if draft.body.is_empty() {
            return false;
        }
        let held = self.review_drafts.iter().position(|d| d.id == draft.id);
        let too_long = matches!(&draft.kind, DraftKind::Comment(a) if a.quote.len() > MAX_LINES);
        let refusal = if draft.body.chars().count() > MAX_BODY_CHARS {
            Some(tr!("composer.review_body_limit", count = MAX_BODY_CHARS))
        } else if too_long {
            Some(tr!("composer.review_lines_limit", count = MAX_LINES))
        } else if held.is_none() && self.review_drafts.len() >= MAX_DRAFTS {
            Some(tr!("composer.review_draft_limit", count = MAX_DRAFTS))
        } else {
            None
        };
        if let Some(message) = refusal {
            self.toast_warning(message);
            cx.notify();
            return false;
        }
        let id = draft.id.clone();
        match held {
            Some(ix) => self.review_drafts[ix] = draft,
            None => self.review_drafts.push(draft),
        }
        self.reveal_review_draft_row(&id);
        cx.notify();
        true
    }

    pub(crate) fn remove_review_draft(&mut self, id: &str, cx: &mut Context<Self>) {
        self.review_drafts.retain(|draft| draft.id != id);
        cx.notify();
    }

    /// Take the review blocks out of prompts that return to the composer, hold
    /// them as drafts again ahead of any already there, and hand back the rest
    /// of the text. Left as text, they would no longer lead the next message.
    pub(super) fn take_back_prompts<'a>(
        &mut self,
        prompts: impl IntoIterator<Item = &'a str>,
    ) -> String {
        let mut blocks = Vec::new();
        let mut texts = Vec::new();
        for prompt in prompts {
            let (read, rest) = format::split(prompt);
            blocks.extend(read);
            if !rest.is_empty() {
                texts.push(rest);
            }
        }
        self.review_drafts = merge(blocks, std::mem::take(&mut self.review_drafts));
        texts.join("\n\n")
    }

    /// [`Self::take_back_prompts`] for a dropped queue, steering first.
    pub(super) fn take_back_queue(&mut self, queue: &PendingQueue) -> String {
        let messages = queue.steering.iter().chain(&queue.follow_up);
        self.take_back_prompts(messages.map(String::as_str))
    }

    /// Lead `text` with the blocks it was recalled with and the composer's
    /// review drafts, in the shape `format::split` reads back.
    pub(super) fn fold_review_drafts(&self, recalled: Vec<Block>, text: &str) -> String {
        let drafts = merge(recalled, self.review_drafts.clone());
        let blocks: Vec<Block> = drafts.iter().map(ReviewDraft::block).collect();
        format::fold(text, &blocks)
    }

    /// One row per draft above the quotes, oldest first. `None` when there is
    /// none. `theme` is the composer's floating-scoped one, as for
    /// [`Self::annotations_row`].
    pub(super) fn review_drafts_row(
        &self,
        theme: Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if self.review_drafts.is_empty() {
            return None;
        }
        let gap = DynamicSpacing::Base04.px(&theme);
        let row_h = ButtonSize::Medium.height(&theme);
        let mut rows = Vec::with_capacity(self.review_drafts.len());
        for draft in &self.review_drafts {
            rows.push(self.review_draft_row(draft, row_h, theme, window, cx));
        }
        Some(
            div()
                .id("review-drafts")
                .debug_selector(|| "review-drafts-row".to_string())
                .role(gpui::Role::Group)
                .aria_label(tr!("composer.review_drafts", count = rows.len()))
                .w_full()
                .flex_none()
                .max_h(row_h * VISIBLE_ROWS as f32 + gap * (VISIBLE_ROWS - 1) as f32)
                .overflow_y_scroll()
                .track_scroll(&self.review_drafts_scroll)
                .flex()
                .flex_col()
                .gap(gap)
                .children(rows)
                .into_any_element(),
        )
    }

    fn reveal_review_draft_row(&self, id: &str) {
        if let Some(ix) = self.review_drafts.iter().position(|d| d.id == id) {
            self.review_drafts_scroll.scroll_to_item(ix);
        }
    }

    /// One draft on one line: where it is, what it says (more of it on hover),
    /// and a remove control.
    fn review_draft_row(
        &self,
        draft: &ReviewDraft,
        height: Pixels,
        theme: Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        // The lines stay in view however long the file's name is.
        let (place, name, lines) = match &draft.kind {
            DraftKind::Comment(anchor) => {
                let lines = lines_suffix(anchor);
                let name = anchor.path.rsplit('/').next().unwrap_or(&anchor.path);
                (format!("{}{lines}", anchor.path), name.to_string(), lines)
            }
            DraftKind::Reply { .. } => {
                let label = tr!("composer.review_reply");
                (label.clone(), label, String::new())
            }
        };
        let one_line = sessions::cap_chars(&super::format::queue_preview(&draft.body), ROW_CHARS);
        let row_id = format!("review-draft-{}", draft.id);
        let remove_id = format!("review-draft-remove-{}", draft.id);
        let id = draft.id.clone();
        // Tab reaches the button of a row that is scrolled out of sight.
        let app = cx.weak_entity();
        let focus = window
            .use_keyed_state(format!("{remove_id}-focus"), cx, |window, cx| {
                let handle = cx.focus_handle().tab_stop(true);
                let id = id.clone();
                let shown = cx.on_focus(&handle, window, move |_, _, cx| {
                    let (app, id) = (app.clone(), id.clone());
                    // Focus is reported while the window draws, when a notify
                    // is dropped.
                    cx.defer(move |cx| {
                        app.update(cx, |app, cx| {
                            app.reveal_review_draft_row(&id);
                            cx.notify();
                        })
                        .ok();
                    });
                });
                (handle, shown)
            })
            .read(cx)
            .0
            .clone();
        div()
            .id(SharedString::from(row_id.clone()))
            .debug_selector(move || row_id.clone())
            .role(gpui::Role::Group)
            .aria_label(format!("{place} {one_line}"))
            .w_full()
            .min_w_0()
            .flex_none()
            .h(height)
            .flex()
            .items_center()
            .gap(DynamicSpacing::Base06.px(&theme))
            .px(DynamicSpacing::Base08.px(&theme))
            .rounded(Radius::Large.px(&theme))
            .border_1()
            .border_color(theme.hairline())
            .raised(annotations::quote_card_face(theme), &theme)
            .text_size(TextSize::Small.px(&theme))
            .child(icon(
                "icons/chat.svg",
                IconSize::Medium.px(&theme),
                theme.text_muted,
            ))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap(DynamicSpacing::Base08.px(&theme))
                    .text_tip(format!("{place} {one_line}"))
                    .child(
                        div()
                            .flex_none()
                            .max_w(gpui::relative(0.5))
                            .flex()
                            .text_color(theme.text_secondary)
                            .child(div().min_w_0().truncate().child(name))
                            .child(div().flex_none().child(lines)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_color(theme.text_primary)
                            .child(one_line),
                    ),
            )
            .child(
                IconButton::new(ElementId::Name(remove_id.clone().into()), "icons/x.svg")
                    .size(ButtonSize::Compact)
                    .ink(theme.text_muted)
                    .tip(tr!("composer.review_draft_remove"))
                    .on_click(
                        &theme,
                        cx.listener(move |this, _: &ClickEvent, window, cx| {
                            this.remove_review_draft(&id, cx);
                            // The button is gone; the composer takes the keyboard.
                            this.input.read(cx).focus_handle(cx).focus(window, cx);
                        }),
                    )
                    .track_focus(&focus)
                    .debug_selector(move || remove_id.clone()),
            )
            .into_any_element()
    }
}

/// The lines of an anchor as they follow its path: `:10–14`, and a word when
/// the numbers are the old file's.
pub(crate) fn lines_suffix(anchor: &Anchor) -> String {
    let lines = anchor.lines_label();
    match anchor.side {
        Side::New => format!(":{lines}"),
        Side::Old => format!(":{lines} ({})", tr!("composer.review_removed")),
    }
}

/// `blocks` as drafts, then `held`. A comment that comes twice keeps its latest
/// words; two replies in one thread become one, as a thread holds one draft.
fn merge(blocks: Vec<Block>, held: Vec<ReviewDraft>) -> Vec<ReviewDraft> {
    let mut drafts: Vec<ReviewDraft> = Vec::with_capacity(blocks.len() + held.len());
    for draft in blocks.into_iter().map(ReviewDraft::from).chain(held) {
        match drafts.iter_mut().find(|d| d.id == draft.id) {
            None => drafts.push(draft),
            Some(old) if old.body == draft.body => {}
            Some(old) => match draft.kind {
                DraftKind::Comment(_) => *old = draft,
                DraftKind::Reply { .. } => old.body = format!("{}\n\n{}", old.body, draft.body),
            },
        }
    }
    drafts
}
