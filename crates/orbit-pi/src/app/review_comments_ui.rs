//! Review comments and replies held in the composer until the next message:
//! the controller that saves and removes them, the rows above the input, and
//! the blocks a send folds into the prompt. The shape they travel in is
//! `crate::review_comments::format`.

use super::*;
use crate::review_comments::{format, Anchor, Block, MAX_BODY_CHARS, MAX_DRAFTS, MAX_LINES};
use crate::theme::tokens::{ButtonSize, DynamicSpacing, IconSize, Radius, TextSize};
use crate::ui::button::IconButton;
use crate::ui::prelude::*;
use crate::ui::style::control::TextTipExt;

/// Rows on show at once; the rest scroll, so the message box stays in place.
const VISIBLE_ROWS: usize = 4;

/// One comment or reply waiting in the composer.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ReviewDraft {
    /// A comment's id is its thread's. A reply's is `reply-<thread>`, so a
    /// thread has one reply draft at most.
    pub id: String,
    pub kind: DraftKind,
    pub body: String,
}

#[allow(dead_code)] // The Review pane writes drafts; until then only tests do.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum DraftKind {
    Comment(Anchor),
    Reply { thread: String },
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
        match held {
            Some(ix) => self.review_drafts[ix] = draft,
            None => self.review_drafts.push(draft),
        }
        cx.notify();
        true
    }

    pub(crate) fn remove_review_draft(&mut self, id: &str, cx: &mut Context<Self>) {
        self.review_drafts.retain(|draft| draft.id != id);
        cx.notify();
    }

    /// Lead `text` with the composer's review drafts, in the shape
    /// `crate::review_comments::format::split` reads back.
    pub(super) fn fold_review_drafts(&self, text: &str) -> String {
        let blocks: Vec<Block> = self.review_drafts.iter().map(ReviewDraft::block).collect();
        format::fold(text, &blocks)
    }

    /// One row per draft above the quotes, oldest first. `None` when there is
    /// none. `theme` is the composer's floating-scoped one, as for
    /// [`Self::annotations_row`].
    pub(super) fn review_drafts_row(&self, theme: Theme, cx: &Context<Self>) -> Option<AnyElement> {
        if self.review_drafts.is_empty() {
            return None;
        }
        let gap = DynamicSpacing::Base04.px(&theme);
        let row_h = ButtonSize::Medium.height(&theme);
        Some(
            div()
                .id("review-drafts")
                .debug_selector(|| "review-drafts-row".to_string())
                .role(gpui::Role::Group)
                .aria_label(tr!("composer.review_drafts", count = self.review_drafts.len()))
                .w_full()
                .flex_none()
                .max_h(row_h * VISIBLE_ROWS as f32 + gap * (VISIBLE_ROWS - 1) as f32)
                .overflow_y_scroll()
                .flex()
                .flex_col()
                .gap(gap)
                .children(
                    self.review_drafts
                        .iter()
                        .map(|draft| self.review_draft_row(draft, row_h, theme, cx)),
                )
                .into_any_element(),
        )
    }

    /// One draft on one line: where it is, what it says (all of it on hover),
    /// and a remove control.
    fn review_draft_row(
        &self,
        draft: &ReviewDraft,
        height: Pixels,
        theme: Theme,
        cx: &Context<Self>,
    ) -> AnyElement {
        // The lines stay in view however long the file's name is.
        let (place, name, lines) = match &draft.kind {
            DraftKind::Comment(anchor) => {
                let lines = format!(":{}", anchor.lines_label());
                let name = anchor.path.rsplit('/').next().unwrap_or(&anchor.path);
                (format!("{}{lines}", anchor.path), name.to_string(), lines)
            }
            DraftKind::Reply { .. } => {
                let label = tr!("composer.review_reply");
                (label.clone(), label, String::new())
            }
        };
        let one_line = super::format::queue_preview(&draft.body);
        let row_id = format!("review-draft-{}", draft.id);
        let remove_id = format!("review-draft-remove-{}", draft.id);
        let id = draft.id.clone();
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
                    .text_tip(format!("{place}\n\n{}", draft.body))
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
                .debug_selector(move || remove_id.clone()),
            )
            .into_any_element()
    }
}
