//! Keyboard keys for inline shortcut hints: one keycap, a chord of keycaps,
//! and the working-folder pickers' key legend.

use crate::theme::tokens::{picker, DynamicSpacing, IconSize, Radius, TextSize};
use crate::theme::Theme;
use gpui::{
    div, prelude::FluentBuilder as _, svg, AnyElement, InteractiveElement, IntoElement,
    ParentElement, SharedString, Styled,
};

/// The icon a key mark draws as.
///
/// As text, each mark (`↵`, `⌥`, `⌘`, `↑`) comes from whichever font covers it,
/// smaller than its font size and at that font's own height, so a cap looked
/// half empty and the caps in one chord sat unevenly. An icon has its own size
/// and is centred in its box. Words (`Esc`, `Tab`) and letters stay text.
///
/// The number is how much emptier the mark's sides are than `⌘`'s, on the icon's
/// 24-unit grid. A chord takes it back, so its marks sit evenly.
fn key_icon(mark: char) -> Option<(&'static str, f32)> {
    Some(match mark {
        '↵' => ("icons/key-return.svg", 1.),
        '⌥' => ("icons/key-option.svg", 1.),
        '⌘' => ("icons/key-command.svg", 0.),
        '⌃' => ("icons/chevron-up.svg", 3.),
        '⇧' => ("icons/key-shift.svg", 2.),
        '↑' => ("icons/arrow-up.svg", 3.),
        '↓' => ("icons/arrow-down.svg", 3.),
        '←' => ("icons/arrow-left.svg", 2.),
        '→' => ("icons/arrow-right.svg", 2.),
        _ => return None,
    })
}

