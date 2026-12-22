//! Framed sections with a title, optional supporting text and caller-owned content.
//!
//! The usage board uses the unpadded card for its full-bleed metric cells and
//! the section wrapper for padded content. Neither owns interaction or focus.
//! [`stat_tile`] is the one small named figure (the menu-bar panel's spend
//! tiles, the Usage Summary strip's tiles).

use gpui::{div, prelude::*, AnyElement, FontWeight, IntoElement, SharedString};

use crate::theme::tokens::{DynamicSpacing, TextSize};
use crate::theme::Theme;
use crate::ui::style::surface::SurfaceExt;
use crate::ui::style::text::num_font;
use crate::ui::text::EllipsizedLine;

/// A card with a padded content area, for a section inside a page.
pub(crate) fn section(
    id: &'static str,
    title: &str,
    description: Option<&str>,
    meta: Option<String>,
    right: Option<AnyElement>,
    content: AnyElement,
    theme: Theme,
) -> AnyElement {
    card(
        id,
        title,
        description,
        meta,
        right,
        div()
            .w_full()
            .px(DynamicSpacing::Base12.px(&theme))
            .pt(DynamicSpacing::Base12.px(&theme))
            .pb(DynamicSpacing::Base12.px(&theme))
            .child(content)
            .into_any_element(),
        theme,
        false,
    )
}

/// A framed header and full-bleed body; callers own the content and clipping choice.
#[allow(clippy::too_many_arguments)]
pub(crate) fn card(
    id: &'static str,
    title: &str,
    description: Option<&str>,
    meta: Option<String>,
    right: Option<AnyElement>,
    content: AnyElement,
    theme: Theme,
    clip: bool,
) -> AnyElement {
    let mut root = div()
        .id(SharedString::from(id))
        .flex_none()
        .w_full()
        .board_surface(&theme, theme.surface_elevated)
        .flex()
        .flex_col()
        .child(
            div()
                .flex_none()
                .px(DynamicSpacing::Base12.px(&theme))
                .py(DynamicSpacing::Base12.px(&theme))
                .flex()
                .flex_col()
                .gap(DynamicSpacing::Base04.px(&theme))
                .border_b_1()
                .border_color(theme.hairline())
                .child(
                    div()
                        .w_full()
                        .flex()
                        .items_center()
                        .gap(DynamicSpacing::Base08.px(&theme))
                        .child(
                            div()
                                .text_size(TextSize::Large.px(&theme))
                                .line_height(theme.ui_px(20.))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(theme.text_primary)
                                .child(title.to_string()),
                        )
                        .children(meta.map(|meta| {
                            div()
                                .text_size(TextSize::Small.px(&theme))
                                .text_color(theme.text_muted)
                                .child(meta)
                        }))
                        .child(div().flex_1())
                        .children(right),
                )
                .children(description.map(|description| {
                    div()
                        .text_size(TextSize::Small.px(&theme))
                        .line_height(theme.ui_px(16.))
                        .text_color(theme.text_muted)
                        .child(description.to_string())
                })),
        )
        .child(content);
    if clip {
        root = root.overflow_hidden();
    }
    root.into_any_element()
}

/// One small named figure, in the metric-cell order (DESIGN.md › Metric
/// cells): the shared group label, the value in tabular digits, then an
/// optional muted detail line. Every line ends in "…" when the tile is
/// narrow. The tile carries no frame: a caller that boxes it (the menu-bar
/// panel) owns that, and one that lays tiles in a grid (Usage) owns the grid.
pub(crate) fn stat_tile(
    label: impl AsRef<str>,
    value: impl Into<SharedString>,
    detail: Option<String>,
    theme: &Theme,
) -> gpui::Div {
    div()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .gap(DynamicSpacing::Base02.px(theme))
        .child(
            div()
                .min_w_0()
                .overflow_hidden()
                .text_size(TextSize::Small.px(theme))
                .text_color(theme.text_muted)
                .child(EllipsizedLine::new(label.as_ref().to_owned())),
        )
        .child(
            div()
                .min_w_0()
                .overflow_hidden()
                .font(num_font())
                .text_size(TextSize::Large.px(theme))
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme.text_primary)
                .child(crate::ui::text::number(SharedString::from(label.as_ref().to_owned()), value)),
        )
        .children(detail.map(|detail| {
            div()
                .min_w_0()
                .overflow_hidden()
                .text_size(TextSize::Small.px(theme))
                .text_color(theme.text_muted)
                .child(EllipsizedLine::new(detail))
        }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stat_tile_shares_its_row_and_shrinks_with_it() {
        let theme = Theme::dark();
        for detail in [None, Some("410K tokens".to_string())] {
            let mut tile = stat_tile("Today", "$3.34", detail, &theme);
            let style = tile.style();
            // Tiles split a row evenly and shrink with it instead of pushing
            // it wider: every line ellipsizes inside the tile.
            assert_eq!(style.flex_grow, Some(1.));
            assert_eq!(style.min_size.width, Some(gpui::px(0.).into()));
        }
    }
}
