//! What commenting draws on the diff: marks and the + button over a line,
//! threads, draft cards and the open field under it, and the field above the
//! diff when its lines are not in view.

use gpui::Role;

use super::*;
use super::threads::reachable;
use crate::app::review_comments_ui::lines_suffix;
use crate::theme::Tone;
use crate::ui::chip::Badge;
use crate::ui::field::TextField;
use crate::ui::style::control::ControlExt;

/// How a line is marked.
#[derive(Clone, Copy, PartialEq)]
enum Mark {
    Picked,
    Cursor,
}

/// Where a card stands, which decides what it has to say about its lines.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Place {
    /// Under its last line.
    Line,
    /// Under the row of unchanged lines that hides it.
    Hidden,
    /// Under its file's header: its lines are no longer there.
    Outdated,
    /// Under **Not in this view**.
    Away,
    /// In its thread's card.
    Thread,
}

impl SidePane {
    /// Whether, and how, a line is marked on one side.
    fn mark(&self, index: usize, side: Side, keyboard: bool) -> Option<Mark> {
        let comments = &self.comments;
        let lines = &self.review.as_ref()?.lines;
        let line = &lines[index];
        let covers = |picked: Picked| {
            let (low, high) = (picked.from.min(picked.to), picked.from.max(picked.to));
            picked.side == side
                && (low..=high).contains(&index)
                && line.file_index == lines[picked.from].file_index
                && (number(line, side).is_some() || matches!(line.kind, LineKind::Gap(_)))
        };
        let cursor = comments.cursor.filter(|_| keyboard);
        if cursor.is_some_and(|cursor| cursor.to == index && cursor.side == side) {
            return Some(Mark::Cursor);
        }
        let in_field = comments
            .field
            .as_ref()
            .and_then(|field| field.spot)
            .is_some_and(|spot| {
                spot.file == line.file_index
                    && spot.side == side
                    && number(line, side).is_some_and(|n| (spot.start..=spot.end).contains(&n))
            });
        (in_field || cursor.is_some_and(covers) || comments.drag.is_some_and(covers))
            .then_some(Mark::Picked)
    }

    /// Add to a list row what commenting shows on it: marks and the + button
    /// over the line, drafts and the field under it. A row with none of that
    /// comes back as it is.
    pub(in crate::sidepane) fn with_comments(
        &self,
        row: usize,
        element: AnyElement,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let comments = &self.comments;
        let under = comments.rows.get(&row);
        // Nearly every row, on nearly every frame.
        let marked = comments.hover.is_some()
            || comments.drag.is_some()
            || comments.cursor.is_some()
            || comments.field.is_some();
        if self.embedded || !(marked || under.is_some()) {
            return element;
        }
        let Some(snapshot) = &self.review else {
            return element;
        };
        let Some(line) = snapshot.lines.get(row) else {
            return element;
        };
        if self.split && self.split_pairing.secondary.get(row) == Some(&true) {
            // Its pair's row draws it, and what is under it.
            return element;
        }
        let theme = *theme::get(cx);
        let folded = self.collapsed_files.contains(&line.file_index);
        let mut over = Vec::new();
        if !folded {
            let keyboard = self.comments.focus.is_focused(window);
            for side in [Side::Old, Side::New] {
                let line = if self.split {
                    self.half(row, side)
                } else {
                    Some(row)
                };
                let Some(line) = line else {
                    continue;
                };
                if let Some(mark) = self.mark(line, side, keyboard) {
                    over.push(self.mark_overlay(mark, side, &theme));
                }
                let hover = self.comments.hover.filter(|_| self.comments.drag.is_none());
                if hover == Some(Spot { line, side }) {
                    over.push(self.add_button(Spot { line, side }, theme, cx));
                }
            }
        }
        let place = match line.kind {
            LineKind::FileHeader => Place::Outdated,
            LineKind::Gap(_) => Place::Hidden,
            _ => Place::Line,
        };
        let replying = self.comments.replying_to().is_some();
        let mut cards = Vec::new();
        for item in under.into_iter().flatten() {
            match item {
                // A reply's field is in its thread's card.
                Item::Field if replying && !folded => {}
                // The field stays in sight when its file is folded.
                Item::Field => cards.extend(self.field_card(theme, cx)),
                Item::Draft(ix) if !folded => cards.push(self.draft_card(*ix, place, theme, cx)),
                Item::Thread(ix) if !folded => cards.push(self.thread_card(*ix, place, theme, cx)),
                Item::Draft(_) | Item::Thread(_) => {}
            }
        }
        if over.is_empty() && cards.is_empty() {
            return element;
        }
        let has_cards = !cards.is_empty();
        div()
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .child(
                div()
                    .relative()
                    .w_full()
                    .min_w_0()
                    .child(element)
                    .children(over),
            )
            .children(has_cards.then(|| {
                self.pinned_row(
                    div()
                        .w_full()
                        .min_w_0()
                        .px(DynamicSpacing::Base12.px(&theme))
                        .py(DynamicSpacing::Base08.px(&theme))
                        .flex()
                        .flex_col()
                        .gap(DynamicSpacing::Base08.px(&theme))
                        .children(cards)
                        .into_any_element(),
                )
            }))
            .into_any_element()
    }

