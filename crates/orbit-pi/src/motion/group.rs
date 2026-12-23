//! What sits inside a control follows the control's own hover.
//!
//! GPUI's `.group_hover(…)` restyles a child on the frame the pointer reaches its
//! parent, so an icon brightened at once while the button around it was still
//! fading, and a row's hidden actions popped in over a wash that eased. A fading
//! control now publishes how far its hover has run under its `.group(…)` name
//! while it paints its children, and a [`GroupFade`] inside reads that number:
//! one clock, so the two cannot drift apart.
//!
//! Where nothing publishes (Reduce Motion, or a group that is not a fading
//! control) the plain `group_hover` applies, which is the same end state.

use gpui::{
    AnyElement, App, Bounds, Element, ElementId, GlobalElementId, Hsla, InspectorElementId,
    InteractiveElement, LayoutId, ParentElement, Pixels, SharedString, StyleRefinement, Styled,
    Window,
};
use std::cell::RefCell;

use super::blend;

thread_local! {
    /// The fading groups being painted, outermost first.
    static PAINTING: RefCell<Vec<(SharedString, f32)>> = const { RefCell::new(Vec::new()) };
}

/// Paint a control's children with its hover published under its group name.
pub(super) fn publish<R>(group: Option<SharedString>, value: f32, paint: impl FnOnce() -> R) -> R {
    let Some(group) = group else {
        return paint();
    };
    PAINTING.with(|groups| groups.borrow_mut().push((group, value)));
    let painted = paint();
    PAINTING.with(|groups| groups.borrow_mut().pop());
    painted
}

/// The nearest fading control wearing `group`, and how far its hover has run.
fn progress(group: &SharedString) -> Option<f32> {
    PAINTING.with(|groups| {
        groups
            .borrow()
            .iter()
            .rev()
            .find(|(name, _)| name == group)
            .map(|(_, value)| *value)
    })
}

/// What a child does as its group's hover arrives.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Follow {
    /// Appears: hidden at rest, opaque under the pointer.
    Reveal,
    Ink(Hsla),
    Fill(Hsla),
    Edge(Hsla),
}

impl Follow {
    fn at(self, style: &mut StyleRefinement, value: f32) {
        let from = |rest: Option<Hsla>, end: Hsla| {
            blend(rest.unwrap_or_else(|| end.opacity(0.0)), end, value)
        };
        match self {
            Self::Reveal => style.opacity = Some(value),
            Self::Ink(end) => style.text.color = Some(from(style.text.color, end)),
            Self::Edge(end) => style.border_color = Some(from(style.border_color, end)),
            Self::Fill(end) => {
                let rest = style
                    .background
                    .as_ref()
                    .and_then(|fill| fill.color())
                    .and_then(|background| background.as_solid());
                style.background = Some(from(rest, end).into());
            }
        }
    }
}

/// An element that follows the hover of the group it sits in. Transparent to
/// layout: it is the element it wraps, restyled just before paint.
pub(crate) struct GroupFade<E> {
    element: E,
    group: SharedString,
    follow: Follow,
}

/// Have `element` follow `group`'s hover. See the module docs.
pub(crate) fn follow_group<E: Styled + InteractiveElement>(
    element: E,
    group: impl Into<SharedString>,
    follow: Follow,
) -> GroupFade<E> {
    let group = group.into();
    let element = match follow {
        Follow::Reveal => element.opacity(0.0),
        _ => element,
    };
    GroupFade {
        element: element.group_hover(group.clone(), move |mut style| {
            follow.at(&mut style, 1.0);
            style
        }),
        group,
        follow,
    }
}

impl<E: Styled> Styled for GroupFade<E> {
    fn style(&mut self) -> &mut StyleRefinement {
        self.element.style()
    }
}

impl<E: InteractiveElement> InteractiveElement for GroupFade<E> {
    fn interactivity(&mut self) -> &mut gpui::Interactivity {
        self.element.interactivity()
    }
}

impl<E: ParentElement> ParentElement for GroupFade<E> {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.element.extend(elements);
    }
}

impl<E: Element + Styled + InteractiveElement> Element for GroupFade<E> {
    type RequestLayoutState = E::RequestLayoutState;
    type PrepaintState = E::PrepaintState;

    fn id(&self) -> Option<ElementId> {
        Element::id(&self.element)
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        self.element.source_location()
    }

