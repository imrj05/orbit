//! The virtualized list: GPUI's `list()` with its one load-bearing layout
//! rule pinned.
//!
//! `list()`'s default sizing is `Auto`, which has no intrinsic height. Laid out
//! as a plain block child it gets height 0, `prepaint_items` clears its items,
//! and **nothing paints** — while the overdraw probe still renders a few rows,
//! which makes the bug look intermittent. [`virtual_list`] always fills its
//! parent's height; the parent must be a `flex_1` + `min_h_0` column (or have
//! a definite height), and the list must never be wrapped in an outer
//! `overflow_y_scroll()` — it scrolls itself.
//!
//! The state (`ListState`: count, alignment, overdraw, scroll handler) and the
//! row renderer stay with the surface; this owns only the element's layout.

use gpui::{
    canvas, div, list, px, AnyElement, App, Edges, ElementId, FocusHandle, InteractiveElement,
    IntoElement, List, ListState, ParentElement, Pixels, RenderOnce, Styled, Window,
};
use std::cell::Cell;
use std::rc::Rc;

/// A virtualized list over `state` that fills its parent's height. Chain
/// `.w_full()` (or `.size_full()`) where the parent does not stretch it.
pub(crate) fn virtual_list(
    state: ListState,
    render_item: impl FnMut(usize, &mut Window, &mut App) -> AnyElement + 'static,
) -> List {
    list(state, render_item).h_full()
}

/// A control in a list row that can be taller than the list: when the keyboard
/// reaches the control, the list scrolls it into view. Only then, so that the
/// wheel can leave it again.
#[derive(IntoElement)]
pub(crate) struct RevealOnFocus {
    id: ElementId,
    /// Covered at the top of the list, by a sticky header.
    covered: Pixels,
    /// Room for a ring that is drawn around the control.
    ring: Pixels,
    grow: bool,
    focus: Option<FocusHandle>,
    child: AnyElement,
}

impl RevealOnFocus {
    pub(crate) fn new(id: impl Into<ElementId>, child: impl IntoElement) -> Self {
        Self {
            id: id.into(),
            covered: px(0.),
            ring: px(0.),
            grow: false,
            focus: None,
            child: child.into_any_element(),
        }
    }

    pub(crate) fn below(mut self, covered: Pixels) -> Self {
        self.covered = covered;
        self
    }

    pub(crate) fn ringed(mut self) -> Self {
        self.ring = px(4.);
        self
    }

    /// The control's own focus, needed when it goes from one row to another.
    /// Whether the keyboard is *inside* something is known from the last frame,
    /// when it was in the other row: the list would jump one frame late, over
    /// what the reader did since.
    pub(crate) fn focused_by(mut self, focus: &FocusHandle) -> Self {
        self.focus = Some(focus.clone());
        self
    }

    /// Take the room left in a row, for a control that does.
    pub(crate) fn grow(mut self) -> Self {
        self.grow = true;
        self
    }
}

impl RenderOnce for RevealOnFocus {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let state = window.use_keyed_state(self.id, cx, |_, cx| {
            // It only tells whether the keyboard is on the control inside.
            let handle: FocusHandle = cx.focus_handle().tab_stop(false);
            (handle, Rc::new(Cell::new(false)))
        });
        let (handle, had_focus) = state.read(cx).clone();
        let (covered, ring, focus) = (self.covered, self.ring, self.focus);
        let frame = div().track_focus(&handle.clone()).relative().min_w_0();
        let frame = if self.grow { frame.flex_1() } else { frame };
        frame
            .child(self.child)
            .child(
                canvas(
                    move |bounds, window, cx| {
                        let focused = match &focus {
                            Some(focus) => focus.is_focused(window),
                            None => handle.contains_focused(window, cx),
                        };
                        if focused && !had_focus.replace(focused) {
                            window.request_autoscroll(bounds.extend(Edges {
                                top: covered,
                                bottom: ring,
                                ..Edges::default()
                            }));
                        }
                        had_focus.set(focused);
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .top_0()
                .left_0()
                .size_full(),
            )
    }
}

/// How far a sticky row `next_index` pushes the current one up as it
/// enters the viewport: zero until it overlaps, then negative by the
/// overlap. `None` when there is no following row.
pub(crate) fn sticky_push_offset(list: &ListState, next_index: Option<usize>) -> gpui::Pixels {
    next_index
        .and_then(|next_index| {
            let bounds = list.bounds_for_item(next_index)?;
            let viewport = list.viewport_bounds();
            let y_in_viewport = bounds.origin.y - viewport.origin.y;
            (y_in_viewport < bounds.size.height).then_some(y_in_viewport - bounds.size.height)
        })
        .unwrap_or(gpui::px(0.))
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{
        div, point, px, size, AppContext, Context, InteractiveElement, IntoElement, ListAlignment,
        ParentElement, Render,
    };

    struct Host(ListState);

    impl Render for Host {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div().size_full().flex().flex_col().child(
                div()
                    .id("list-parent")
                    .flex_1()
                    .min_h_0()
                    .child(virtual_list(self.0.clone(), |ix, _, _| {
                        div()
                            .id(("row", ix))
                            .debug_selector(move || format!("row-{ix}"))
                            .h(px(20.))
                            .into_any_element()
                    })),
            )
        }
    }

    /// The contract the component exists for: inside a `flex_1 min_h_0`
    /// parent the list gets a real height and paints rows past the overdraw
    /// probe, not an empty 0px box.
    #[gpui::test]
    fn the_list_fills_its_flex_parent_and_paints_its_rows(cx: &mut gpui::TestAppContext) {
        let cx = cx.add_empty_window();
        let state = ListState::new(100, ListAlignment::Top, px(0.));
        let view = cx.update(|_, cx| cx.new(|_| Host(state.clone())));
        let _ = cx.draw(point(px(0.), px(0.)), size(px(300.), px(400.)), |_, _| {
            view.clone().into_element()
        });
        assert_eq!(state.viewport_bounds().size.height, px(400.));
        // 400px of 20px rows: the last visible row painted, the next one not.
        assert!(cx.debug_bounds("row-19").is_some(), "visible rows paint");
        assert!(cx.debug_bounds("row-30").is_none(), "rows stay virtualized");
    }
}
