//! The one-line fade for a control that already knows how it looks at rest.
//!
//! [`super::hover`] is told both ends of a fade and keys its clock by name. Most
//! controls have neither to hand: their resting fill, ink and edge come from a
//! frame helper further up the chain, and their name may be on screen twice (one
//! activity row in the transcript and again in a dock tab). [`Lift`] names only
//! what the pointer *changes*, the resting side is read off the control itself,
//! and the clock lives in the element's own state, so two controls that share an
//! id never share a fade.
//!
//! ```ignore
//! picker_entry(div().id("row"), &theme)
//!     .lift(&theme, Lift::state(&theme))
//!     .pressed_state(&theme, PressedRamp::Wash)
//!     .child(label)
//! ```
//!
//! At rest nothing is painted over the control: a lift that has not started, or
//! has finished leaving, is the control exactly as its caller built it.

use std::time::Instant;

use gpui::{
    prelude::*, AnyElement, App, Bounds, DispatchPhase, Div, Element, ElementId, GlobalElementId,
    Hitbox, HitboxBehavior, Hsla, InspectorElementId, Interactivity, LayoutId, MouseExitEvent,
    MouseMoveEvent, Pixels, Stateful, StyleRefinement, Window,
};

use super::group::publish;
use super::interactive::{blend, press_progress, repaint_needed, Press};
use super::transition::Transition;
use crate::theme::tokens::Motion;
use crate::theme::Theme;
use crate::ui::chrome::header_lifted;
use crate::ui::style::control::{PressedRamp, PRESS_DIM};

/// What a control changes to under the pointer. `None` leaves that part alone.
/// The named treatments live with the rest of the state contract, in
/// `ui/style/control.rs`.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(crate) struct Lift {
    pub(crate) fill: Option<Hsla>,
    pub(crate) ink: Option<Hsla>,
    pub(crate) edge: Option<Hsla>,
    pub(crate) dim: Option<f32>,
    /// The header chip's glass, edge and shadow, which rise as one piece.
    pub(crate) chip: bool,
}

impl Lift {
    /// The treatment while `on`, and none at all otherwise: a selected row, an
    /// open trigger or an inert control keeps its resting look.
    pub(crate) fn only_if(self, on: bool) -> Self {
        if on {
            self
        } else {
            Self::default()
        }
    }
}

/// The resting side of a fade, read off the control. A control with no colour
/// of its own fades in from nothing.
fn from_rest(rest: Option<Hsla>, end: Hsla, value: f32) -> Hsla {
    match rest {
        Some(rest) if rest.a > 0.0 => blend(rest, end, value),
        _ => end.opacity(value),
    }
}

/// The highlight a menu moves with the arrow keys and the pointer alike.
#[derive(Debug, Clone, Copy)]
struct Cursor {
    held: bool,
    fill: Hsla,
    edge: Option<Hsla>,
}

/// A menu-highlight colour (its fill or its edge) for this frame, or `None` to
/// leave the control's own. `cursor` is whether the row is highlighted and the
/// colour it then takes.
///
/// A menu's highlight follows the pointer, so under the pointer it fades like
/// any hover. Moved by a key it lands at once: a highlight that trails the key
/// press reads as lag. `pointed` says the highlight arrived with the pointer,
/// so it also leaves as a fade, from the colour it had.
fn highlight_at(
    rest: Option<Hsla>,
    lift: Option<Hsla>,
    cursor: Option<(bool, Hsla)>,
    hovered: bool,
    pointed: bool,
    value: f32,
) -> Option<Hsla> {
    let end = match cursor {
        Some((true, color)) if !hovered => return Some(color),
        Some((held, color)) if held || (pointed && !hovered) => Some(color),
        _ => lift,
    }?;
    (value > 0.0).then(|| from_rest(rest, end, value))
}

pub(crate) trait LiftExt {
    /// Fade `lift` in under the pointer and out again behind it. The control's
    /// own colours may still be set after this call; they are read as it paints.
    fn lift(self, theme: &Theme, lift: Lift) -> Lifted;
}

impl LiftExt for Stateful<Div> {
    fn lift(self, theme: &Theme, lift: Lift) -> Lifted {
        Lifted {
            element: self,
            // `Theme` is `Copy`; the watch outlives this call.
            theme: *theme,
            lift,
            cursor: None,
            press: None,
        }
    }
}

/// A control with a [`Lift`], still open to styles, handlers and children.
pub(crate) struct Lifted {
    element: Stateful<Div>,
    theme: Theme,
    lift: Lift,
    cursor: Option<Cursor>,
    press: Option<Press>,
}