    fn request_layout(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        self.element.request_layout(id, inspector_id, window, cx)
    }

    fn prepaint(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        self.element
            .prepaint(id, inspector_id, bounds, request_layout, window, cx)
    }

    fn paint(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        request_layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        if let Some(value) = progress(&self.group) {
            self.follow.at(self.element.style(), value);
            // The instant style would otherwise win from the first frame.
            self.element.interactivity().group_hover_style = None;
        }
        self.element.paint(
            id,
            inspector_id,
            bounds,
            request_layout,
            prepaint,
            window,
            cx,
        );
    }

    fn a11y_role(&self) -> Option<gpui::accesskit::Role> {
        self.element.a11y_role()
    }

    fn a11y_role_is_implied(&self) -> bool {
        self.element.a11y_role_is_implied()
    }

    fn write_a11y_info(&self, node: &mut gpui::accesskit::Node) {
        self.element.write_a11y_info(node);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::IntoElement;

    #[test]
    fn a_child_follows_the_nearest_group_of_its_name() {
        let (row, button) = (SharedString::from("row"), SharedString::from("button"));
        assert_eq!(progress(&row), None, "nothing fades outside a control");
        publish(Some(row.clone()), 0.25, || {
            publish(Some(button.clone()), 1.0, || {
                publish(None, 0.9, || {
                    assert_eq!(progress(&row), Some(0.25));
                    assert_eq!(progress(&button), Some(1.0));
                });
                publish(Some(button.clone()), 0.5, || {
                    assert_eq!(progress(&button), Some(0.5));
                });
            });
            assert_eq!(progress(&button), None);
        });
        assert_eq!(progress(&row), None);
    }

    #[test]
    fn a_follower_runs_from_its_own_rest_to_its_end() {
        let (dark, light) = (gpui::hsla(0., 0., 0.2, 1.), gpui::hsla(0., 0., 0.8, 1.));
        let mut style = StyleRefinement::default().text_color(dark);
        Follow::Ink(light).at(&mut style, 0.5);
        assert!((style.text.color.unwrap().l - 0.5).abs() < 1e-5);
        let mut style = StyleRefinement::default();
        Follow::Reveal.at(&mut style, 0.4);
        assert_eq!(style.opacity, Some(0.4));
        Follow::Edge(light).at(&mut style, 0.5);
        assert_eq!(style.border_color, Some(light.opacity(0.5)));
    }

    /// What a button's icon reads while the button paints: the same number the
    /// button's own fill is drawn with, and nothing under Reduce Motion, where
    /// GPUI's one-frame style is the answer.
    #[gpui::test]
    fn a_lifted_control_hands_its_fade_to_its_children(cx: &mut gpui::TestAppContext) {
        use crate::motion::{Lift, LiftExt};
        use crate::theme::{MotionPreference, Theme};
        use gpui::{canvas, div, point, px, Context, Modifiers, Render};
        use std::{cell::Cell, rc::Rc, time::Duration};

        struct Button(Rc<Cell<Option<f32>>>, MotionPreference);
        impl Render for Button {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                let mut theme = Theme::dark();
                theme.ui.motion = self.1;
                let read = self.0.clone();
                div()
                    .id("button")
                    .group("g")
                    // Clear of the corner, where a test pointer starts.
                    .m(px(10.))
                    .size(px(40.))
                    .lift(&theme, Lift::state(&theme))
                    .child(canvas(
                        |_, _, _| (),
                        move |_, _, _, _| read.set(progress(&"g".into())),
                    ))
            }
        }

        let read = Rc::new(Cell::new(None));
        let (button, cx) = cx.add_window_view(|_, _| Button(read.clone(), MotionPreference::Full));
        let frame = |cx: &mut gpui::VisualTestContext| {
            cx.update(|window, cx| window.draw(cx).clear(cx));
        };
        frame(cx);
        assert_eq!(read.get(), Some(0.0));
        cx.simulate_mouse_move(point(px(30.), px(30.)), None, Modifiers::none());
        frame(cx);
        std::thread::sleep(Duration::from_millis(120));
        frame(cx);
        assert_eq!(read.get(), Some(1.0));

        button.update(cx, |button, cx| {
            button.1 = MotionPreference::Reduced;
            cx.notify();
        });
        frame(cx);
        assert_eq!(read.get(), None);
    }
}
