//! The shared diff-row painters: file headers, hunk headers, meta lines, gap
//! rows, and syntax-coloured code rows.
//!
//! Extracted from the Review pane so the pane's diff and the Review page's
//! per-file preview render identically. The pane still owns its virtualized
//! list and gap expansion; this module owns the row vocabulary, which is why
//! it has no state and takes only a [`Theme`].

use gpui::{
    div, prelude::*, px, AnyElement, Div, Font, FontFeatures, FontStyle, FontWeight, Hsla, Pixels,
    SharedString, StyledText, TextRun, Window,
};

use crate::review::{self, LineKind};
use crate::theme::tokens::{DynamicSpacing, IconSize, TextSize};
use crate::theme::{self, Theme};
use crate::ui::diff::{DiffGutter, DiffRow, DiffTone};
use crate::ui::icon::disclosure_chevron;
use crate::ui::prelude::{file_glyph, icon};

/// Review diff row metrics, shared by every surface that paints rows.
pub const DIFF_TEXT_SIZE: f32 = 12.5;
/// File headers are one fixed row.
pub const REVIEW_FILE_HEADER_HEIGHT: f32 = 36.;
/// A grouped list's section divider is one fixed row — tall enough to seat a
/// 28px bulk action button beside its label and counts.
pub const REVIEW_SECTION_HEADER_HEIGHT: f32 = 40.;
/// Hunk and meta rows are one fixed row.
pub const REVIEW_HUNK_HEIGHT: f32 = 24.;

/// One file's header row: collapse chevron, glyph, path, and line counts.
/// Returns a plain `Div` so the owning surface can make it actionable (the
/// Review pane toggles the file's rows with a click).
pub fn render_file_header(
    file: &review::File,
    theme: Theme,
    nerd: Option<&SharedString>,
    dark: bool,
    collapsed: bool,
    // The pinned copy of a header and the row in the list each keep their own
    // caret, since both can be on screen at once.
    sticky: bool,
    note: Option<&str>,
) -> Div {
    let fallback = icon(
        "icons/file.svg",
        IconSize::Medium.px(&theme),
        theme.text_muted,
    )
    .into_any_element();
    let glyph = file_glyph(&file.path, dark, nerd, IconSize::Medium.px(&theme), fallback);
    div()
        .w_full()
        .min_w_0()
        .h(px(REVIEW_FILE_HEADER_HEIGHT))
        .px(DynamicSpacing::Base12.px(&theme))
        .flex()
        .items_center()
        .gap(DynamicSpacing::Base08.px(&theme))
        .border_b_1()
        .border_color(theme.hairline())
        .bg(theme.page_fill(theme.surface_elevated))
        .child(disclosure_chevron(
            format!(
                "review-caret-{}-{}",
                if sticky { "sticky" } else { "row" },
                file.path
            ),
            !collapsed,
            IconSize::Medium.px(&theme),
            theme.text_muted,
            &theme,
        ))
        .child(glyph)
        .child(
            div()
                .min_w_0()
                .flex_1()
                .overflow_hidden()
                .whitespace_nowrap()
                .font_family(theme::code_font_family())
                .text_size(TextSize::Small.px(&theme))
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme.text_secondary)
                .child(file.path.clone()),
        )
        // Provenance a Git diff cannot show: this file changed with no tool
        // call naming it. Muted, so it reads as a note on the row.
        .children(note.filter(|note| !note.is_empty()).map(|note| {
            div()
                .flex_none()
                .whitespace_nowrap()
                .text_size(TextSize::XSmall.px(&theme))
                .text_color(theme.text_muted)
                .child(note.to_owned())
        }))
        .child(
            div()
                .text_size(TextSize::Small.px(&theme))
                .text_color(if file.additions > 0 {
                    theme.success
                } else {
                    theme.text_muted
                })
                .child(crate::ui::text::number(gpui::SharedString::from(format!("add-{}", file.path)), format!("+{}", file.additions))),
        )
        .child(
            div()
                .text_size(TextSize::Small.px(&theme))
                .text_color(if file.deletions > 0 {
                    theme.error
                } else {
                    theme.text_muted
                })
                .child(crate::ui::text::number(gpui::SharedString::from(format!("delete-{}", file.path)), format!("-{}", file.deletions))),
        )
}

