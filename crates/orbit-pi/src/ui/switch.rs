//! The shared switch control.
//!
//! From Uiverse.io by RaspberryBee - https://uiverse.io/RaspberryBee/calm-deer-81
//! MIT License, Copyright (c) RaspberryBee
//!
//! Its geometry and colours have since been replaced by Orbit's own.

use gpui::{
    div, px, AccessibleAction, AnyElement, App, InteractiveElement, IntoElement, MouseButton,
    ParentElement, Pixels, RenderOnce, Role, SharedString, StatefulInteractiveElement, Styled,
    Window,
};

use crate::theme::{
    tokens::{ButtonSize, Motion},
    Theme,
};
use crate::ui::a11y::toggled;
use crate::ui::style::control::ControlExt;

/// The app's one switch: a 30 × 18 pill and a round knob that slides on
/// [`Motion::Travel`] while the track cross-fades from the control edge (off)
/// to the accent (on). On is not green: a switch states a preference, not that
/// something succeeded.
///
/// The settings switches (Reduce Motion, automatic updates, a skill's or a
/// subagent's enablement) all render through this, so a switch cannot drift in
/// shape, motion or behavior. `id` must be unique per switch — it keys the
/// transition, the element and the switch's focus.
///
/// It is a keyboard control as well: Tab reaches it, it draws the focus ring
/// while focused, and Space or Enter flips it (`SwitchToggle` in the `Switch`
/// context) through the same `on_toggle` a click runs. `name` is what a screen
/// reader calls it: the title of the row it sits in.
pub(crate) fn switch(
    id: impl Into<SharedString>,
    name: impl Into<SharedString>,
    on: bool,
    theme: &Theme,
    on_toggle: impl Fn(&mut Window, &mut App) + 'static,
) -> AnyElement {
    Switch {
        id: id.into(),
        name: name.into(),
        on,
        theme: *theme,
        on_toggle: std::rc::Rc::new(on_toggle),
    }
    .into_any_element()
}

/// What a switch runs when it flips, shared by its click and key paths.
type SwitchToggleFn = std::rc::Rc<dyn Fn(&mut Window, &mut App)>;

#[derive(IntoElement)]
struct Switch {
    id: SharedString,
    name: SharedString,
    on: bool,
    theme: Theme,
    on_toggle: SwitchToggleFn,
}

impl RenderOnce for Switch {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let Switch {
            id,
            name,
            on,
            theme,
            on_toggle,
        } = self;
        // The handle has to outlive the frame so focus survives a repaint;
        // keyed state lives as long as this switch keeps being drawn.
        let focus = window
            .use_keyed_state(
                gpui::ElementId::Name(format!("{id}-focus").into()),
                cx,
                |_, cx| cx.focus_handle().tab_stop(true),
            )
            .read(cx)
            .clone();
        let geometry = SwitchGeometry::new(&theme);
        let selector = id.clone();
        // The pill is 18px tall, so the pointer's target reaches past it to
        // 24px without taking part in layout.
        let target = div()
            .absolute()
            .left_0()
            .right_0()
            .top(-geometry.spill)
            .bottom(-geometry.spill)
            .cursor_pointer()
            .on_mouse_up(MouseButton::Left, {
                let on_toggle = on_toggle.clone();
                move |_, window, cx| on_toggle(window, cx)
            });
        let track = div()
            .id(gpui::ElementId::Name(id.clone()))
            // Tests find a switch by its id.
            .debug_selector(move || selector.to_string())
            .track_focus(&focus)
            .key_context("Switch")
            .role(Role::Switch)
            .aria_label(name)
            .aria_toggled(toggled(on))
            .on_a11y_action(AccessibleAction::Click, {
                let on_toggle = on_toggle.clone();
                move |_, window, cx| on_toggle(window, cx)
            })
            .relative()
            .flex_none()
            .w(geometry.width)
            .h(geometry.height)
            .rounded_full()
            // `focus_ring_outside` reserves a 1px edge, which is the inset.
            .focus_ring_outside(&theme)
            .flex()
            .items_center()
            .on_action(move |_: &crate::SwitchToggle, window, cx| on_toggle(window, cx));
        let (track_off, knob_off, knob_on) =
            (theme.border_control(), knob_off(&theme), theme.accent_fg);
        let target = std::cell::Cell::new(Some(target));
        crate::motion::state(
            track,
            id,
            &theme,
            Motion::Travel,
            if on { 1.0 } else { 0.0 },
            move |track, value| {
                track
                    .bg(crate::motion::blend(
                        track_off,
                        theme.accent,
                        value,
                    ))
                    .child(
                        div()
                            .flex_none()
                            .size(geometry.knob)
                            .rounded_full()
                            .bg(crate::motion::blend(knob_off, knob_on, value))
                            // Relative, so the knob travels without re-laying out the
                            // track — and without moving the hitbox the click lands on.
                            .relative()
                            .left(geometry.travel * value),
                    )
                    .children(target.take())
            },
        )
    }
}

/// The knob while off: the palette's own knob where it reads on the off track,
/// the canvas where it would not.
fn knob_off(theme: &Theme) -> gpui::Hsla {
    if theme.has_ink_states() { theme.accent_fg } else { theme.background }
}

/// The switch's shape. It follows the UI size like every control's height.
#[derive(Clone, Copy)]
struct SwitchGeometry {
    width: Pixels,
    height: Pixels,
    knob: Pixels,
    travel: Pixels,
    /// How far the pointer's target reaches past the pill, above and below.
    spill: Pixels,
}

impl SwitchGeometry {
    fn new(theme: &Theme) -> Self {
        let (width, height) = (theme.ui_px(30.), theme.ui_px(18.));
        let knob = height - INSET * 2.;
        Self {
            width,
            height,
            knob,
            travel: width - INSET * 2. - knob,
            spill: ((ButtonSize::Default.height(theme) - height) / 2.).max(px(0.)),
        }
    }
}

/// Between the knob and the pill's edge.
const INSET: Pixels = px(1.);

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::{appearance::contrast, ThemeId};

    /// The knob is inset equally at both ends of its travel, and the target a
    /// pointer aims at is at least 24px.
    #[test]
    fn a_switch_knob_lands_flush_and_the_target_is_full_size() {
        let theme = Theme::dark();
        let g = SwitchGeometry::new(&theme);
        assert!(g.travel > px(0.));
        assert_eq!(INSET + g.knob + g.travel + INSET, g.width);
        assert_eq!(INSET * 2. + g.knob, g.height);
        assert!(g.height + g.spill * 2. >= px(24.) && g.width >= px(24.));
    }

    /// Neither state leans on colour alone: the knob's side shows it, so the
    /// knob has to be visible on both tracks.
    #[test]
    fn the_knob_is_visible_on_both_tracks() {
        for id in ThemeId::ALL {
            let theme = Theme::for_id(id);
            for (state, knob, track) in [
                ("off", knob_off(&theme), theme.border_control()),
                ("on", theme.accent_fg, theme.accent),
            ] {
                let ratio = contrast(knob, track);
                assert!(ratio >= 3.0, "{id:?} {state}: {ratio:.2}");
            }
        }
    }
}
