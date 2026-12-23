//! The interaction-state contract, applied to an element.
//!
//! Everything here is a **style trait**: a zero-cost extension over a plain
//! GPUI tree that inherits the state vocabulary from
//! [`crate::theme::tokens::InteractionState`]. A trait returns `Self`, so the
//! caller keeps chaining `.id(…)`, `.on_click(…)`, `.child(…)` — no wrapper
//! struct, no allocation.
//!
//! A component (see `ui/`) uses these; a component never names a state colour.

use crate::motion::Lift;
use crate::theme::tokens::InteractionState;
use crate::theme::Theme;
use crate::ui::a11y::split_chord;
use crate::ui::tooltip::Tooltip;
use gpui::{
    px, AppContext, Hsla, InteractiveElement, SharedString, StatefulInteractiveElement, Styled,
};

/// Opacity of an action button while the pointer is down.
///
/// GPUI has no element transform (`Transformation` is SVG-only), so the usual `scale(0.96)` press cannot be expressed
/// on a `div`. This dim is its tactile stand-in — one value keeps filled,
/// ghost, and danger buttons feeling identical under the finger.
pub(crate) const PRESS_DIM: f32 = 0.85;

/// Opacity of a control that cannot act. The control keeps its fill, edge and
/// ink, so its size and its meaning hold still while it is off.
pub(crate) const DISABLED_DIM: f32 = 0.64;

/// Attach Orbit's native tooltip to any interactive element.
///
/// The send / stop button set the register: a localized label, usually with the
/// keyboard shortcut appended (e.g. `Send (↵)`). This keeps every icon-only
/// button's hover affordance one line at the call site instead of repeating the
/// `Tooltip::new` closure.
///
/// It is also the control's accessible name, with a trailing chord reported as
/// its shortcut. A control that shows a label calls [`Self::labelled_tip`]
/// instead, so a screen reader says the label first.
pub(crate) trait TipExt: StatefulInteractiveElement + Sized {
    fn tip(self, label: impl Into<SharedString>) -> Self {
        let label = label.into();
        let (name, chord) = split_chord(&label);
        let el = self.aria_label(name.to_string());
        let el = match chord {
            Some(chord) => el.aria_keyshortcuts(chord.to_string()),
            None => el,
        };
        el.tooltip(move |_, cx| cx.new(|_| Tooltip::new(label.clone())).into())
    }

    /// A tooltip on a control named by its visible `label`: it is the
    /// description, unless it only says the label again.
    fn labelled_tip(self, label: impl Into<SharedString>, tip: impl Into<SharedString>) -> Self {
        let (label, tip) = (label.into(), tip.into());
        let (text, chord) = split_chord(&tip);
        let el = if text.to_lowercase() == label.to_lowercase() {
            self
        } else {
            self.aria_description(text.to_string())
        };
        let el = match chord {
            Some(chord) => el.aria_keyshortcuts(chord.to_string()),
            None => el,
        };
        el.aria_label(label)
            .tooltip(move |_, cx| cx.new(|_| Tooltip::new(tip.clone())).into())
    }
}

impl<T: StatefulInteractiveElement> TipExt for T {}

/// A tooltip on text that has no id, so no accessibility node of its own: the
/// whole of a truncated value, which a screen reader already gets in full.
pub(crate) trait TextTipExt: InteractiveElement {
    fn text_tip(mut self, text: impl Into<SharedString>) -> Self {
        let text = text.into();
        self.interactivity()
            .tooltip(move |_, cx| cx.new(|_| Tooltip::new(text.clone())).into());
        self
    }
}

impl<T: InteractiveElement> TextTipExt for T {}

