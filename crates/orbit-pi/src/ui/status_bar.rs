//! The composer's context row: the foot of its frame, under the input card.
//! Where the work runs (project, branch, folder, host) on the left and what is
//! happening (a transient message, send hints, the context or quota meter) on
//! the right.
//!
//! The row owns its height and insets, the Small muted type a message
//! inherits, and the split between leading and trailing items, plus the two
//! item shapes it carries. The surface owns what each item says and does, and
//! the composer's frame owns the fill behind them.

use gpui::{
    div, px, AnyElement, ElementId, InteractiveElement, IntoElement, ParentElement, SharedString,
    Styled,
};

use crate::motion::{Lift, LiftExt, Lifted};
use crate::theme::{
    tokens::{ButtonSize, DynamicSpacing, TextSize},
    Theme,
};
use crate::ui::button::button_frame;
use crate::ui::icon::icon;
use crate::ui::style::control::PressedRamp;

/// The bar. Items keep their insertion order within each side.
#[derive(Default)]
pub(crate) struct StatusBar {
    leading: Vec<AnyElement>,
    trailing: Vec<AnyElement>,
}

impl StatusBar {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    /// An item on the left: where the session runs.
    pub(crate) fn leading(mut self, item: Option<impl IntoElement>) -> Self {
        self.leading.extend(item.map(IntoElement::into_any_element));
        self
    }

    /// An item on the right: what is happening.
    pub(crate) fn trailing(mut self, item: Option<impl IntoElement>) -> Self {
        self.trailing
            .extend(item.map(IntoElement::into_any_element));
        self
    }

    pub(crate) fn render(self, theme: &Theme) -> gpui::Div {
        div()
            .debug_selector(|| "composer-context-row".to_string())
            .flex_none()
            .w_full()
            // Fixed, so a control appearing or leaving never moves the input.
            .h(ButtonSize::Medium.height(theme) + DynamicSpacing::Base16.px(theme))
            .pl(DynamicSpacing::Base04.px(theme) + DynamicSpacing::Base06.px(theme))
            .pr(DynamicSpacing::Base12.px(theme) + DynamicSpacing::Base02.px(theme))
            .flex()
            .items_center()
            .gap(DynamicSpacing::Base04.px(theme))
            .text_size(TextSize::Small.px(theme))
            .text_color(theme.text_muted)
            .children(self.leading)
            .child(div().flex_1())
            .children(self.trailing)
    }
}

/// A quiet control on the bar (the workspace folder): a Medium button frame
/// with no face until the pointer reaches it. The caller attaches the click.
pub(crate) fn status_button(
    id: impl Into<ElementId>,
    glyph: &'static str,
    label: impl Into<SharedString>,
    theme: &Theme,
) -> Lifted {
    button_frame(div().id(id.into()), theme, ButtonSize::Medium)
        .text_color(theme.text_secondary)
        .cursor_pointer()
        .lift(theme, Lift::wash(theme))
        .pressed_state(theme, PressedRamp::Wash)
        .child(icon(
            glyph,
            ButtonSize::Medium.icon_size().px(theme),
            theme.text_secondary,
        ))
        .child(label.into())
}

/// A transient message (a send failure, a branch result): one truncated line
/// that never pushes the meter off the bar.
pub(crate) fn status_message(text: impl IntoElement, theme: &Theme) -> gpui::Div {
    div()
        .max_w(px(320.))
        .truncate()
        .text_color(theme.text_muted)
        .child(text)
}