    /// The part of a row that `side` is drawn in, laid over it.
    fn side_overlay(&self, side: Side) -> gpui::Div {
        let area = div().absolute().top_0().bottom_0();
        match (self.split, side) {
            (false, _) => area.left_0().w_full(),
            (true, Side::Old) => area.left_0().w(gpui::relative(0.5)),
            (true, Side::New) => area.left(gpui::relative(0.5)).w(gpui::relative(0.5)),
        }
    }

    fn mark_overlay(&self, mark: Mark, side: Side, theme: &Theme) -> AnyElement {
        let area = self.side_overlay(side).bg(theme.overlay);
        match mark {
            Mark::Picked => area.border_l_2().border_color(theme.accent),
            Mark::Cursor => area
                .debug_selector(|| "review-line-cursor".to_string())
                .border_2()
                .border_color(theme.focus_ring),
        }
        .into_any_element()
    }

    /// The + on the seam between the line's number and its code, over neither.
    fn add_button(&self, spot: Spot, theme: Theme, cx: &mut Context<Self>) -> AnyElement {
        let lines = self.review.as_ref().map(|review| &review.lines);
        let number = lines.and_then(|lines| number(&lines[spot.line], spot.side));
        let name = tr!(
            "sidepane.comment_on_line",
            line = number.unwrap_or_default()
        );
        let size = ButtonSize::Compact.height(&theme);
        let button = IconButton::new("review-comment-add", "icons/plus.svg")
            .size(ButtonSize::Compact)
            .ink(theme.text_primary)
            .tip(name)
            .on_mouse_down(
                &theme,
                cx.listener(move |this, _: &MouseDownEvent, window, cx| {
                    // The press is the button's: it moves no focus and starts
                    // nothing else in the row.
                    window.prevent_default();
                    cx.stop_propagation();
                    this.comments.drag = Some(Picked {
                        from: spot.line,
                        to: spot.line,
                        side: spot.side,
                    });
                    cx.notify();
                }),
            )
            .debug_selector(|| "review-comment-add".to_string());
        self.side_overlay(spot.side)
            .child(
                div()
                    .absolute()
                    .top_0()
                    .left(px(diff_gutter_width()) - size * 0.5)
                    .size(size)
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(Radius::Compact.px(&theme))
                    .bg(theme.surface_elevated)
                    .child(button),
            )
            .into_any_element()
    }

    /// Notes where a card is drawn while the diff is on its way to it.
    pub(super) fn measured(&self, id: &str) -> Option<impl IntoElement> {
        let follow = self.comments.follow.as_ref()?;
        (follow.card.as_deref() == Some(id)).then(|| {
            let bounds_of = self.comments.card_bounds.clone();
            gpui::canvas(
                move |bounds, _, _| bounds_of.set(Some(bounds)),
                |_, _, _, _| {},
            )
            .absolute()
            .size_full()
        })
    }

    /// The face the field and the cards share.
    pub(super) fn card(id: impl Into<gpui::ElementId>, theme: &Theme) -> gpui::Stateful<gpui::Div> {
        div()
            .id(id)
            .w_full()
            .min_w_0()
            .rounded(Radius::Large.px(theme))
            .border_1()
            .border_color(theme.hairline())
            .bg(theme.page_fill(theme.surface_elevated))
            .text_size(TextSize::Small.px(theme))
    }

    /// What a card is about: its lines, or that it is a reply.
    fn place_name(kind: &DraftKind) -> String {
        match kind {
            DraftKind::Comment(anchor) => lines_name(anchor),
            DraftKind::Reply { .. } => tr!("transcript.review_reply"),
        }
    }