impl Lifted {
    /// A menu row's highlight: `fill` while `held`. See [`highlight_at`].
    pub(crate) fn cursor(mut self, held: bool, fill: Hsla) -> Self {
        self.cursor = Some(Cursor {
            held,
            fill,
            edge: None,
        });
        self
    }

    /// A hairline the highlight takes along with its fill.
    pub(crate) fn cursor_edge(mut self, edge: Hsla) -> Self {
        if let Some(cursor) = &mut self.cursor {
            cursor.edge = Some(edge);
        }
        self
    }

    /// Drop the hover: the control is held in its lifted look already.
    pub(crate) fn still(mut self) -> Self {
        self.lift = Lift::default();
        self
    }

    /// The press ramp, faded on [`Motion::Instant`] over the live hover.
    pub(crate) fn pressed_state(self, theme: &Theme, ramp: PressedRamp) -> Self {
        let fill = ramp.fill(theme);
        self.with_press(Press::Fill(fill))
    }

    /// The shared press dim, faded the same way.
    pub(crate) fn pressed(self) -> Self {
        self.with_press(Press::Dim(PRESS_DIM))
    }

    fn with_press(mut self, press: Press) -> Self {
        self.press = Some(press);
        self
    }
}

// One required hook each; every other method of these traits forwards to it.
impl InteractiveElement for Lifted {
    fn interactivity(&mut self) -> &mut Interactivity {
        self.element.interactivity()
    }
}

impl StatefulInteractiveElement for Lifted {}

impl Styled for Lifted {
    fn style(&mut self) -> &mut StyleRefinement {
        self.element.style()
    }
}

impl ParentElement for Lifted {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.element.extend(elements);
    }
}

impl IntoElement for Lifted {
    type Element = LiftWatch;

    fn into_element(self) -> LiftWatch {
        let Self {
            mut element,
            theme,
            lift,
            cursor,
            press,
        } = self;
        let id = element
            .interactivity()
            .element_id
            .clone()
            .map(|id| ElementId::from((id, "lift")));
        let moves = !Motion::HoverIn.duration(&theme).is_zero();
        if !moves {
            // Reduce Motion: the same end states, swapped by GPUI itself.
            if let Some(cursor) = cursor.filter(|cursor| cursor.held) {
                element = element.bg(cursor.fill);
                if let Some(edge) = cursor.edge {
                    element = element.border_color(edge);
                }
            } else if lift != Lift::default() {
                element = element.hover(move |mut style| {
                    if lift.chip {
                        style = header_lifted(&theme, 1.0);
                    }
                    if let Some(fill) = lift.fill {
                        style = style.bg(fill);
                    }
                    if let Some(ink) = lift.ink {
                        style = style.text_color(ink);
                    }
                    if let Some(edge) = lift.edge {
                        style = style.border_color(edge);
                    }
                    if let Some(dim) = lift.dim {
                        style = style.opacity(dim);
                    }
                    style
                });
            }
        }
        if let Some(press) = press {
            element = element.active(move |style| match press {
                // An empty style still has GPUI track the press, which is what
                // the fade follows.
                _ if moves => style,
                Press::Fill(fill) => style.bg(fill),
                Press::Dim(opacity) => style.opacity(opacity),
            });
        }
        LiftWatch {
            id: id.filter(|_| moves),
            theme,
            lift,
            cursor,
            press,
            painted: 0.0,
            child: element.into_any_element(),
        }
    }
}

