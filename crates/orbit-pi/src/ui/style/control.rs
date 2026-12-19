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
use crate::ui::tooltip::Tooltip;
use gpui::{AppContext, Hsla, InteractiveElement, SharedString, Styled, px};

/// Opacity of an action button while the pointer is down.
///
/// GPUI has no element transform (`Transformation` is SVG-only), so the usual `scale(0.96)` press cannot be expressed
/// on a `div`. This dim is its tactile stand-in — one value keeps filled,
/// ghost, and danger buttons feeling identical under the finger.
pub(crate) const PRESS_DIM: f32 = 0.85;

/// Attach Orbit's native tooltip to any interactive element.
///
/// The send / stop button set the register: a localized label, usually with the
/// keyboard shortcut appended (e.g. `Send (↵)`). This keeps every icon-only
/// button's hover affordance one line at the call site instead of repeating the
/// `Tooltip::new` closure.
pub(crate) trait TipExt: InteractiveElement {
    fn tip(mut self, label: impl Into<SharedString>) -> Self {
        let label = label.into();
        self.interactivity()
            .tooltip(move |_, cx| cx.new(|_| Tooltip::new(label.clone())).into());
        self
    }
}

impl<T: InteractiveElement> TipExt for T {}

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
    /// `:focus-visible` rule). The ring steps the edge to 2px, which is the
    /// area WCAG 2.4.11 asks for; a centred label does not move because the
    /// border is symmetric. A pointer press never paints it.
    fn focus_ring_reserved(self, theme: &Theme) -> Self {
        let ring = theme.focus_ring;
        self.border_1()
            .border_color(gpui::transparent_black())
            .focus_visible(move |mut style| {
                style.border_color = Some(ring);
                style.border_widths = gpui::EdgesRefinement {
                    top: Some(px(2.).into()),
                    right: Some(px(2.).into()),
                    bottom: Some(px(2.).into()),
                    left: Some(px(2.).into()),
                };
                style
            })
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

    /// The stronger ink wash, with primary ink.
    pub(crate) fn overlay_strong(theme: &Theme) -> Self {
        Self {
            ink: Some(theme.text_primary),
            ..Self::filled(theme.overlay_strong)
        }
    }

    /// A primary action: the step the `action` role exists for.
    pub(crate) fn action(theme: &Theme) -> Self {
        Self::filled(theme.action_hover)
    }

    /// A destructive control.
    pub(crate) fn danger(theme: &Theme) -> Self {
        Self::filled(theme.error_hover)
    }

    /// A destructive control that is quiet at rest: the error edge, wash and
    /// ink appear only under the pointer.
    pub(crate) fn danger_soft(theme: &Theme) -> Self {
        Self {
            fill: Some(theme.error.opacity(0.08)),
            ink: Some(theme.error),
            edge: Some(theme.error.opacity(0.6)),
            ..Self::default()
        }
    }

    /// An accent-tinted wash. The call site names how strong, never which hue.
    pub(crate) fn accent(theme: &Theme, wash: AccentWash) -> Self {
        Self::filled(theme.accent.opacity(wash.alpha()))
    }

    /// A field, tile or card defined by its outline: the edge strengthens.
    pub(crate) fn edge(theme: &Theme) -> Self {
        Self {
            edge: Some(theme.border_strong),
            ..Self::default()
        }
    }

    /// A top-bar chip: ghost at rest, rising onto its own glass.
    pub(crate) fn chip() -> Self {
        Self {
            chip: true,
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

/// The three strengths an accent-tinted hover may use. Named so a call site
/// says how strong, not which colour.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AccentWash {
    /// A quiet tint over a large surface.
    Faint,
    /// The default: ask/approve actions.
    Soft,
    /// A deliberate highlight, e.g. a drag handle under the pointer.
    Strong,
}

impl AccentWash {
    pub(crate) fn alpha(self) -> f32 {
        match self {
            Self::Faint => 0.20,
            Self::Soft => 0.26,
            Self::Strong => 0.40,
        }
    }
}

/// The states GPUI only tracks on a keyed element.
///
/// Press and pointer affordances live on `StatefulInteractiveElement`, so this
/// half of the contract is a separate trait; a plain `div()` gets the hover and
/// focus halves, a `div().id(…)` gets all four.
pub(crate) trait StatefulControlExt:
    gpui::StatefulInteractiveElement + Styled + Sized
{
    /// Disabled: a state, not an opacity. The disabled fill, ink and quiet
    /// frame, plus a non-interactive pointer. Callers drop their handlers — a
    /// control that looks disabled must not still activate.
    fn disabled_state(self, theme: &Theme) -> Self {
        let fill = InteractionState::Disabled
            .fill(theme)
            .expect("Disabled fills");
        let border = InteractionState::Disabled
            .border(theme)
            .expect("Disabled keeps its frame");
        let ink = InteractionState::Disabled.control_ink(theme);
        self.cursor_not_allowed()
            .bg(fill)
            .text_color(ink)
            .border_1()
            .border_color(border)
    }
}

impl<T: gpui::StatefulInteractiveElement + Styled> StatefulControlExt for T {}