/// One part of a cap's label.
#[derive(Debug, PartialEq)]
enum KeyPart {
    Icon(&'static str, f32),
    Text(String),
}

/// Split a label into its marks and the text between them: `⌘⇧N` is two icons
/// and an `N`, `Ctrl+N` one text.
fn key_parts(label: &str) -> Vec<KeyPart> {
    let mut parts = Vec::new();
    for ch in label.chars() {
        match (key_icon(ch), parts.last_mut()) {
            (Some((path, slack)), _) => parts.push(KeyPart::Icon(path, slack)),
            (None, Some(KeyPart::Text(text))) => text.push(ch),
            (None, _) => parts.push(KeyPart::Text(ch.to_string())),
        }
    }
    parts
}

/// The keycap both forms share: 20px high and at least as wide, with 16px marks
/// (their stroke is then a full pixel) and 12px text.
fn keycap(label: &str, theme: &Theme) -> gpui::Div {
    let parts = key_parts(label);
    let chord = parts.len() > 1;
    div()
        .h(theme.ui_px(20.))
        .min_w(theme.ui_px(20.))
        .rounded(Radius::Small.px(theme))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .gap(DynamicSpacing::Base02.px(theme))
        .bg(theme.selected_wash())
        .font_weight(gpui::FontWeight::MEDIUM)
        .text_size(TextSize::Small.px(theme))
        .text_color(theme.text_secondary)
        .children(parts.into_iter().map(|part| {
            match part {
                KeyPart::Icon(path, slack) => svg()
                    .path(path)
                    .flex_none()
                    .size(IconSize::Medium.px(theme))
                    .when(chord, |icon| {
                        icon.mx(-IconSize::Medium.px(theme) * (slack / 24.))
                    })
                    .text_color(theme.text_secondary)
                    .debug_selector(|| "kbd-key-icon".to_string())
                    .into_any_element(),
                KeyPart::Text(text) => div().child(text).into_any_element(),
            }
        }))
}

/// Render a key label supplied by the caller.
pub(crate) fn kbd_key(label: impl Into<SharedString>, theme: &Theme) -> AnyElement {
    let label = label.into();
    // An icon brings its own margin; a word needs one.
    let inset = match key_parts(&label).as_slice() {
        [KeyPart::Icon(..)] => gpui::px(0.),
        _ => DynamicSpacing::Base04.px(theme),
    };
    keycap(&label, theme)
        .px(inset)
        .debug_selector(|| "kbd-key".to_string())
        .into_any_element()
}

/// One already formatted chord in a shortcut reference row. Unlike the
/// inline legend, this keeps the platform's entire label on a single cap.
pub(crate) fn chord_keycap(
    label: impl Into<SharedString>,
    inset: DynamicSpacing,
    theme: &Theme,
) -> gpui::Div {
    keycap(&label.into(), theme).px(inset.px(theme))
}

/// Group the platform-specific key labels of a canonical shortcut chord.
pub(crate) fn kbd_shortcut(chord: &str, theme: &Theme) -> AnyElement {
    div()
        .flex_none()
        .flex()
        .items_center()
        .gap(DynamicSpacing::Base04.px(theme))
        .children(
            chord
                .split('-')
                .filter(|part| !part.is_empty())
                .map(|part| kbd_key(crate::platform::shortcuts::label(part), theme)),
        )
        .into_any_element()
}

/// A chord as plain muted text, `⌘ N`: the quiet form for a row that names its
/// own shortcut at the trailing edge, where a keycap would outweigh the label.
pub(crate) fn shortcut_text(chord: &str, theme: &Theme) -> gpui::Div {
    let keys = chord
        .split('-')
        .filter(|part| !part.is_empty())
        .map(crate::platform::shortcuts::label)
        .collect::<Vec<_>>()
        .join(" ");
    div()
        .flex_none()
        .text_size(TextSize::Small.px(theme))
        .text_color(theme.text_muted)
        .child(keys)
}

/// Keyboard legend shared by the working-folder pickers, as their whole footer
/// (no note). The remote level uses Escape to go back; elsewhere it closes the
/// picker.
pub(crate) fn working_folder_keyboard_hints(theme: &Theme) -> gpui::Div {
    working_folder_footer(None, theme)
}

/// A picker's footer zone: **one** hairline, then an optional note (what the
/// choice does — "Choosing a folder starts a new task there"), then the key
/// legend. Note and legend share the header's and the rows' 10px edge, and the
/// note wraps rather than clipping a longer translation. Grouped under a single
/// rule so a note never stacks a second hairline on the legend's.
pub(crate) fn working_folder_footer(note: Option<SharedString>, theme: &Theme) -> gpui::Div {
    div()
        .debug_selector(|| "picker-footer".to_string())
        .flex_none()
        .w_full()
        .flex()
        .flex_col()
        .border_t_1()
        .border_color(theme.hairline())
        .children(note.map(|note| {
            div()
                .debug_selector(|| "picker-footer-note".to_string())
                .w_full()
                .px(picker::search_padding_x(theme))
                .pt(DynamicSpacing::Base06.px(theme))
                .whitespace_normal()
                .text_size(TextSize::XSmall.px(theme))
                .text_color(theme.text_muted)
                .child(
                    div()
                        .debug_selector(|| "picker-footer-note-text".to_string())
                        .w_full()
                        .child(note),
                )
        }))
        .child(keyboard_legend(theme))
}

fn keyboard_legend(theme: &Theme) -> gpui::Div {
    let group = |id: &'static str, keys: &[&str], label: String| {
        div()
            .debug_selector(move || id.to_string())
            .flex_none()
            .flex()
            .items_center()
            .gap(DynamicSpacing::Base06.px(theme))
            .child(
                div().flex().gap(DynamicSpacing::Base04.px(theme)).children(
                    keys.iter()
                        .map(|key| kbd_key(crate::platform::shortcuts::label(key), theme)),
                ),
            )
            .child(div().whitespace_nowrap().child(label))
    };
    div()
        .debug_selector(|| "working-folder-keyboard-hints".to_string())
        .flex_none()
        .w_full()
        .flex()
        .flex_wrap()
        .items_center()
        // Twice the gap inside a group, so each label reads with its own keys.
        .gap_x(DynamicSpacing::Base12.px(theme))
        .gap_y(DynamicSpacing::Base06.px(theme))
        .px(picker::search_padding_x(theme))
        .py(DynamicSpacing::Base06.px(theme))
        .text_size(TextSize::XSmall.px(theme))
        .text_color(theme.text_muted)
        .child(group(
            "working-folder-hint-navigate",
            &["up", "down"],
            tr!("working_folder.hint_navigate"),
        ))
        .child(group(
            "working-folder-hint-select",
            &["enter"],
            tr!("working_folder.hint_select"),
        ))
        .child(group(
            "working-folder-hint-close",
            &["escape"],
            tr!("common.close"),
        ))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Marks draw as icons, alone or inside a chord; words and letters stay text.
    #[test]
    fn key_marks_draw_as_icons() {
        use gpui::AssetSource as _;
        for mark in "↵⌥⌘⌃⇧↑↓←→".chars() {
            let (path, _) = key_icon(mark).unwrap_or_else(|| panic!("{mark} keeps its text glyph"));
            let bytes = crate::assets::Assets.load(path).ok().flatten();
            assert!(bytes.is_some(), "{path} is not embedded");
        }
        for text in ["Esc", "Tab", "Ctrl+Shift+N", "B", "1"] {
            assert_eq!(key_parts(text), [KeyPart::Text(text.to_string())]);
        }
        assert_eq!(
            key_parts("⌘⇧N"),
            [
                KeyPart::Icon("icons/key-command.svg", 0.),
                KeyPart::Icon("icons/key-shift.svg", 2.),
                KeyPart::Text("N".to_string()),
            ]
        );
    }