/// A group divider in a grouped list ("Staged" / "Changes"): a leading
/// stage / unstage glyph, the label, its file count in a quiet pill, the
/// section's actions, and its line deltas at the far edge.
pub fn render_section_header(
    label: &str,
    icon_path: Option<&'static str>,
    count: usize,
    additions: u64,
    deletions: u64,
    actions: Option<AnyElement>,
    theme: Theme,
) -> Div {
    div()
        .w_full()
        .h(px(REVIEW_SECTION_HEADER_HEIGHT))
        .px(DynamicSpacing::Base16.px(&theme))
        .flex()
        .items_center()
        .gap(px(10.))
        .border_b_1()
        .border_color(theme.hairline())
        // The section head sits on the page's own canvas (clear over a
        // page's glass) — the raised surface is reserved for the file rows
        // below it.
        .bg(theme.page_canvas())
        .when_some(icon_path, |row, icon_path| {
            row.child(icon(
                icon_path,
                IconSize::Medium.px(&theme),
                theme.text_secondary,
            ))
        })
        .child(
            div()
                .text_size(TextSize::Small.px(&theme))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme.text_primary)
                .child(label.to_string()),
        )
        .child(
            div()
                .min_w(px(22.))
                .h(px(18.))
                .px(px(7.))
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .bg(theme.overlay)
                .text_size(TextSize::XSmall.px(&theme))
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme.text_secondary)
                .child(crate::ui::text::number(gpui::SharedString::from(format!("count-{label}")), count.to_string())),
        )
        .child(div().flex_1())
        .when_some(actions, |row, actions| row.child(actions))
        .child(div().w(px(1.)).h(px(14.)).flex_none().bg(theme.hairline()))
        .child(
            div()
                .min_w(px(42.))
                .text_align(gpui::TextAlign::Right)
                .text_size(TextSize::Small.px(&theme))
                .font_weight(FontWeight::MEDIUM)
                .text_color(if additions > 0 {
                    theme.success
                } else {
                    theme.text_muted
                })
                .child(crate::ui::text::number(gpui::SharedString::from(format!("add-{label}")), format!("+{additions}"))),
        )
        .child(
            div()
                .min_w(px(36.))
                .text_align(gpui::TextAlign::Right)
                .text_size(TextSize::Small.px(&theme))
                .font_weight(FontWeight::MEDIUM)
                .text_color(if deletions > 0 {
                    theme.error
                } else {
                    theme.text_muted
                })
                .child(crate::ui::text::number(gpui::SharedString::from(format!("delete-{label}")), format!("-{deletions}"))),
        )
}

pub fn render_hunk_header(content: &str, theme: Theme, wrap: bool, single_file: bool) -> AnyElement {
    if single_file {
        return div()
            .w_full()
            .min_w_0()
            .min_h(theme.code_px(34.))
            .px(theme.ui_px(18.))
            .py(theme.code_px(6.))
            .font_family(theme::code_font_family())
            .text_size(theme.code_px(DIFF_TEXT_SIZE))
            .line_height(theme.code_px(22.))
            .text_color(theme.text_muted)
            .when(wrap, |row| row.whitespace_normal())
            .when(!wrap, |row| row.whitespace_nowrap())
            .child(content.to_string())
            .into_any_element();
    }
    let gutter_w = diff_gutter_width();
    div()
        .min_h(px(REVIEW_HUNK_HEIGHT))
        .w_full()
        .min_w_0()
        .flex()
        .font_family(theme::code_font_family())
        .text_size(theme.code_px(DIFF_TEXT_SIZE))
        .line_height(theme.code_px(16.))
        .text_color(theme.text_muted)
        .child(
            div()
                .w(px(gutter_w))
                .min_h(px(REVIEW_HUNK_HEIGHT))
                .flex_none()
                .border_r_1()
                .border_color(theme.hairline())
                .bg(theme.overlay),
        )
        .child(
            div()
                .min_w_0()
                .flex_1()
                .px(DynamicSpacing::Base12.px(&theme))
                .py(DynamicSpacing::Base04.px(&theme))
                .overflow_hidden()
                .when(wrap, |body| body.whitespace_normal())
                .when(!wrap, |body| body.whitespace_nowrap())
                .bg(theme.overlay)
                .child(content.to_string()),
        )
        .into_any_element()
}

