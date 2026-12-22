//! The drawer: a panel for editing one item of a page beside the page.
//!
//! A dialog stops everything for a decision. A drawer is for a form the reader
//! fills in while looking at what it changes, so the page behind stays
//! readable: the lighter scrim, and no blur. It owns its place on the window's
//! right edge, its header with the close button, its scrolling body and its
//! action band. The caller owns the fields, the keyboard ring and what closing
//! means.
//!
//! It arrives on `Motion::Layout`, travelling in from its own edge, and leaves
//! at once like every other layer.

use gpui::{
    div, px, Anchor, AnyElement, App, ClickEvent, ElementId, FontWeight, InteractiveElement,
    IntoElement, MouseButton, ParentElement, SharedString, StatefulInteractiveElement, Styled,
    Window,
};

use crate::theme::tokens::{
    modal, workspace, ButtonSize, DynamicSpacing, ElevationIndex, Motion, TextSize,
};
use crate::theme::{self, Theme};
use crate::ui::button::IconButton;
use crate::ui::dialog::{modal_footer, scrim_tint};

/// A drawer's width before the UI font size scales it. A narrower window keeps
/// a strip of the page in sight beside it.
const WIDTH: f32 = 400.;
const PAGE_REVEAL: f32 = 48.;

type CloseHandler = Box<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

/// ```ignore
/// Drawer::new("mcp-editor", tr!("mcp.edit_server"), on_close)
///     .body(fields)
///     .actions([cancel, save])
///     .render(&theme)
/// ```
pub(crate) struct Drawer {
    id: SharedString,
    title: SharedString,
    body: Option<AnyElement>,
    actions: Vec<AnyElement>,
    on_close: CloseHandler,
}

impl Drawer {
    pub(crate) fn new(
        id: impl Into<SharedString>,
        title: impl Into<SharedString>,
        on_close: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        Self {
            id: id.into(),
            title: title.into(),
            body: None,
            actions: Vec::new(),
            on_close: Box::new(on_close),
        }
    }

    pub(crate) fn body(mut self, body: impl IntoElement) -> Self {
        self.body = Some(body.into_any_element());
        self
    }

    /// The band's buttons, Cancel first.
    pub(crate) fn actions(mut self, actions: impl IntoIterator<Item = AnyElement>) -> Self {
        self.actions.extend(actions);
        self
    }

    /// The panel. Place it in a [`drawer_layer`] with [`drawer_enter`]; the
    /// caller adds the key context's action handlers in between.
    pub(crate) fn render(self, theme: &Theme) -> gpui::Div {
        let id = self.id;
        let selector = id.clone();
        let corner = workspace::RADIUS.px(theme) - theme::tokens::BORDER_WIDTH;
        div()
            .debug_selector(move || format!("{selector}-drawer"))
            .w(theme.ui_px(WIDTH))
            .max_w_full()
            .h_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .font_family(theme::ui_font_family())
            .bg(theme.popover())
            .border_1()
            .border_color(theme.border_strong)
            // The panel continues the card it opens from: its outer corners,
            // and a straight edge where the page goes on beneath it.
            .rounded_r(workspace::RADIUS.px(theme))
            .shadow(ElevationIndex::ModalSurface.shadow(theme))
            .child(
                div()
                    .flex_none()
                    .min_h(theme.ui_px(52.))
                    .pl(modal::header_padding_x(theme))
                    .pr(DynamicSpacing::Base12.px(theme))
                    .py(DynamicSpacing::Base08.px(theme))
                    .flex()
                    .items_center()
                    .gap(DynamicSpacing::Base12.px(theme))
                    .border_b_1()
                    .border_color(theme.hairline())
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(modal::HEADLINE.px(theme))
                            .line_height(modal::HEADLINE.line_height(theme))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme.text_primary)
                            .child(self.title),
                    )
                    .child(
                        IconButton::new(
                            ElementId::Name(format!("{id}-close").into()),
                            "icons/x.svg",
                        )
                        .size(ButtonSize::Medium)
                        .tip(tr!("common.close"))
                        .on_click(theme, self.on_close),
                    ),
            )
            .child(
                div()
                    .id(ElementId::Name(format!("{id}-body").into()))
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .text_size(TextSize::Default.px(theme))
                    .p(modal::header_padding_x(theme))
                    .children(self.body),
            )
            .child(
                // The band rounds a dialog's two corners; here only one is the
                // panel's.
                modal_footer(theme)
                    .rounded_none()
                    .rounded_br(corner)
                    .children(self.actions),
            )
    }
}

/// The full-window layer a drawer opens in: it takes every click, and dims the
/// page without hiding it. Add an id and what a click on the page does.
///
/// The panel sits inside the workspace card's own margin. Where the app draws
/// the window's buttons it starts below them, so its close button is never
/// under the window's.
pub(crate) fn drawer_layer(theme: &Theme) -> gpui::Div {
    let inset = DynamicSpacing::Base08.px(theme);
    let top = if crate::platform::draws_window_controls() {
        inset + ButtonSize::Large.height(theme) + inset
    } else {
        inset
    };
    div()
        .absolute()
        .inset_0()
        .occlude()
        .child(scrim_tint(theme.scrim(), theme))
        .pl(px(PAGE_REVEAL))
        .pr(inset)
        .pt(top)
        .pb(inset)
        .flex()
        .justify_end()
}

/// The drawer's entrance, from the edge it is attached to.
pub(crate) fn drawer_enter(
    panel: impl Styled + IntoElement + 'static,
    id: impl Into<SharedString>,
    theme: &Theme,
) -> AnyElement {
    crate::motion::enter(panel, id, theme, Motion::Layout, Some(Anchor::RightCenter))
}