/// The interaction-state contract, applied to an element.
///
/// Every interactive surface answers the same six states, and the colours come
/// from [`InteractionState`] rather than from the call site. Phase 2 of the
/// UI/UX Modernization epic routes existing call sites through this trait, so a
/// surface that wants a hover no longer names `surface_hover` itself.
///
/// Hover is a [`Lift`]: it fades, so it goes on with `.lift(…)` rather than as
/// a style that swaps on one frame.
///
/// ```ignore
/// button_frame(div().id("save"), &theme, ButtonSize::Default)
///     .lift(&theme, Lift::state(&theme))
///     .child(label)
/// ```
pub(crate) trait ControlExt: InteractiveElement + Styled + Sized {
    /// The focus indicator, painted on keyboard focus only.
    ///
    /// A control reserves a 1px edge at rest, so nothing moves when the ring
    /// appears, and paints it in `focus_ring` — near-white, 18:1 on the canvas
    /// — while the keyboard is the input device (GPUI's `focus_visible` is the
    /// `:focus-visible` rule). The ring is 2px, the area WCAG 2.4.11 asks for:
    /// the reserved edge plus a second pixel painted inside it as an inset
    /// shadow. A wider border would take that pixel out of the layout and push
    /// the contents. A pointer press never paints it.
    fn focus_ring_reserved(self, theme: &Theme) -> Self {
        let ring = theme.focus_ring;
        self.border_1()
            .border_color(gpui::transparent_black())
            .focus_visible(move |mut style| {
                style.border_color = Some(ring);
                style.shadow(vec![gpui::BoxShadow {
                    color: ring,
                    offset: gpui::point(px(0.), px(0.)),
                    blur_radius: px(0.),
                    spread_radius: px(2.),
                    inset: true,
                }])
            })
    }

    /// The same ring drawn outside the control: 2px in `focus_ring` past a 1px
    /// gap, so it reads on a filled button of any colour. Keyboard only, and
    /// painted as shadows, so nothing moves.
    ///
    /// A shadow is painted under the whole control, not only around it, so the
    /// gap repaints the ground before a translucent face goes on top. On glass
    /// there is no ground to repaint, and the ring stays inside.
    fn focus_ring_outside(self, theme: &Theme) -> Self {
        if theme.controls_on_glass() {
            return self.focus_ring_reserved(theme);
        }
        let ring = |color, spread| gpui::BoxShadow {
            color,
            offset: gpui::point(px(0.), px(0.)),
            blur_radius: px(0.),
            spread_radius: px(spread),
            inset: false,
        };
        let shadows = vec![ring(theme.focus_ring, 3.), ring(theme.surface, 1.)];
        self.border_1()
            .border_color(gpui::transparent_black())
            .focus_visible(move |style| style.shadow(shadows.clone()))
    }
}

impl<T: InteractiveElement + Styled> ControlExt for T {}

/// What each kind of control changes to under the pointer. The resting side is
/// the control's own, so a treatment names one end only.
impl Lift {
    /// The contract's hover: the shared wash under primary ink.
    pub(crate) fn state(theme: &Theme) -> Self {
        Self {
            ink: Some(InteractionState::Hover.control_ink(theme)),
            ..Self::wash(theme)
        }
    }

    /// The shared wash, the ink left alone: a row whose label must not brighten
    /// just because the pointer crossed it, and a menu row whose highlight
    /// follows the pointer.
    pub(crate) fn wash(theme: &Theme) -> Self {
        Self::filled(InteractionState::Hover.fill(theme).expect("Hover fills"))
    }

    /// A control that floats over a translucent surface or the wallpaper: ink
    /// at low alpha, so what is behind the control stays visible.
    pub(crate) fn glass(theme: &Theme) -> Self {
        Self::filled(InteractionState::Glass.glass_fill(theme))
    }

    /// The fainter ink wash for a surface that is itself translucent.
    pub(crate) fn overlay(theme: &Theme) -> Self {
        Self::filled(theme.overlay)
    }

    /// A primary action: the step the `action` role exists for.
    pub(crate) fn action(theme: &Theme) -> Self {
        Self::filled(theme.action_hover)
    }

    /// A destructive control.
    pub(crate) fn danger(theme: &Theme) -> Self {
        Self::filled(theme.error_hover)
    }

    /// An accent-tinted wash: a drag handle under the pointer.
    pub(crate) fn accent(theme: &Theme) -> Self {
        Self::filled(theme.accent.opacity(0.40))
    }