/// A changed image's row, in place of "Binary file changed": the old and new
/// pictures side by side (one side for an added or deleted image), each
/// labelled Before / After over its pixel size and file size. A side too
/// large to load keeps its caption over a quiet note instead of a picture.
pub fn render_image_preview(
    preview: &crate::review_image::ImagePreview,
    theme: Theme,
) -> AnyElement {
    // Bespoke: a picture's box in a diff row. Tall enough to judge a change
    // at a glance, short enough that a list of images still scans; widths
    // follow each picture's aspect within these bounds.
    const BOX_H: f32 = 160.;
    const BOX_MIN_W: f32 = 64.;
    const BOX_MAX_W: f32 = 320.;
    let gutter_w = diff_gutter_width();
    let radius = crate::theme::tokens::Radius::Medium.px(&theme);
    let side = |label: String, side: &crate::review_image::ImageSide| {
        let width = side
            .dims
            .filter(|(_, h)| *h > 0)
            .map(|(w, h)| (BOX_H * w as f32 / h as f32).clamp(BOX_MIN_W, BOX_MAX_W))
            .unwrap_or(BOX_H);
        let picture = div()
            .w(px(width))
            .h(px(BOX_H))
            .flex_none()
            .rounded(radius)
            .overflow_hidden()
            .border_1()
            .border_color(theme.hairline())
            .bg(theme.surface_secondary)
            .flex()
            .items_center()
            .justify_center();
        let picture = match &side.picture {
            crate::review_image::Picture::Shown(image) => picture.child(
                gpui::img(gpui::ImageSource::Render(image.clone()))
                    .size_full()
                    .object_fit(gpui::ObjectFit::Contain),
            ),
            crate::review_image::Picture::Unreadable => picture,
            crate::review_image::Picture::TooLarge => picture.child(
                div()
                    .px(DynamicSpacing::Base08.px(&theme))
                    .text_size(TextSize::Small.px(&theme))
                    .text_color(theme.text_muted)
                    .text_align(gpui::TextAlign::Center)
                    .child(tr!("review.image_too_large")),
            ),
        };
        div()
            .flex_none()
            .flex()
            .flex_col()
            .gap(DynamicSpacing::Base04.px(&theme))
            .child(crate::ui::style::text::section_label(label, &theme))
            .child(picture)
            .child(
                div()
                    .font(crate::ui::style::text::num_font())
                    .text_size(TextSize::XSmall.px(&theme))
                    .text_color(theme.text_muted)
                    .child(side.caption()),
            )
    };
    div()
        .debug_selector(|| "review-image-preview".to_string())
        .w_full()
        .min_w_0()
        .flex()
        .child(div().w(px(gutter_w)).flex_none())
        .child(
            div()
                .min_w_0()
                .flex_1()
                .py(DynamicSpacing::Base08.px(&theme))
                .pr(px(10.))
                .flex()
                .flex_wrap()
                .gap(DynamicSpacing::Base16.px(&theme))
                .children(
                    preview
                        .old
                        .as_ref()
                        .map(|old| side(tr!("review.image_before"), old)),
                )
                .children(
                    preview
                        .new
                        .as_ref()
                        .map(|new| side(tr!("review.image_after"), new)),
                ),
        )
        .into_any_element()
}

pub fn render_meta(content: &str, theme: Theme, wrap: bool) -> AnyElement {
    let gutter_w = diff_gutter_width();
    div()
        .min_h(px(REVIEW_HUNK_HEIGHT))
        .w_full()
        .min_w_0()
        .flex()
        .font_family(theme::code_font_family())
        .text_size(theme.code_px(DIFF_TEXT_SIZE))
        .line_height(theme.code_px(16.))
        .text_color(theme.text_muted)
        .child(
            div()
                .w(px(gutter_w))
                .min_h(px(REVIEW_HUNK_HEIGHT))
                .flex_none(),
        )
        .child(
            div()
                .min_w_0()
                .flex_1()
                .py(DynamicSpacing::Base04.px(&theme))
                .pr(px(10.))
                .overflow_hidden()
                .when(wrap, |body| body.whitespace_normal())
                .when(!wrap, |body| body.whitespace_nowrap())
                .child(content.to_string()),
        )
        .into_any_element()
}

/// The gutter of one diff row. Shared so a surface that sizes its own
/// unwrapped rows can add the same chrome the painter does.
pub fn diff_gutter_width() -> f32 {
    (DIFF_TEXT_SIZE * 3. + 14.).round()
}