    pub(super) fn draft_card(
        &self,
        ix: usize,
        at: Place,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let draft = &self.comments.view.drafts[ix];
        let place = Self::place_name(&draft.kind);
        let anchor = match &draft.kind {
            DraftKind::Comment(anchor) => Some(anchor),
            DraftKind::Reply { .. } => None,
        };
        let code = anchor.filter(|_| at != Place::Line);
        let code = code.map(|anchor| self.original_code(&draft.id, anchor, at, theme, cx));
        let (edit, remove) = (draft.id.clone(), draft.id.clone());
        let (open_id, remove_id) = (
            format!("review-draft-open-{}", draft.id),
            format!("review-draft-drop-{}", draft.id),
        );
        // One row per line: GPUI has no pre-wrap.
        let body = draft.body.lines().map(|line| {
            let line = if line.is_empty() { " " } else { line };
            div()
                .w_full()
                .min_w_0()
                .whitespace_normal()
                .child(line.to_string())
        });
        let open = div()
            .id(gpui::ElementId::Name(open_id.clone().into()))
            .debug_selector(move || open_id.clone())
            .role(Role::Button)
            .aria_label(tr!("sidepane.comment_edit", lines = place.clone()))
            .tab_index(0)
            .focus_ring_reserved(&theme)
            .flex_1()
            .min_w_0()
            .px(DynamicSpacing::Base12.px(&theme))
            .py(DynamicSpacing::Base08.px(&theme))
            .rounded(Radius::Large.px(&theme))
            .flex()
            .flex_col()
            .gap(DynamicSpacing::Base04.px(&theme))
            .cursor_pointer()
            .lift(&theme, Lift::glass(&theme))
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                this.edit_draft(&edit, window, cx);
            }))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(DynamicSpacing::Base08.px(&theme))
                    .text_color(theme.text_muted)
                    .child(Badge::new(tr!("sidepane.comment_draft"), Tone::Neutral).render(&theme))
                    .children((at == Place::Outdated).then(|| {
                        Badge::new(tr!("sidepane.comment_outdated"), Tone::Warning).render(&theme)
                    }))
                    .child(place),
            )
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .text_color(theme.text_primary)
                    .children(body),
            );
        let id = gpui::ElementId::Name(format!("review-draft-card-{}", draft.id).into());
        let card = if at == Place::Thread {
            // Set off from the comments that were sent, without a card in a card.
            div()
                .id(id)
                .w_full()
                .min_w_0()
                .rounded(Radius::Large.px(&theme))
                .bg(theme.overlay)
        } else {
            let current = self.comments.current.as_ref() == Some(&draft.id);
            let away = self.comments.away_at(&draft.id).filter(|_| at == Place::Away);
            self.thread_keys(Self::card(id, &theme), away.map(|at| at as isize), cx)
                .relative()
                .when(current, |card| card.border_color(theme.accent))
                .children(self.measured(&draft.id))
        };
        let row = div()
            .w_full()
            .min_w_0()
            .flex()
            .items_start()
        .child(reachable(&format!("review-draft-open-{}", draft.id), at, open).grow())
        .child(
            div()
                .flex_none()
                .p(DynamicSpacing::Base06.px(&theme))
                .child(reachable(
                    &format!("review-draft-drop-{}", draft.id),
                    at,
                    IconButton::new(
                        gpui::ElementId::Name(remove_id.clone().into()),
                        "icons/x.svg",
                    )
                    .size(ButtonSize::Compact)
                    .ink(theme.text_muted)
                    .tip(tr!("composer.review_draft_remove"))
                    .on_click(
                        &theme,
                        cx.listener(move |_, _: &ClickEvent, _, cx| {
                            cx.emit(ReviewCommentEvent::Remove(remove.clone()));
                        }),
                    )
                    .tab_index(0)
                    .debug_selector(move || remove_id.clone()),
                )),
        );
        card.child(row)
            .children(code.map(|code| {
                div()
                    .px(DynamicSpacing::Base12.px(&theme))
                    .pb(DynamicSpacing::Base08.px(&theme))
                    .child(code)
            }))
            .into_any_element()
    }

    pub(super) fn field_card(&self, theme: Theme, cx: &mut Context<Self>) -> Option<AnyElement> {
        let field = self.comments.field.as_ref()?;
        // In its thread's card it needs no frame of its own.
        let in_thread = match &field.kind {
            DraftKind::Reply { .. } if self.comments.field_is_away() => true,
            DraftKind::Reply { .. } => field
                .spot
                .is_some_and(|spot| !self.collapsed_files.contains(&spot.file)),
            DraftKind::Comment(_) => false,
        };
        let loose = field.spot.is_none() && !in_thread;
        let place = match &field.kind {
            // Away from its line it names the file too.
            DraftKind::Comment(anchor) if loose => {
                format!("{}{}", anchor.path, lines_suffix(anchor))
            }
            kind => Self::place_name(kind),
        };
        let warned = field.warned == Some(field.input.read(cx).revision());
        // While a diff loads nobody knows yet whether the lines are gone.
        let lost = loose
            && matches!(field.kind, DraftKind::Comment(_))
            && self.review.is_some()
            && !self.review_loading
            && !matches!(self.comments.paths, Paths::Waiting(_));
        let lost = lost.then(|| {
            if field.outdated {
                Badge::new(tr!("sidepane.comment_outdated"), Tone::Warning)
            } else {
                Badge::new(tr!("sidepane.comment_elsewhere"), Tone::Neutral)
            }
        });
        let warning = warned.then(|| {
            let text = tr!("sidepane.comment_discard_warning");
            div()
                .id("review-comment-warning")
                .debug_selector(|| "review-comment-warning".to_string())
                .role(Role::Alert)
                .aria_label(text.clone())
                .min_w_0()
                .text_color(theme.warning)
                .child(text)
        });
        let save = if field.saved.is_some() {
            tr!("common.save")
        } else if matches!(field.kind, DraftKind::Reply { .. }) {
            tr!("sidepane.comment_reply")
        } else {
            tr!("sidepane.comment_add")
        };
        let frame = if in_thread {
            div()
                .id("review-comment-field")
                .w_full()
                .min_w_0()
                .text_size(TextSize::Small.px(&theme))
        } else {
            Self::card("review-comment-field", &theme).p(DynamicSpacing::Base08.px(&theme))
        };
        Some(
            frame
                .relative()
                .children(self.measured(&field.id))
                .debug_selector(|| "review-comment-field".to_string())
                .role(Role::Group)
                .aria_label(place.clone())
                .on_action(
                    cx.listener(|this, _: &crate::ReviewCommentSave, window, cx| {
                        this.save_field(window, cx)
                    }),
                )
                .on_action(
                    cx.listener(|this, _: &crate::ReviewCommentCancel, window, cx| {
                        this.cancel_field(window, cx)
                    }),
                )
                .flex()
                .flex_col()
                .gap(DynamicSpacing::Base08.px(&theme))
                .child(
                    div()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .gap(DynamicSpacing::Base08.px(&theme))
                        .text_color(theme.text_muted)
                        .children(lost.map(|badge| badge.render(&theme)))
                        .child(div().min_w_0().truncate().child(place)),
                )
                .child(
                    TextField::new(field.input.clone())
                        .multiline(theme.ui_px(64.))
                        .render(&theme),
                )
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(DynamicSpacing::Base08.px(&theme))
                        .children(warning)
                        .child(div().flex_1())
                        .child(
                            Button::new("review-comment-cancel", ButtonVariant::Ghost)
                                .label(tr!("sidebar.cancel"))
                                .size(ButtonSize::Medium)
                                .on_click(
                                    &theme,
                                    cx.listener(|this, _: &ClickEvent, window, cx| {
                                        this.cancel_field(window, cx)
                                    }),
                                ),
                        )
                        .child(
                            Button::new("review-comment-save", ButtonVariant::Secondary)
                                .label(save.clone())
                                .size(ButtonSize::Medium)
                                .tip(format!(
                                    "{save} ({})",
                                    crate::platform::shortcuts::label("secondary-enter")
                                ))
                                .on_click(
                                    &theme,
                                    cx.listener(|this, _: &ClickEvent, window, cx| {
                                        this.save_field(window, cx)
                                    }),
                                )
                                .debug_selector(|| "review-comment-save".to_string()),
                        ),
                )
                .into_any_element(),
        )
    }

    /// The field above the diff, when its lines are not in it.
    pub(super) fn loose_field(
        &self,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let field = self.comments.field.as_ref()?;
        if field.spot.is_some() || self.comments.field_is_away() {
            return None;
        }
        let card = self.field_card(theme, cx)?;
        Some(
            div()
                .flex_none()
                .w_full()
                .px(DynamicSpacing::Base12.px(&theme))
                .py(DynamicSpacing::Base08.px(&theme))
                .border_b_1()
                .border_color(theme.hairline())
                .child(card)
                .into_any_element(),
        )
    }
}