    /// A field, tile or card defined by its outline: the edge strengthens.
    pub(crate) fn edge(theme: &Theme) -> Self {
        Self {
            edge: Some(theme.border_strong),
            ..Self::default()
        }
    }

    /// A hairline drawn as a fill (a divider, a splitter) that strengthens.
    pub(crate) fn divider(theme: &Theme) -> Self {
        Self::filled(theme.border_strong)
    }

    /// Ink only: a control with no fill of its own brightens to primary.
    pub(crate) fn ink(theme: &Theme) -> Self {
        Self {
            ink: Some(theme.text_primary),
            ..Self::default()
        }
    }

    /// Ink only, to the accent's readable role (a link brightening).
    pub(crate) fn ink_accent(theme: &Theme) -> Self {
        Self {
            ink: Some(theme.accent_text),
            ..Self::default()
        }
    }

    /// An inverse fill: the ink colour as a background, for a small mark.
    pub(crate) fn inverse(theme: &Theme) -> Self {
        Self::filled(theme.text_primary)
    }

    /// A dim rather than a colour change.
    pub(crate) fn dimmed() -> Self {
        Self {
            dim: Some(0.9),
            ..Self::default()
        }
    }

    /// The fill the caller names, for a control with a face of its own.
    pub(crate) fn filled(fill: Hsla) -> Self {
        Self {
            fill: Some(fill),
            ..Self::default()
        }
    }
}

/// The fill a control takes while the pointer is down.
///
/// A ghost or neutral control deepens its wash ([`PressedRamp::Wash`]).
/// A filled control steps its own role instead: `surface_active` would paint a
/// grey wash over a primary, accent or danger fill and change what the button
/// means while it is being clicked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PressedRamp {
    /// `surface_active` — the contract's pressed fill.
    Wash,
    /// `surface_hover` — for a control that is already sitting on
    /// `surface_active` because it is selected or its surface is open. The
    /// ramp has no deeper step, so the press steps back to the hover wash:
    /// the movement is the feedback, and the control still reads as held.
    Selected,
    /// `action_pressed` — a primary button.
    Action,
    /// `error_hover` — a destructive control.
    Danger,
}

impl PressedRamp {
    pub(crate) fn fill(self, theme: &Theme) -> Hsla {
        match self {
            Self::Wash => InteractionState::Pressed
                .fill(theme)
                .expect("Pressed fills"),
            Self::Selected => InteractionState::Hover.fill(theme).expect("Hover fills"),
            Self::Action => theme.action_pressed,
            Self::Danger => theme.error_hover,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{div, size, FocusHandle, ParentElement, Render, Window};

    struct Ring(FocusHandle);

    impl Render for Ring {
        fn render(
            &mut self,
            _: &mut Window,
            _: &mut gpui::Context<Self>,
        ) -> impl gpui::IntoElement {
            div().flex().items_start().child(
                div()
                    .id("ring")
                    .debug_selector(|| "ring".into())
                    .track_focus(&self.0)
                    .focus_ring_reserved(&Theme::dark())
                    .child(
                        div()
                            .debug_selector(|| "content".into())
                            .size(px(20.)),
                    ),
            )
        }
    }

    /// The ring is paint alone: neither the control nor what it holds moves
    /// when keyboard focus arrives.
    #[gpui::test]
    fn the_focus_ring_moves_nothing(cx: &mut gpui::TestAppContext) {
        let (view, cx) = cx.add_window_view(|_, cx| Ring(cx.focus_handle()));
        cx.simulate_resize(size(px(200.), px(100.)));
        cx.run_until_parked();
        let bounds = |cx: &mut gpui::VisualTestContext| {
            (
                cx.debug_bounds("ring").unwrap(),
                cx.debug_bounds("content").unwrap(),
            )
        };
        let before = bounds(cx);
        cx.update(|window, cx| view.read(cx).0.clone().focus(window, cx));
        cx.simulate_keystrokes("a");
        cx.run_until_parked();
        let keyboard = cx.update(|window, cx| {
            window.last_input_was_keyboard() && view.read(cx).0.is_focused(window)
        });
        assert!(keyboard, "the ring is showing");
        assert_eq!(bounds(cx), before);
    }
}
