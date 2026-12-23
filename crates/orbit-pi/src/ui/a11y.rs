//! What a control tells a screen reader beyond the text it shows.
//!
//! GPUI builds an accessibility tree while a screen reader is connected: text
//! reports itself, and so does anything clickable (`vendor/gpui/README.orbit.md`,
//! *Accessibility*). Shared components add the rest — a role, a state, and a
//! name where no text is shown. `scripts/check_a11y.py` keeps icon-only
//! controls named.

use gpui::{
    accesskit::Live, div, InteractiveElement, IntoElement, ParentElement, Role, SharedString,
    StatefulInteractiveElement, Styled, Toggled,
};

/// Split `Send (↵)` into the name and the chord a screen reader announces
/// separately. Only a chord is taken off: `Copy (3 files)` stays whole.
pub(crate) fn split_chord(tip: &str) -> (&str, Option<&str>) {
    let split = tip
        .strip_suffix(')')
        .and_then(|rest| rest.rsplit_once(" ("))
        .filter(|(name, chord)| !name.is_empty() && is_chord(chord));
    match split {
        Some((name, chord)) => (name, Some(chord)),
        None => (tip, None),
    }
}

fn is_chord(text: &str) -> bool {
    text.contains(['⌘', '⇧', '⌥', '⌃', '↵', '⏎', '⎋', '⇥'])
        || ["Ctrl+", "Alt+", "Shift+", "Super+", "Win+"]
            .iter()
            .any(|modifier| text.starts_with(modifier))
        || matches!(text, "Esc" | "Enter" | "Tab" | "Space")
}

pub(crate) fn toggled(on: bool) -> Toggled {
    if on {
        Toggled::True
    } else {
        Toggled::False
    }
}

pub(crate) trait A11yExt: StatefulInteractiveElement + Sized {
    /// The control is here but cannot act. GPUI has no setter for this, so it
    /// is written on the finished node.
    fn a11y_disabled(self, disabled: bool) -> Self {
        if disabled {
            self.a11y_synthetic_children(|builder| builder.parent_node().set_disabled())
        } else {
            self
        }
    }
}

impl<T: StatefulInteractiveElement> A11yExt for T {}

/// A line that is spoken when it changes and never drawn: a turn settling, the
/// row a filtered list has highlighted while focus stays in its search field.
/// Keep it mounted with an empty `text` while there is nothing to say —
/// assistive technology announces a change to a region it already knows.
pub(crate) fn announcer(id: &'static str, text: impl Into<SharedString>) -> impl IntoElement {
    let text: SharedString = text.into();
    div()
        .id(id)
        .absolute()
        .size_0()
        .role(Role::Status)
        .aria_value(text)
        .a11y_synthetic_children(|builder| builder.parent_node().set_live(Live::Polite))
        // A zero-size child keeps the element from collapsing out of layout.
        .child(div().size_0())
}

#[cfg(test)]
mod tests {
    use super::split_chord;

    #[test]
    fn a_tooltip_splits_into_a_name_and_its_chord() {
        assert_eq!(split_chord("Send (↵)"), ("Send", Some("↵")));
        assert_eq!(
            split_chord("Show sidebar (Ctrl+B)"),
            ("Show sidebar", Some("Ctrl+B"))
        );
        assert_eq!(split_chord("Copy (3 files)"), ("Copy (3 files)", None));
        assert_eq!(split_chord("main (default)"), ("main (default)", None));
        assert_eq!(split_chord("Back"), ("Back", None));
        assert_eq!(split_chord("(⌘B)"), ("(⌘B)", None));
    }
}