/// The advance of one monospace cell at the diff font, used to give
/// unwrapped rows a horizontal scroll range without shaping every line.
pub fn code_cell_width(window: &Window, theme: &Theme) -> Pixels {
    let font = mono_font();
    let size = theme.code_px(DIFF_TEXT_SIZE);
    let font_id = window.text_system().resolve_font(&font);
    window
        .text_system()
        .advance(font_id, size, 'M')
        .map(|advance| advance.width)
        .unwrap_or(px(DIFF_TEXT_SIZE * 0.6))
}

fn diff_row_height() -> f32 {
    (DIFF_TEXT_SIZE * 1.5).round()
}

/// Git's unified card keeps each revision in its own column, including
/// blank slots for lines that only exist on the other side of the patch.
pub fn render_code_row(line: &review::Line, theme: Theme, wrap: bool, paired: bool) -> AnyElement {
    let width = px(diff_gutter_width());
    let body = code_text(line, theme);
    let tone = tone_of(&line.kind);
    let row = if paired {
        let number = |n: Option<u32>| {
            div()
                .w(width)
                .pr(DynamicSpacing::Base08.px(&theme))
                .flex()
                .justify_end()
                .children(n.map(|n| n.to_string()))
        };
        let numbers = div()
            .flex()
            .child(number(line.old_line))
            .child(number(line.new_line));
        DiffRow::new(tone, numbers, body)
            .gutter(DiffGutter::Pair { width: width * 2. })
            .min_h(theme.code_px(22.))
            .edge(false)
    } else {
        let number = line.new_line.or(line.old_line).map(|n| n.to_string()).unwrap_or_default();
        DiffRow::new(tone, number, body)
            .gutter(DiffGutter::Number { width, divider: true })
            .min_h(px(diff_row_height()))
    };
    row.wrap(wrap)
        .render(&theme)
        .w_full()
        .font_family(theme::code_font_family())
        .text_size(theme.code_px(DIFF_TEXT_SIZE))
        .line_height(theme.code_px(if paired { 22. } else { 16. }))
        .into_any_element()
}

/// A review line's diff tone.
fn tone_of(kind: &LineKind) -> DiffTone {
    match kind {
        LineKind::Addition => DiffTone::Addition,
        LineKind::Deletion => DiffTone::Deletion,
        _ => DiffTone::Context,
    }
}

/// How unified rows map onto a side-by-side view.
#[derive(Default)]
pub struct SplitPairing {
    /// The opposite-side line a deletion or addition is paired with. Git
    /// writes each change block as a run of `-` lines then a run of `+`
    /// lines, so the nth deletion pairs with the nth addition.
    pub partner: Vec<Option<usize>>,
    /// A paired addition the deletion's row already draws, so its own row
    /// collapses to zero height instead of repeating the line.
    pub secondary: Vec<bool>,
}

impl SplitPairing {
    pub fn for_lines(lines: &[review::Line]) -> Self {
        let mut partner = vec![None; lines.len()];
        let mut secondary = vec![false; lines.len()];
        let mut index = 0;
        while index < lines.len() {
            if !matches!(lines[index].kind, LineKind::Deletion) {
                index += 1;
                continue;
            }
            let deletions = index;
            while index < lines.len() && matches!(lines[index].kind, LineKind::Deletion) {
                index += 1;
            }
            let additions = index;
            while index < lines.len() && matches!(lines[index].kind, LineKind::Addition) {
                index += 1;
            }
            let pairs = (additions - deletions).min(index - additions);
            for offset in 0..pairs {
                partner[deletions + offset] = Some(additions + offset);
                secondary[additions + offset] = true;
            }
        }
        Self { partner, secondary }
    }

    /// The row that draws line `index` side by side: its own, or that of the
    /// deletion it is paired with.
    pub fn drawn_at(&self, index: usize) -> usize {
        if !self.secondary.get(index).copied().unwrap_or(false) {
            return index;
        }
        (0..index)
            .rev()
            .find(|&row| self.partner[row] == Some(index))
            .unwrap_or(index)
    }
}

/// One side-by-side row: the old side's line in the left half, the new
/// side's in the right. `None` paints the filler the opposite side leaves.
/// A paired deletion/addition rides one row; context rides both halves.
pub fn render_split_row(
    left: Option<&review::Line>,
    right: Option<&review::Line>,
    theme: Theme,
    wrap: bool,
) -> AnyElement {
    let row_height = diff_row_height();
    div()
        .w_full()
        .min_w_0()
        .min_h(px(row_height))
        .flex()
        .font_family(theme::code_font_family())
        .text_size(theme.code_px(DIFF_TEXT_SIZE))
        .line_height(theme.code_px(16.))
        .child(split_half(left, true, theme, wrap, row_height))
        .child(div().w(px(1.)).flex_none().bg(theme.hairline()))
        .child(split_half(right, false, theme, wrap, row_height))
        .into_any_element()
}

