//! Small, reusable Git-page widgets.
//!
//! These are the pieces every tab shares — status badges, checkboxes, buttons,
//! ref chips, the spinner, the pager, and the empty-state note. They are
//! deliberately page-agnostic so a History row, a Graph row, an Issues row, or
//! a future Pulls row can reuse them without caring which tab paints them.

use gpui::{div, prelude::*, px, AnyElement, ClickEvent, FontWeight, Hsla, Window};

use crate::git::RefKind;
use crate::theme::tokens::{ButtonSize, DynamicSpacing, IconSize, Radius, TextSize};
use crate::theme::Tone;
use crate::theme::Theme;
use crate::ui::button::{Button, ButtonVariant, IconButton};
use crate::ui::chip::{Badge};
use crate::ui::prelude::empty_state_glyph;
use crate::ui::prelude::icon;
use crate::ui::prelude::refresh_glyph;

/// The color for a `git status` porcelain badge byte.
pub fn status_color(badge: char, theme: Theme) -> Hsla {
    match badge {
        'A' | '?' => theme.success,
        'D' => theme.error,
        'U' => theme.success,
        'R' | 'C' => theme.warning,
        _ => theme.warning,
    }
}

/// A 16px checkbox, drawn (not a native control) so it matches the theme.
pub fn check_box(checked: bool, theme: Theme) -> gpui::Div {
    div()
        .size(px(16.))
        .rounded(Radius::Small.px(&theme))
        .border_1()
        .border_color(if checked {
            theme.accent
        } else {
            theme.border_strong
        })
        .bg(if checked {
            theme.accent
        } else {
            theme.surface_secondary
        })
        .flex()
        .items_center()
        .justify_center()
        .when(checked, |box_| {
            box_.child(icon(
                "icons/check.svg",
                IconSize::Indicator.px(&theme),
                theme.accent_fg,
            ))
        })
}

/// A Medium action button with an optional leading glyph: the shared
/// [`ButtonVariant::Primary`] when `primary`, otherwise the outlined secondary
/// the Git bar uses. `disabled` renders the disabled state and drops the click.
pub fn action_button(
    id: &'static str,
    label: &str,
    leading: Option<AnyElement>,
    primary: bool,
    disabled: bool,
    theme: Theme,
    listener: impl Fn(&ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> AnyElement {
    let variant = if primary {
        ButtonVariant::Primary
    } else {
        ButtonVariant::Secondary
    };
    sized_action_button(id, label, leading, variant, ButtonSize::Medium, disabled, theme, listener)
}

/// [`action_button`] at a form's height, for a Settings row or a dialog.
pub fn form_action_button(
    id: &'static str,
    label: &str,
    leading: Option<AnyElement>,
    primary: bool,
    disabled: bool,
    theme: Theme,
    listener: impl Fn(&ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> AnyElement {
    let variant = if primary {
        ButtonVariant::Primary
    } else {
        ButtonVariant::Secondary
    };
    sized_action_button(id, label, leading, variant, ButtonSize::Large, disabled, theme, listener)
}

#[allow(clippy::too_many_arguments)]
fn sized_action_button(
    id: &'static str,
    label: &str,
    leading: Option<AnyElement>,
    variant: ButtonVariant,
    size: ButtonSize,
    disabled: bool,
    theme: Theme,
    listener: impl Fn(&ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> AnyElement {
    let mut button = Button::new(id, variant)
        .size(size)
        .label(label.to_string())
        .disabled(disabled);
    if let Some(leading) = leading {
        button = button.leading(leading);
    }
    button.on_click(&theme, listener).into_any_element()
}

/// An icon-only row-action button (`ButtonSize::Default`), with a tooltip so
/// the glyph is never a guess. Stops propagation so clicking it never also triggers the
/// row's own click handler.
pub fn row_button(
    id: impl Into<gpui::SharedString>,
    icon_path: &'static str,
    tip_key: &'static str,
    theme: Theme,
    listener: impl Fn(&ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> AnyElement {
    let label = tr!(tip_key);
    IconButton::new(gpui::ElementId::Name(id.into()), icon_path)
        .tip(label)
        .on_click(&theme, move |event, window, cx| {
            cx.stop_propagation();
            listener(event, window, cx);
        })
        .into_any_element()
}

/// A [`row_button`] wearing the refresh arrow, which turns while `active`. A
/// click during that time does nothing: the request is already out.
pub fn row_refresh_button(
    id: impl Into<gpui::SharedString>,
    active: bool,
    tip_key: &'static str,
    theme: Theme,
    listener: impl Fn(&ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> AnyElement {
    let id: gpui::SharedString = id.into();
    let glyph = refresh_glyph(
        gpui::ElementId::Name(format!("{id}-spin").into()),
        ButtonSize::Default.icon_size().px(&theme),
        active,
        theme.text_muted,
        theme,
    );
    IconButton::glyph(gpui::ElementId::Name(id), glyph)
        .tip(tr!(tip_key))
        .on_click(&theme, move |event, window, cx| {
            cx.stop_propagation();
            if !active {
                listener(event, window, cx);
            }
        })
        .into_any_element()
}

/// A small ref badge (`main`, `origin/main`, `v1.2.0`), colored by kind.
pub fn ref_badge(name: &str, kind: RefKind, theme: Theme) -> AnyElement {
    let tone = match kind {
        RefKind::Head => Tone::Accent,
        RefKind::Branch | RefKind::Remote | RefKind::Tag => Tone::Neutral,
    };
    Badge::new(name.to_string(), tone)    .render(&theme)
}

/// The pager at the end of a paginated list.
pub fn load_more(
    theme: Theme,
    loading: bool,
    listener: impl Fn(&ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> AnyElement {
    Button::new("git-load-more", ButtonVariant::Secondary)
        .size(ButtonSize::Large)
        .label(if loading {
            tr!("git_panel.loading")
        } else {
            tr!("git_panel.load_more")
        })
        .loading(loading)
        .on_click(&theme, listener)
        .mx(DynamicSpacing::Base12.px(&theme))
        .mt(DynamicSpacing::Base06.px(&theme))
        .into_any_element()
}

/// A centered empty/error state: an icon tile, a title, and optional detail.
pub fn empty_note(
    theme: Theme,
    glyph: &'static str,
    title: &str,
    detail: Option<&str>,
) -> AnyElement {
    let mut column = div()
        .flex_1()
        .min_h_0()
        .min_w_0()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .px(DynamicSpacing::Base16.px(&theme))
        .py(px(60.))
        .child(empty_state_glyph(theme, glyph))
        .child(
            div()
                .mt(DynamicSpacing::Base16.px(&theme))
                .text_size(TextSize::Default.px(&theme))
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme.text_primary)
                .child(title.to_string()),
        );
    if let Some(detail) = detail {
        column = column.child(
            div()
                .mt(DynamicSpacing::Base06.px(&theme))
                .max_w(px(360.))
                .text_align(gpui::TextAlign::Center)
                .text_size(TextSize::Small.px(&theme))
                .line_height(theme.ui_px(17.))
                .text_color(theme.text_muted)
                .child(detail.to_string()),
        );
    }
    column.into_any_element()
}
