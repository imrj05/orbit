//! The micro-interaction layer's primitives.
//!
//! `DESIGN.md` §Motion System says what a surface may do; this module is how it
//! does it. Each primitive exposes its curve as a pure function so the shape
//! is asserted without a window:
//!
//! * [`ease`] — the curves. `Motion::easing` and `chart::ease` resolve through
//!   it, so a transition and a chart cannot drift apart.
//! * [`Transition`] — a one-shot value change that can be interrupted: a
//!   reversal resumes from the value on screen, not from `from`.
//! * [`Travel`] — the offset a card entering from its anchor starts at, and
//!   [`arrive`] for a surface that has no anchor to come from.
//! * [`lift`] — the hover and press fade for a control that already carries its
//!   resting look; the treatments are named in `ui/style/control.rs`.
//! * [`group`] — icons and hidden actions that follow the hover of the control
//!   they sit in.
//! * [`panel::slide`] — a panel's open and close, as the extent (width or
//!   height) it takes from its neighbour.
//!
//! [`registry`] keeps a [`Transition`] alive across frames, keyed by element.
//!
//! Only primitives a surface calls live here; the adoption order and the
//! call-site contract are in `docs/plans/micro-interactions.md`.

pub(crate) mod ease;
pub(crate) mod group;
pub(crate) mod interactive;
pub(crate) mod lift;
pub(crate) mod number;
pub(crate) mod panel;
pub(crate) mod registry;
pub(crate) mod reveal;
pub(crate) mod transition;

// The front door.
pub(crate) use interactive::{
    blend, control, fade, follow, hover, state, state_value, Hover, Hovered,
};
pub(crate) use group::{follow_group, Follow, GroupFade};
pub(crate) use lift::{Lift, LiftExt, Lifted};
pub(crate) use panel::{slide, Anchor, Mount, Slide};
pub(crate) use reveal::{arrive, enter};
