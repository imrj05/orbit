//! Window chrome: the top bar's glass chips and buttons, the app-drawn caption
//! buttons (minimize / maximize / close) and the window drag strip.
//!
//! Window management itself is the platform's: caption buttons send the system
//! command (`platform::window_command`), and the drag strip asks the platform
//! to move the window. This module owns only how that chrome looks.

use gpui::{
    div, px, InteractiveElement, IntoElement, MouseButton, ParentElement, Pixels, Styled,
};

use crate::motion::Hover;
use crate::motion::{Lift, LiftExt, Lifted};
use crate::platform::WindowCommand;
use crate::theme::{
    tokens::{button, ButtonSize, IconSize},
    Theme,
};
use crate::ui::icon::{icon, BUTTON_GROUP};
use crate::ui::style::control::TipExt;

// ── top-bar chip primitives ──

/// Shared height of every top-bar control — the quota chip, the "open in"
/// split, the diff chip and the icon buttons — so a row of mixed
/// affordances reads as one instrument panel instead of assorted sizes.
/// It is Zed's `ButtonSize::Medium` at the default UI size, held fixed
/// because the titlebar's traffic-light clearance is fixed px layout
/// (`view::TITLEBAR_CONTROLS_W`).
pub(crate) const HEADER_CTRL_H: f32 = 28.;

/// The corner of every top-bar control: a picker's, since they behave alike.
pub(crate) fn header_ctrl_radius(theme: &Theme) -> Pixels {
    button::icon_radius(ButtonSize::Medium).px(theme)
}

/// Hold a chip in its open state, for controls whose surface is showing (the
/// info popover, the open-in menu, a visible panel). It keeps the fill under
/// the pointer, so hovering an open control never reads as closing it.
pub(crate) fn header_lift(chip: Lifted, theme: &Theme) -> Lifted {
    chip.still().bg(theme.selected_wash())
}

/// Dress a top-bar chip as a picker: bare at rest, the shared wash under the
/// pointer. The caller owns the size and the rounding. The 1px edge is
/// reserved for the focus ring, so nothing moves the row.
pub(crate) fn header_chip(el: gpui::Stateful<gpui::Div>, theme: &Theme) -> Lifted {
    el.border_1()
        .border_color(gpui::transparent_black())
        .lift(theme, Lift::wash(theme))
}

/// A top-bar icon button: a square chip ([`HEADER_CTRL_H`]) holding a
/// centered icon, washed on hover and held while `active` (its
/// surface is open). Callers pass the icon already tinted; the chip itself
/// carries no label.
pub(crate) fn header_icon_button(
    id: &'static str,
    theme: &Theme,
    active: bool,
    child: impl IntoElement,
) -> Lifted {
    let chip = header_chip(
        div()
            .id(id)
            .group(BUTTON_GROUP)
            .size(px(HEADER_CTRL_H))
            .rounded(header_ctrl_radius(theme))
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer(),
        theme,
    )
    .pressed()
    .child(child);
    if active {
        header_lift(chip, theme)
    } else {
        chip
    }
}

/// A bare top-bar icon button: the same square hit box as
/// [`header_icon_button`], but without the chip's hairline or glass fill so
/// it sits flat on the titlebar. Hover is the only affordance.
pub(crate) fn header_ghost_button(
    id: &'static str,
    theme: &Theme,
    child: impl IntoElement,
) -> crate::motion::Hovered<gpui::Stateful<gpui::Div>> {
    let button = div()
        .id(id)
        .group(BUTTON_GROUP)
        .size(px(HEADER_CTRL_H))
        .rounded(header_ctrl_radius(theme))
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .child(child);
    // A ghost control has no frame at rest, so its hover is the wash alone.
    crate::motion::fade(button, id, theme, Hover::wash(theme)).pressed()
}

/// Width of one caption button, matching the metric Windows uses for its own
/// (`platform::WINDOW_CONTROLS_W` is three of them).
pub(crate) const CAPTION_BUTTON_W: f32 = 46.;