    struct KeyProbe;

    impl Render for KeyProbe {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let theme = *crate::theme::get(cx);
            div().flex().child(kbd_key("↑", &theme))
        }
    }

    /// A mark fills its cap: 16px in the middle of a 20px square.
    #[gpui::test]
    fn a_mark_is_centred_in_a_square_cap(cx: &mut TestAppContext) {
        cx.update(|cx| cx.set_global(crate::theme::Theme::for_id(crate::theme::ThemeId::Orbit)));
        let (view, cx) = cx.add_window_view(|_, _| KeyProbe);
        cx.draw(
            point(px(0.), px(0.)),
            gpui::size(px(100.), px(40.)),
            |_, _| view.clone().into_element(),
        );
        let cap = cx.debug_bounds("kbd-key").expect("cap");
        let icon = cx.debug_bounds("kbd-key-icon").expect("icon");
        assert_eq!(cap.size, gpui::size(px(20.), px(20.)));
        assert_eq!(icon.size, gpui::size(px(16.), px(16.)));
        assert_eq!(icon.center(), cap.center());
    }

    use crate::ui::row::{picker_entry, PickerRow};
    use gpui::{point, px, Context, IntoElement, Render, TestAppContext, Window};

    /// A picker row over the shared footer, as a picker lays them out.
    struct FooterProbe;

    impl Render for FooterProbe {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let theme = *crate::theme::get(cx);
            div()
                .w(px(300.))
                .flex()
                .flex_col()
                .child(
                    picker_entry(div(), &theme).child(
                        PickerRow::new("Row", theme.text_primary, theme.text_muted)
                            .icon("icons/folder.svg", theme.text_muted)
                            .into_element(&theme),
                    ),
                )
                .child(working_folder_footer(
                    Some("Choosing a folder starts a new task there.".into()),
                    &theme,
                ))
        }
    }

    /// The footer's note starts on the rows' edge — the glyph's — instead of
    /// the 4px inset a vertical padding token once gave it.
    #[gpui::test]
    fn the_footer_note_shares_the_rows_edge(cx: &mut TestAppContext) {
        cx.update(|cx| cx.set_global(crate::theme::Theme::for_id(crate::theme::ThemeId::Orbit)));
        let (view, cx) = cx.add_window_view(|_, _| FooterProbe);
        cx.draw(
            point(px(0.), px(0.)),
            gpui::size(px(400.), px(300.)),
            |_, _| view.clone().into_element(),
        );
        let glyph = cx.debug_bounds("picker-row-leading").expect("row glyph");
        let text = cx
            .debug_bounds("picker-footer-note-text")
            .expect("note text");
        assert!(
            (text.left() - glyph.left()).abs() <= px(1.),
            "the note's text starts on the rows' edge: {text:?} vs {glyph:?}"
        );
    }
}
