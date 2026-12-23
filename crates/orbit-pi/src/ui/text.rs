//! One line of text that ends in "…" at the width it is painted at.
//!
//! GPUI 0.2.2's text element truncates at its *first* measurement and keeps
//! that result for the frame: a `nowrap` line has no wrap width, so the cache
//! check in `TextLayout::layout` accepts any later call. Inside a flex row the
//! first measurement is taffy's intrinsic pass, which has no definite width, so
//! `truncate()` on a flex child never truncates. The whole line is shaped,
//! the box clips it, and the cut lands mid-glyph with no ellipsis. A
//! `min_w_0` descendant can also be measured at zero first, which paints a lone
//! `…`.
//!
//! [`EllipsizedLine`] measures as its full text (its intrinsic width, so a
//! content-sized chip still fits its label), takes its parent's width in the
//! final layout, and shapes and truncates the text only in prepaint, when its
//! bounds are known. Font, size, weight, line height and color come from the
//! inherited text style, so the caller styles the wrapping `div` as before.

use gpui::{
    px, size, App, Bounds, ContentMask, Element, ElementId, GlobalElementId, InspectorElementId,
    LayoutId, Pixels, ShapedLine, SharedString, Window,
};
use std::cell::RefCell;
use std::rc::Rc;

/// The suffix a cut line ends in.
const ELLIPSIS: &str = "\u{2026}";

/// One line of inherited-style text, ellipsized at its painted width.
pub(crate) struct EllipsizedLine {
    text: SharedString,
    number_id: Option<ElementId>,
    painted: Rc<RefCell<SharedString>>,
}

/// A single-line readout keyed by its metric within the surrounding row.
/// Use a stable key independent of the displayed value.
pub(crate) fn number(id: impl Into<ElementId>, text: impl Into<SharedString>) -> EllipsizedLine {
    EllipsizedLine {
        number_id: Some(id.into()),
        ..EllipsizedLine::new(text)
    }
}

impl EllipsizedLine {
    pub(crate) fn new(text: impl Into<SharedString>) -> Self {
        Self {
            text: text.into(),
            number_id: None,
            painted: Default::default(),
        }
    }

    /// The text as last painted, ellipsis included.
    #[cfg(test)]
    pub(crate) fn painted(&self) -> Rc<RefCell<SharedString>> {
        self.painted.clone()
    }
}


impl Element for EllipsizedLine {
    type RequestLayoutState = ();
    type PrepaintState = Option<ShapedLine>;

