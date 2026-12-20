//! Text roles that are not a size: the numeric face and the group label.

use gpui::{px, Font, FontFeatures, Hsla, Pixels, SharedString, Window};
use std::sync::Arc;

use crate::theme;

/// The UI face with tabular, lining figures, so numbers in a column (a table
/// cell, a meter, a token count) line up digit for digit.
pub(crate) fn num_font() -> Font {
    let mut font = gpui::font(theme::ui_font_family());
    font.features = FontFeatures(Arc::new(vec![
        ("tnum".to_string(), 1),
        ("lnum".to_string(), 1),
    ]));
    font
}

/// The advance width of one line of UI text at `size`, shaped with the app's
/// UI face.
///
/// A control that reserves room for a label it is about to reveal needs the
/// label's real width: a fixed reserve stops fitting as soon as the UI font
/// size, the spacing density or the locale changes. Shaping goes through the
/// window's text system, so callers pass the window they are rendering.
pub(crate) fn text_width(window: &Window, text: &str, size: Pixels) -> Pixels {
    if text.is_empty() {
        return px(0.);
    }
    let run = gpui::TextRun {
        len: text.len(),
        font: gpui::font(theme::ui_font_family()),
        color: Hsla::transparent_black(),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    window
        .text_system()
        .shape_line(SharedString::from(text.to_string()), size, &[run], None)
        .width
}

/// The **Label** role (DESIGN.md §Hierarchy): the eyebrow that names a group —
/// a sidebar list, a settings board, a picker section. `TextSize::XSmall`,
/// medium weight, `text_muted`, uppercase, one line ending in "…". The casing
/// is applied here, so a translation is written in its natural case and every
/// group label reads the same wherever it appears. Sizes come from the theme,
/// so the UI font size and density preferences scale it.
pub(crate) fn section_label(text: impl AsRef<str>, theme: &theme::Theme) -> gpui::Div {
    use gpui::{div, FontWeight, ParentElement, Styled};

    use crate::theme::tokens::TextSize;
    use crate::ui::text::EllipsizedLine;

    div()
        .min_w_0()
        .overflow_hidden()
        .text_size(TextSize::XSmall.px(theme))
        .font_weight(FontWeight::MEDIUM)
        .text_color(theme.text_muted)
        .child(EllipsizedLine::new(text.as_ref().to_uppercase()))
}

/// The count a [`section_label`] carries on its row: the label's size and
/// ink with tabular figures, so a changing count does not shift the row.
pub(crate) fn section_count(key: impl AsRef<str>, count: usize, theme: &theme::Theme) -> gpui::Div {
    use gpui::{div, ParentElement, Styled};

    use crate::theme::tokens::TextSize;

    div()
        .flex_none()
        .text_size(TextSize::XSmall.px(theme))
        .font(num_font())
        .text_color(theme.text_muted)
        .child(crate::ui::text::number(
            gpui::SharedString::from(format!("count-{}", key.as_ref())),
            count.to_string(),
        ))
}

#[cfg(test)]
mod tests {
    /// One label register: a surface that names a group calls
    /// [`super::section_label`] instead of rebuilding it from tokens, which is
    /// how the sidebar, Settings, Usage and Git ended up with four looks for
    /// the same job. The hand-built recipe is an uppercase string painted in
    /// `XSmall` muted ink; none of the adopted surfaces may assemble it.
    #[test]
    fn group_labels_use_the_shared_recipe() {
        let surfaces = [
            ("app/view.rs", include_str!("../../app/view.rs")),
            ("app/settings.rs", include_str!("../../app/settings.rs")),
            ("app/skills_ui.rs", include_str!("../../app/skills_ui.rs")),
            ("app/subagents_ui.rs", include_str!("../../app/subagents_ui.rs")),
            ("git_panel/mod.rs", include_str!("../../git_panel/mod.rs")),
        ];
        for (name, source) in surfaces {
            let lines: Vec<&str> = source.lines().collect();
            for (ix, line) in lines.iter().enumerate() {
                if !line.contains(".to_uppercase()") {
                    continue;
                }
                let window = lines[ix.saturating_sub(4)..ix].join("\n");
                assert!(
                    !(window.contains("TextSize::XSmall") && window.contains("text_muted")),
                    "{name}:{}: a hand-built group label; use ui::style::text::section_label",
                    ix + 1
                );
            }
        }
    }
}