/// The window's own minimize / maximize / close buttons, drawn by the app on
/// the platforms where it paints the caption (`platform::draws_window_controls`).
///
/// Each button runs the system's own command through
/// [`platform::window_command`] — the same one a real caption button sends — so
/// nothing about window management is reimplemented here.
pub(crate) fn window_controls(theme: Theme, maximized: bool) -> impl IntoElement {
    div()
        .flex()
        .items_center()
        .h_full()
        .child(caption_button(
            theme,
            "window-minimize",
            "icons/minus.svg",
            WindowCommand::Minimize,
            false,
            tr!("platform.minimize"),
        ))
        .child(caption_button(
            theme,
            "window-maximize",
            // The glyph follows the window state, as the OS button does.
            if maximized {
                "icons/window-restore.svg"
            } else {
                "icons/window-maximize.svg"
            },
            WindowCommand::ToggleMaximize,
            false,
            if maximized {
                tr!("platform.restore")
            } else {
                tr!("platform.maximize")
            },
        ))
        .child(caption_button(
            theme,
            "window-close",
            "icons/x.svg",
            WindowCommand::Close,
            true,
            tr!("platform.close_window"),
        ))
}

/// One caption button: a flat 46px hit area with a centred glyph. Close is the
/// one that turns red under the pointer, the way Windows' own does, and its
/// glyph brightens with it.
fn caption_button(
    theme: Theme,
    id: &'static str,
    glyph: &'static str,
    command: WindowCommand,
    close: bool,
    label: String,
) -> impl IntoElement {
    let fill = if close {
        theme.error
    } else {
        theme.hover_wash()
    };
    let mut glyph_el = icon(glyph, IconSize::Medium.px(&theme), theme.text_secondary);
    if close {
        // The close glyph rides the caption's red hover; the shared button ink
        // lift already brightens it.
        glyph_el = glyph_el.text_color(theme.text_secondary);
    }
    let button = div()
        .id(id)
        .group(BUTTON_GROUP)
        .w(px(CAPTION_BUTTON_W))
        .h_full()
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .on_mouse_up(MouseButton::Left, move |_, window, _| {
            crate::platform::window_command(window, command)
        })
        .tip(label)
        .child(glyph_el);
    crate::motion::fade(button, id, &theme, Hover::wash_in(fill)).pressed()
}

/// Turn a header strip into a window drag region.
///
/// The press is handed to the OS rather than to GPUI's `WindowControlArea::Drag`
/// on the platform where the app paints the caption — see
/// [`platform::start_window_drag`] for why that path is closed to this app.
/// Elsewhere the platform's own drag area is what moves the window.
///
/// A double-click on a titlebar is the platform's own gesture — zoom, minimise,
/// or nothing, per System Settings → Desktop & Dock. Because the app paints its
/// own titlebar, AppKit's titlebar view never sees the press, so the action is
/// asked for explicitly instead of being handled here: `titlebar_double_click`
/// reads `AppleActionOnDoubleClick` and runs exactly what every other app on the
/// machine would run. A single click stays a no-op, so the drag strip is
/// unaffected.
pub(crate) fn window_drag_region(el: gpui::Div) -> gpui::Div {
    #[cfg(target_os = "macos")]
    let el = el.on_mouse_down(
        MouseButton::Left,
        |event: &gpui::MouseDownEvent, window, _| {
            // The second press of a double-click carries the count; a drag starts
            // on the first, so this never fires for one.
            if event.click_count == 2 {
                window.titlebar_double_click();
            }
        },
    );
    #[cfg(windows)]
    {
        el.on_mouse_down(MouseButton::Left, |_, window, _| {
            crate::platform::start_window_drag(window)
        })
    }
    #[cfg(not(windows))]
    {
        el.window_control_area(gpui::WindowControlArea::Drag)
    }
}

#[cfg(test)]
mod helpers_moved_tests {
    use super::*;
    use gpui::{div, Styled};

    /// `header_chip` dresses the surface (hairline, glass, hover lift) but
    /// must leave the caller's rounding alone: a circular control may use
    /// `rounded_full` while the rectangular chips take [`header_ctrl_radius`],
    /// so a rest style that also set the corners would square the circle off.
    #[test]
    fn chip_glass_keeps_the_callers_rounding() {
        let theme = Theme::dark();
        let round = div().rounded_full().style().corner_radii.clone();
        let square = div()
            .rounded(header_ctrl_radius(&theme))
            .style()
            .corner_radii
            .clone();
        assert_ne!(round, square);
        assert_eq!(
            header_chip(div().id("round").rounded_full(), &theme)
                .style()
                .corner_radii
                .clone(),
            round
        );
        assert_eq!(
            header_chip(
                div().id("square").rounded(header_ctrl_radius(&theme)),
                &theme
            )
            .style()
            .corner_radii
            .clone(),
            square
        );
    }
}