#[cfg(test)]
thread_local! {
    /// The hover target each control painted, in paint order.
    static SEEN: std::cell::RefCell<Vec<f32>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// What a lifted control remembers between frames.
#[derive(Debug, Clone, Copy, Default)]
struct LiftState {
    /// `None` until the control has been on screen once: it mounts at the
    /// pointer's state instead of replaying a fade.
    hover: Option<Transition>,
    press: Option<Transition>,
    /// The menu highlight was here because the pointer was.
    pointed: bool,
}

/// Paints a [`Lifted`] control at its point on the fade. Layout-transparent: it
/// hands on the child's own layout id. Without an id (Reduce Motion) it only
/// delegates.
pub(crate) struct LiftWatch {
    id: Option<ElementId>,
    theme: Theme,
    lift: Lift,
    cursor: Option<Cursor>,
    press: Option<Press>,
    /// The value the ink was shaped with, before this frame's hit test.
    painted: f32,
    child: AnyElement,
}

impl LiftWatch {
    fn control(&mut self) -> &mut Stateful<Div> {
        self.child
            .downcast_mut::<Stateful<Div>>()
            .expect("a lift wraps a stateful div")
    }
}

impl Element for LiftWatch {
    type RequestLayoutState = ();
    type PrepaintState = Option<Hitbox>;

    fn id(&self) -> Option<ElementId> {
        self.id.clone()
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        if let Some(id) = id {
            let now = Instant::now();
            self.painted = window.with_element_state::<LiftState, _>(id, |state, _| {
                let state = state.unwrap_or_default();
                (state.hover.map_or(0.0, |hover| hover.value_at(now)), state)
            });
            // Ink is shaped into the text with the layout, so it is the one
            // part that cannot wait for paint.
            if let Some(ink) = self.lift.ink.filter(|_| self.painted > 0.0) {
                let (value, inherited) = (self.painted, window.text_style().color);
                let style = self.control().style();
                let rest = style.text.color.unwrap_or(inherited);
                style.text.color = Some(blend(rest, ink, value));
            }
        }
        (self.child.request_layout(window, cx), ())
    }

    fn prepaint(
        &mut self,
        id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Option<Hitbox> {
        // Under the child's own, as for `PointerWatch`: a menu over the control,
        // or a nested control that blocks the pointer, takes the lift off it.
        let hitbox = id.map(|_| window.insert_hitbox(bounds, HitboxBehavior::Normal));
        self.child.prepaint(window, cx);
        hitbox
    }

    fn paint(
        &mut self,
        id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _request_layout: &mut (),
        hitbox: &mut Option<Hitbox>,
        window: &mut Window,
        cx: &mut App,
    ) {
        let (Some(id), Some(hitbox)) = (id, hitbox.take()) else {
            self.child.paint(window, cx);
            return;
        };
        let now = Instant::now();
        let under_pointer = hitbox.is_hovered(window);
        // A drag suppresses hover, as GPUI's own hover styles do.
        let hovered = under_pointer && !cx.has_active_drag();
        let target = if hovered { 1.0 } else { 0.0 };
        let active = self.press.is_some() && self.control().interactivity().active.unwrap_or(false);
        let held = self.cursor.is_some_and(|cursor| cursor.held);
        #[cfg(test)]
        SEEN.with(|seen| seen.borrow_mut().push(target));
        let theme = self.theme;
        // An arrow key moves a menu's highlight off this row: it goes at once.
        let stepped = self.cursor.is_some() && !hovered && window.last_input_was_keyboard();

        let (state, value) = window.with_element_state::<LiftState, _>(id, |state, _| {
            let mut state = state.unwrap_or_default();
            let mut hover = state
                .hover
                .unwrap_or_else(|| Transition::settled(target, now));
            if stepped {
                hover = Transition::settled(target, now);
            } else if hover.to() != target {
                let role = Motion::hover(hovered);
                hover.retarget(target, role.duration(&theme), now);
                hover = hover.easing(role.easing());
            }
            let value = hover.value_at(now);
            state.hover = Some(hover);
            state.press = press_progress(state.press, active, &theme, now);
            state.pointed = if hovered {
                held
            } else {
                state.pointed && value > 0.0
            };
            ((state, value), state)
        });

        let (lift, cursor, press) = (self.lift, self.cursor, self.press);
        let style = self.control().style();
        let rest = style
            .background
            .as_ref()
            .and_then(|fill| fill.color())
            .and_then(|background| background.as_solid());
        let pointed = state.pointed;
        let mut fill = highlight_at(
            rest,
            lift.fill,
            cursor.map(|cursor| (cursor.held, cursor.fill)),
            hovered,
            pointed,
            value,
        );
        if let Some((held, edge)) = cursor.and_then(|cursor| Some((cursor.held, cursor.edge?))) {
            let rest = style.border_color;
            if let Some(edge) =
                highlight_at(rest, None, Some((held, edge)), hovered, pointed, value)
            {
                style.border_color = Some(edge);
            }
        }
        if value > 0.0 {
            if lift.chip {
                style.refine(&header_lifted(&theme, value));
            }
            if let Some(edge) = lift.edge {
                style.border_color = Some(from_rest(style.border_color, edge, value));
            }
            if let Some(dim) = lift.dim {
                let rest = style.opacity.unwrap_or(1.0);
                style.opacity = Some(rest + (dim - rest) * value);
            }
        }
        if let (Some(press), Some(progress)) = (press, state.press) {
            let amount = progress.value_at(now);
            match press {
                Press::Fill(end) => fill = Some(from_rest(fill.or(rest), end, amount)),
                Press::Dim(end) => {
                    let rest = style.opacity.unwrap_or(1.0);
                    style.opacity = Some(rest + (end - rest) * amount);
                }
            }
        }
        if let Some(fill) = fill {
            style.background = Some(fill.into());
        }

        let moving = state.hover.is_some_and(|hover| !hover.is_done(now))
            || state.press.is_some_and(|press| !press.is_done(now));
        if repaint_needed(moving, false, self.painted, target) {
            window.request_animation_frame();
        }

        // Only a repaint hint: the next frame reads the pointer for itself.
        let view = window.current_view();
        window.on_mouse_event(move |_: &MouseMoveEvent, phase, window, cx| {
            if phase == DispatchPhase::Capture && hitbox.is_hovered(window) != under_pointer {
                cx.notify(view);
            }
        });
        if under_pointer {
            // The pointer can leave the window without a last move.
            window.on_mouse_event(move |_: &MouseExitEvent, phase, _, cx| {
                if phase == DispatchPhase::Capture {
                    cx.notify(view);
                }
            });
        }

        let group = self.control().interactivity().group.clone();
        publish(group, value, || self.child.paint(window, cx));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{div, point, px, Context, Modifiers, MouseButton, Render};
    use std::{cell::Cell, rc::Rc};

    fn ink(lightness: f32) -> Hsla {
        gpui::hsla(0., 0., lightness, 1.)
    }

    #[test]
    fn a_control_at_rest_is_left_alone() {
        let rest = Some(ink(0.2));
        assert_eq!(
            highlight_at(rest, Some(ink(0.8)), None, false, false, 0.0),
            None
        );
        let half = highlight_at(rest, Some(ink(0.8)), None, true, false, 0.5).unwrap();
        assert!(
            (half.l - 0.5).abs() < 1e-5,
            "from its own fill, not from nothing"
        );
        let bare = highlight_at(None, Some(ink(0.8)), None, true, false, 0.5).unwrap();
        assert_eq!((bare.l, bare.a), (0.8, 0.5), "a bare control fades in");
    }

    /// The pointer's highlight fades; the arrow keys' is there at once.
    #[test]
    fn a_menu_highlight_fades_for_the_pointer_and_lands_for_a_key() {
        let held = Some((true, ink(0.8)));
        let passed = Some((false, ink(0.8)));
        assert_eq!(
            highlight_at(None, None, held, false, false, 0.0),
            Some(ink(0.8))
        );
        assert_eq!(
            highlight_at(None, None, held, true, true, 0.25).unwrap().a,
            0.25
        );
        assert_eq!(
            highlight_at(None, Some(ink(0.1)), passed, false, true, 0.75),
            Some(ink(0.8).opacity(0.75)),
            "it leaves in the colour it had"
        );
        assert_eq!(highlight_at(None, None, passed, false, false, 0.0), None);
    }

    /// Two controls may share an id under different parents. Only the one under
    /// the pointer lifts, and its click still lands.
    #[gpui::test]
    fn controls_that_share_an_id_keep_their_own_fade(cx: &mut gpui::TestAppContext) {
        struct Probe(Rc<Cell<usize>>);
        impl Render for Probe {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                let theme = Theme::dark();
                div().children(["a", "b"].map(|parent| {
                    let clicks = self.0.clone();
                    div().id(parent).child(
                        div()
                            .id("twin")
                            .w(px(120.))
                            .h(px(28.))
                            .lift(&theme, Lift::state(&theme))
                            .pressed_state(&theme, PressedRamp::Wash)
                            .on_click(move |_, _, _| clicks.set(clicks.get() + 1)),
                    )
                }))
            }
        }

        let clicks = Rc::new(Cell::new(0));
        let (_probe, cx) = cx.add_window_view(|_, _| Probe(clicks.clone()));
        let frame = |cx: &mut gpui::VisualTestContext| {
            cx.update(|window, cx| window.draw(cx).clear(cx));
        };
        let targets = || SEEN.with(|seen| std::mem::take(&mut *seen.borrow_mut()));
        frame(cx);
        targets();
        let first = point(px(60.), px(14.));
        cx.simulate_mouse_move(first, None, Modifiers::none());
        targets();
        frame(cx);
        assert_eq!(targets(), [1.0, 0.0]);
        cx.simulate_mouse_move(point(px(60.), px(42.)), None, Modifiers::none());
        targets();
        frame(cx);
        assert_eq!(targets(), [0.0, 1.0]);

        cx.simulate_mouse_move(first, None, Modifiers::none());
        cx.simulate_mouse_down(first, MouseButton::Left, Modifiers::none());
        frame(cx);
        cx.simulate_mouse_up(first, MouseButton::Left, Modifiers::none());
        assert_eq!(clicks.get(), 1);
    }

    #[test]
    fn reduced_motion_keeps_the_states_and_drops_the_watch() {
        let mut theme = Theme::dark();
        theme.ui.motion = crate::theme::MotionPreference::Reduced;
        let mut control = div()
            .id("row")
            .lift(&theme, Lift::state(&theme))
            .cursor(true, theme.selected_wash())
            .pressed()
            .into_element();
        assert!(control.id.is_none());
        let fill = control.control().style().background.clone();
        assert_eq!(fill, Some(theme.selected_wash().into()));
    }
}
