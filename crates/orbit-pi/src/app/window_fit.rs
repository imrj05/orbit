//! How the window gives way as it gets smaller: one pure rule, from the
//! window's size to what each zone does, so every caller agrees and the steps
//! can be tested without a window (`DESIGN.md` §Yield Order).
//!
//! Nothing here is ever saved. A step changes how a panel is shown, not whether
//! the reader has it open, so widening the window brings back exactly what they
//! had.

use gpui::{px, Pixels};

/// From this width the sidebar, the conversation and a right dock sit side by
/// side.
pub(super) const WIDE_W: f32 = 1280.;
/// From this width the sidebar still has a place of its own.
pub(super) const MEDIUM_W: f32 = 960.;
/// The narrowest and shortest the main window gets.
pub(crate) const MIN_W: f32 = 720.;
pub(crate) const MIN_H: f32 = 640.;

/// The narrowest a dock beside the conversation may leave it.
const CONVERSATION_FLOOR: f32 = 400.;
/// How much of the conversation stays in sight beside a floating dock.
const FLOAT_REVEAL: f32 = 40.;
/// The narrowest the composer gets when it moves clear of a floating dock.
const COMPOSER_CLEAR_MIN: f32 = 360.;

/// What the window's width allows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Step {
    /// Everything sits side by side.
    Wide,
    /// A right dock floats over the conversation.
    Medium,
    /// The sidebar hides too, and opens over the conversation.
    Compact,
}

impl Step {
    pub(super) fn of(window_width: Pixels) -> Self {
        match f32::from(window_width) {
            width if width >= WIDE_W => Self::Wide,
            width if width >= MEDIUM_W => Self::Medium,
            _ => Self::Compact,
        }
    }

    /// Whether a right dock lies over the conversation instead of beside it.
    pub(super) fn dock_floats(self) -> bool {
        self != Self::Wide
    }

    /// Whether the sidebar lies over the conversation instead of beside it.
    pub(super) fn sidebar_floats(self) -> bool {
        self == Self::Compact
    }

    /// The widest a right dock may be in a workspace card `card` wide.
    pub(super) fn dock_ceiling(self, card: Pixels) -> Pixels {
        let keep = if self.dock_floats() {
            FLOAT_REVEAL
        } else {
            CONVERSATION_FLOOR
        };
        (card - px(keep)).max(px(0.))
    }
}

/// The room the composer has in a `card` with `dock` floating over it: beside
/// the dock while that leaves it usable, else `None`, and the dock covers it.
pub(super) fn composer_beside_dock(card: Pixels, dock: Pixels) -> Option<Pixels> {
    let room = card - dock;
    (room >= px(COMPOSER_CLEAR_MIN)).then_some(room)
}

/// The docked terminal's height when `room` is what the window can give it: the
/// reader's own height, shortened to fit, or `None` once not even the shortest
/// strip does.
pub(super) fn terminal_height(wanted: Pixels, room: Pixels) -> Option<Pixels> {
    let shortest = px(crate::terminal::PANEL_MIN_H);
    (room >= shortest).then(|| wanted.min(room))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_steps_change_at_their_widths() {
        for (width, step) in [
            (719., Step::Compact),
            (720., Step::Compact),
            (959., Step::Compact),
            (960., Step::Medium),
            (1279., Step::Medium),
            (1280., Step::Wide),
            (2560., Step::Wide),
        ] {
            assert_eq!(Step::of(px(width)), step, "{width}");
        }
        assert!(!Step::Wide.dock_floats() && !Step::Wide.sidebar_floats());
        assert!(Step::Medium.dock_floats() && !Step::Medium.sidebar_floats());
        assert!(Step::Compact.dock_floats() && Step::Compact.sidebar_floats());
    }

    #[test]
    fn a_dock_never_takes_the_whole_card() {
        assert_eq!(Step::Wide.dock_ceiling(px(978.)), px(578.));
        assert_eq!(Step::Medium.dock_ceiling(px(700.)), px(660.));
        assert_eq!(Step::Compact.dock_ceiling(px(20.)), px(0.));
    }

    #[test]
    fn the_composer_moves_clear_while_there_is_room() {
        assert_eq!(composer_beside_dock(px(900.), px(460.)), Some(px(440.)));
        assert_eq!(composer_beside_dock(px(700.), px(460.)), None);
    }

    #[test]
    fn the_terminal_shortens_then_closes() {
        assert_eq!(terminal_height(px(300.), px(500.)), Some(px(300.)));
        assert_eq!(terminal_height(px(300.), px(180.)), Some(px(180.)));
        assert_eq!(terminal_height(px(300.), px(96.)), Some(px(96.)));
        assert_eq!(terminal_height(px(300.), px(95.)), None);
    }
}
