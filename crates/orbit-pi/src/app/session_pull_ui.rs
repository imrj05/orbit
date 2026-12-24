//! Session details: the branch's pull request and the access mode in force.
//!
//! The pull request is the Git page's own reading ([`GitPanel::branch_pull_view`]),
//! so the two surfaces always agree.
//!
//! [`GitPanel::branch_pull_view`]: crate::git_panel::GitPanel::branch_pull_view

use super::session::{SESSION_DETAILS_ROW_H, SESSION_DETAILS_TEXT};
use super::*;
use gpui::{Div, Stateful};

use crate::git_panel::branch_pull::{
    pull_checks, pull_merge, pull_state, BranchPullView, PullStatus,
};
use crate::git_panel::review_parts;
use crate::theme::tokens::{DynamicSpacing, IconSize};
use crate::ui::button::{Button, ButtonVariant};
use crate::ui::prelude::*;

/// What a button in the section does.
#[derive(Clone, Copy)]
enum PullAction {
    Open(u64),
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

    pub(super) fn access_row(&self, theme: Theme) -> Stateful<Div> {
        let mode = self.session_access_mode();
        let tip = match &self.remote {
            Some(host) => tr!("remote.access_chip_tip", host = host.name.clone()),
            None => mode.description(),
        };
        Self::details_row(
            "sess-access",
            mode.icon(),
            tr!("session.access"),
            Some(mode.label()),
            theme,
        )
        .debug_selector(|| "sess-access".into())
        .tip(tip)
    }

    /// The pull request section, or `None` where there is nothing to say.
    pub(super) fn pull_section(&self, theme: Theme, cx: &Context<Self>) -> Option<Div> {
        let branch = self.branch.as_ref().map(|branch| branch.name.as_str());
        let view = if self.remote.is_some() {
            BranchPullView::Hidden
        } else {
            self.git_panel.read(cx).branch_pull_view(branch)
        };
        let section = Self::details_section(tr!("git_panel.pull_request_kind"), true, theme)
            .debug_selector(|| "sess-pull".into());
        let note = |text: String, tip: Option<String>| {
            div()
                .id("sess-pull-note")
                .flex_1()
                .min_w_0()
                .flex()
                .when_some(tip, |note, tip| note.tip(tip))
                .child(Self::details_meta_left(text, theme))
        };
        Some(match view {
            BranchPullView::Hidden => return None,
            BranchPullView::Loading => {
                section.child(Self::pull_line(theme).child(note(tr!("git_panel.loading"), None)))
            }
            BranchPullView::Missing => section.child(
                Self::pull_line(theme)
                    .child(note(
                        tr!("git_panel.gh_missing_title"),
                        Some(tr!("git_panel.gh_missing_body")),
                    ))
                    .child(self.pull_button(PullAction::Retry, theme, cx)),
            ),
            BranchPullView::SignedOut => section.child(
                Self::pull_line(theme)
                    .child(note(
                        tr!("git_panel.gh_auth_title"),
                        Some(tr!("session.pull_sign_in_hint")),
                    ))
                    .child(self.pull_button(PullAction::Retry, theme, cx)),
            ),
            BranchPullView::Failed(error) => section.child(
                Self::pull_line(theme)
                    .child(note(
                        tr!("session.pull_read_failed"),
                        Some(error.trim().to_string()),
                    ))
                    .child(self.pull_button(PullAction::Retry, theme, cx)),
            ),
            BranchPullView::None { can_create } => section.child(
                Self::pull_line(theme)
                    .child(note(tr!("session.pull_none"), None))
                    .children(can_create.then(|| self.pull_button(PullAction::Create, theme, cx))),
            ),
            BranchPullView::Found(pull) => {
                let (state, color, glyph) = pull_state(pull, theme);
                let mut section = section.child(
                    Self::pull_line(theme)
                        .child(icon(glyph, IconSize::Medium.px(&theme), color))
                        .child(
                            div()
                                .id("sess-pull-title")
                                .flex_1()
                                .min_w_0()
                                .whitespace_normal()
                                .line_clamp(2)
                                .text_size(SESSION_DETAILS_TEXT.px(&theme))
                                .text_color(theme.text_primary)
                                .tip(pull.title.clone())
                                .child(format!("#{} {}", pull.number, pull.title)),
                        )
                        .child(
                            div()
                                .flex_none()
                                .text_size(SESSION_DETAILS_TEXT.px(&theme))
                                .text_color(theme.text_muted)
                                .child(state),
                        ),
                );
                // Checks, review and merge readiness are about what is left to
                // do; a merged or closed pull request has nothing left.
                if pull.is_open() {
                    let rows = [
                        ("sess-pull-checks", tr!("git_panel.checks"), pull_checks(pull, theme)),
                        ("sess-pull-review", tr!("git_panel.review"), review_parts(pull, theme)),
                        ("sess-pull-merge", tr!("git_panel.merge"), pull_merge(pull, theme)),
                    ];
                    section = section.children(rows.into_iter().filter_map(|(id, label, status)| {
                        status.map(|status| Self::pull_status_row(id, label, status, theme))
                    }));
                }
                section.child(
                    Self::pull_line(theme).child(self.pull_button(
                        PullAction::Open(pull.number),
                        theme,
                        cx,
                    )),
                )
            }
        })
    }

    /// One line of the section: a note, a status, or its action.
    fn pull_line(theme: Theme) -> Div {
        div()
            .min_h(theme.ui_px(SESSION_DETAILS_ROW_H))
            .px(DynamicSpacing::Base12.px(&theme))
            .py(DynamicSpacing::Base04.px(&theme))
            .flex()
            .items_center()
            .gap(DynamicSpacing::Base12.px(&theme))
    }

    /// A muted label, then the status as a coloured glyph and a word.
    fn pull_status_row(
        id: &'static str,
        label: String,
        (text, color, glyph): PullStatus,
        theme: Theme,
    ) -> Div {
        Self::pull_line(theme)
            .debug_selector(move || id.into())
            .child(
                Self::details_ends(theme)
                    .child(div().text_color(theme.text_muted).child(label))
                    .child(
                        div()
                            .max_w_full()
                            .flex()
                            .items_center()
                            .gap(DynamicSpacing::Base06.px(&theme))
                            .child(icon(glyph, IconSize::Medium.px(&theme), color))
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .text_color(theme.text_primary)
                                    .child(text),
                            ),
                    ),
            )
    }

    fn pull_button(&self, action: PullAction, theme: Theme, cx: &Context<Self>) -> AnyElement {
        let (id, label) = match action {
            PullAction::Open(_) => ("sess-pull-open", tr!("session.pull_open")),
            PullAction::Create => ("sess-pull-create", tr!("git_panel.create_pr")),
            PullAction::Retry => ("sess-pull-retry", tr!("common.retry")),
        };
        let this = cx.entity();
        Button::keyed(gpui::ElementId::Name(id.into()), ButtonVariant::Secondary)
            .label(label)
            .on_click(&theme, move |_, _, cx| {
                this.update(cx, |app, cx| app.run_pull_action(action, cx));
            })
            .debug_selector(move || id.to_string())
            .into_any_element()
    }

    fn run_pull_action(&mut self, action: PullAction, cx: &mut Context<Self>) {
        match action {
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