    fn id(&self) -> Option<ElementId> {
        self.number_id.clone()
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        _: &mut App,
    ) -> (LayoutId, ()) {
        let line_height = window.line_height();
        let mut style = gpui::Style::default();
        // The final layout gives the line its parent's width; only the
        // intrinsic pass (no definite width) asks the measure below.
        if self.number_id.is_none() {
            style.size.width = gpui::relative(1.).into();
        }
        style.size.height = line_height.into();
        let text_style = window.text_style();
        let font_size = text_style.font_size.to_pixels(window.rem_size());
        let run = text_style.to_run(self.text.len());
        let text = self.text.clone();
        let layout_id = window.request_measured_layout(style, move |known, _, window, _| {
            let width = known.width.unwrap_or_else(|| {
                if text.is_empty() {
                    return px(0.);
                }
                window
                    .text_system()
                    .shape_line(text.clone(), font_size, std::slice::from_ref(&run), None)
                    .width
                    .ceil()
            });
            size(width, known.height.unwrap_or(line_height))
        });
        (layout_id, ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        _: &mut App,
    ) -> Self::PrepaintState {
        // The whole line, however little of it fits.
        window.report_text_to_a11y(&self.text, bounds);
        let style = window.text_style();
        let font_size = style.font_size.to_pixels(window.rem_size());
        let runs = [style.to_run(self.text.len())];
        // Truncation adds up single letters, without kerning, so it can cut a
        // line that fits: the box above is measured from the shaped text.
        let whole = window
            .text_system()
            .shape_line(self.text.clone(), font_size, &runs, None);
        if whole.width <= bounds.size.width {
            *self.painted.borrow_mut() = self.text.clone();
            return Some(whole);
        }
        let (display, runs) = window
            .text_system()
            .line_wrapper(style.font(), font_size)
            .truncate_line(self.text.clone(), bounds.size.width, ELLIPSIS, &runs, gpui::TruncateFrom::End);
        *self.painted.borrow_mut() = display.clone();
        Some(
            window
                .text_system()
                .shape_line(display, font_size, &runs, None),
        )
    }

    fn paint(
        &mut self,
        id: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        line: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let Some(line) = line else { return };
        let line_height = window.line_height();
        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            if let Some(id) = id {
                crate::motion::number::paint(id, line, bounds, window, cx);
            } else {
                line.paint(bounds.origin, line_height, gpui::TextAlign::Left, None, window, cx).ok();
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{
        div, point, AppContext, Context, InteractiveElement, IntoElement, ParentElement, Render, Styled,
        TestAppContext,
    };

    const LONG: &str = "Service details sample data for the admin dashboard, and then some";

    /// The three shapes a sidebar session row nests a line in.
    #[derive(Clone, Copy, Debug)]
    enum Shape {
        /// `flex_1 min_w_0` beside a fixed slot (title + status).
        BesideSlot,
        /// Inside a padded card and a `flex_1 min_w_0` column (the preview).
        InColumn,
        /// A content-sized chip capped by `max_w` (the workspace label).
        Chip,
    }

    struct Probe {
        shape: Shape,
        text: &'static str,
        painted: Rc<RefCell<SharedString>>,
    }

    impl Render for Probe {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let line = EllipsizedLine::new(self.text);
            self.painted = line.painted();
            let cell = div()
                .debug_selector(|| "cell".into())
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .child(line);
            match self.shape {
                Shape::BesideSlot => div()
                    .w_full()
                    .flex()
                    .items_center()
                    .child(cell)
                    .child(div().flex_none().w(px(40.)).h(px(10.))),
                Shape::InColumn => div().w_full().child(
                    div().w_full().flex().px(px(8.)).child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(div().w_full().flex().items_center().child(cell)),
                    ),
                ),
                Shape::Chip => div().w_full().flex().child(
                    div()
                        .debug_selector(|| "chip".into())
                        .max_w(px(110.))
                        .min_w_0()
                        .flex()
                        .flex_shrink_1()
                        .items_center()
                        .gap(px(4.))
                        .child(div().flex_none().size(px(12.)))
                        .child(cell),
                ),
            }
        }
    }

    fn paint(
        cx: &mut TestAppContext,
        shape: Shape,
        text: &'static str,
    ) -> (SharedString, Bounds<Pixels>, Option<Bounds<Pixels>>) {
        let cx = cx.add_empty_window();
        let probe = cx.update(|_, cx| {
            cx.new(|_| Probe {
                shape,
                text,
                painted: Default::default(),
            })
        });
        cx.draw(point(px(0.), px(0.)), size(px(200.), px(60.)), |_, _| {
            probe.clone().into_element()
        });
        let painted = probe.update(cx, |probe, _| probe.painted.borrow().clone());
        (
            painted,
            cx.debug_bounds("cell").expect("cell"),
            cx.debug_bounds("chip"),
        )
    }

    /// GPUI's own `truncate()` never cuts a flex child (it keeps its first,
    /// unconstrained measurement), so a long line clipped mid-glyph. Every
    /// shape a sidebar row uses now ends a long line in "…" inside its cell.
    #[gpui::test]
    fn a_long_line_ends_in_an_ellipsis_inside_its_cell(cx: &mut TestAppContext) {
        for shape in [Shape::BesideSlot, Shape::InColumn, Shape::Chip] {
            let (painted, cell, _) = paint(cx, shape, LONG);
            assert!(painted.ends_with(ELLIPSIS), "{shape:?}: {painted:?}");
            assert!(painted.len() < LONG.len(), "{shape:?}: {painted:?}");
            assert!(cell.right() <= px(200.), "{shape:?}: {cell:?}");
        }
    }

    /// A line that fits is painted as written, and a content-sized chip still
    /// sizes itself to its label: the line measures as its full text.
    #[gpui::test]
    fn a_short_line_is_left_whole_and_sizes_its_chip(cx: &mut TestAppContext) {
        let (painted, cell, chip) = paint(cx, Shape::Chip, "orbit");
        assert_eq!(painted.as_ref(), "orbit");
        let chip = chip.expect("chip");
        assert!(cell.size.width > px(0.), "the label has room: {cell:?}");
        assert!(
            chip.size.width < px(110.),
            "the chip hugs a short label: {chip:?}"
        );
        let (painted, _, _) = paint(cx, Shape::BesideSlot, "Fix sidebar");
        assert_eq!(painted.as_ref(), "Fix sidebar");
    }
}