fn split_half(
    line: Option<&review::Line>,
    old_side: bool,
    theme: Theme,
    wrap: bool,
    row_height: f32,
) -> AnyElement {
    let Some(line) = line else {
        return div()
            .flex_1()
            .min_w_0()
            .min_h(px(row_height))
            .bg(theme.overlay)
            .into_any_element();
    };
    let shown_line = if old_side {
        line.old_line
    } else {
        line.new_line
    };
    let number = shown_line.map(|n| n.to_string()).unwrap_or_default();
    // The split row draws the edge and the divider; a half is gutter + code.
    DiffRow::new(tone_of(&line.kind), number, code_text(line, theme))
        .gutter(DiffGutter::Number {
            width: px(diff_gutter_width()),
            divider: false,
        })
        .edge(false)
        .min_h(px(row_height))
        .wrap(wrap)
        .render(&theme)
        .flex_1()
        .into_any_element()
}

/// Build syntax-colored text for one diff line.
fn code_text(line: &review::Line, theme: Theme) -> StyledText {
    let base = theme.text_secondary;
    let font = mono_font();
    let mut runs: Vec<TextRun> = Vec::new();
    let mut offset = 0usize;
    for token in &line.tokens {
        let start = token.range.start.min(line.content.len());
        let end = token.range.end.min(line.content.len());
        if start > offset {
            runs.push(run(start - offset, base, &font));
        }
        if end > start {
            runs.push(run(end - start, theme.token_color(token.class), &font));
        }
        offset = offset.max(end);
    }
    if offset < line.content.len() {
        runs.push(run(line.content.len() - offset, base, &font));
    }
    if runs.is_empty() {
        runs.push(run(line.content.len(), base, &font));
    }
    StyledText::new(line.content.clone()).with_runs(runs)
}

fn run(len: usize, color: Hsla, font: &Font) -> TextRun {
    TextRun {
        len,
        font: font.clone(),
        color,
        background_color: None,
        underline: None,
        strikethrough: None,
    }
}

fn mono_font() -> Font {
    Font {
        family: theme::code_font_family(),
        features: FontFeatures::default(),
        fallbacks: None,
        weight: FontWeight::NORMAL,
        style: FontStyle::Normal,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(kind: LineKind, content: &str) -> review::Line {
        review::Line {
            file_index: 0,
            old_line: None,
            new_line: None,
            kind,
            content: content.into(),
            tokens: Vec::new(),
        }
    }

    /// A replacement block pairs each deletion with the addition that
    /// follows it; the addition's own row collapses so the line is drawn
    /// once.
    #[test]
    fn split_pairing_pairs_replacements_and_skips_the_second_row() {
        let lines = vec![
            line(LineKind::Context, "ctx"),
            line(LineKind::Deletion, "old a"),
            line(LineKind::Deletion, "old b"),
            line(LineKind::Addition, "new a"),
            line(LineKind::Addition, "new b"),
            line(LineKind::Context, "after"),
            line(LineKind::Addition, "pure add"),
        ];
        let pairing = SplitPairing::for_lines(&lines);
        assert_eq!(
            pairing.partner,
            vec![None, Some(3), Some(4), None, None, None, None]
        );
        assert_eq!(
            pairing.secondary,
            vec![false, false, false, true, true, false, false]
        );
        let drawn: Vec<usize> = (0..lines.len()).map(|ix| pairing.drawn_at(ix)).collect();
        assert_eq!(drawn, [0, 1, 2, 1, 2, 5, 6]);
    }

    /// An uneven block leaves the extra deletions unpaired — they render on
    /// the old side alone.
    #[test]
    fn split_pairing_leaves_an_unbalanced_block_unpaired() {
        let lines = vec![
            line(LineKind::Deletion, "one"),
            line(LineKind::Deletion, "two"),
            line(LineKind::Addition, "new"),
        ];
        let pairing = SplitPairing::for_lines(&lines);
        assert_eq!(pairing.partner, vec![Some(2), None, None]);
        assert_eq!(pairing.secondary, vec![false, false, true]);
    }
}
