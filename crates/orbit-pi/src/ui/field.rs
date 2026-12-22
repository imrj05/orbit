//! Shared input fields: the frame, a [`TextField`] around a `ComposerInput`,
//! the picker search head, and a [`FormRow`] that labels a control.
//!
//! The input itself stays the `ComposerInput` entity (IME, selection,
//! placeholders resolved at paint through `with_placeholder_key`); these own
//! only what surrounds it.

use crate::theme::{
    tokens::{input, picker, DynamicSpacing, FrameExt, TextSize, FRAME_WIDTH},
    Theme, Tone,
};
use crate::ui::icon::icon;
use gpui::{
    canvas, div, px, AnyElement, Entity, Focusable, FontWeight, Hsla, IntoElement, ParentElement,
    Pixels, Render, SharedString, Styled,
};

/// A text field's box: 32px tall, the control face with its edge and contact
/// shadow, [`input::RADIUS`], and Default-size text, which the `ComposerInput`
/// inside inherits. Callers give the input a `flex_1` wrapper when an icon
/// shares the row, and add [`focus_edge`] so the box shows it has the keyboard.
pub(crate) fn input_field_frame<E: Styled>(el: E, theme: &Theme) -> E {
    el.relative()
        .bg(field_face(theme))
        .min_h(input::min_height(theme))
        .px(input::padding_x(theme))
        .py(input::padding_y(theme))
        .flex()
        .items_center()
        .gap(input::gap(theme))
        .rounded(input::RADIUS.px(theme))
        .frame_half(theme.border_strong)
        .shadow(theme.control_shadow())
        .text_size(TextSize::Default.px(theme))
}

/// A field is a faint well on glass, so it never sits on frost as a solid
/// hole. The Orbit pair lifts it like any control; the other palettes keep the
/// recessed canvas they were tuned with.
fn field_face(theme: &Theme) -> Hsla {
    if theme.controls_on_glass() || !theme.has_ink_states() {
        theme.control_inset(theme.background)
    } else {
        theme.control()
    }
}

/// The edge a field takes while `input` has the keyboard: the focus colour on
/// the box and a soft ring around it. It is painted over the box after layout,
/// so gaining focus moves nothing. Put it in an [`input_field_frame`].
pub(crate) fn focus_edge<T: Focusable>(input: &Entity<T>, theme: &Theme) -> impl IntoElement {
    let input = input.clone();
    let (line, ring) = (theme.focus_ring, theme.focus_ring.opacity(0.24));
    let radius = input::RADIUS.px(theme);
    canvas(
        |_, _, _| {},
        move |bounds, _, window, cx| {
            if !input.focus_handle(cx).is_focused(window) {
                return;
            }
            let edge = |grow: f32, width: f32, color| {
                let grow = px(grow);
                gpui::quad(
                    bounds.dilate(grow),
                    radius + grow,
                    gpui::transparent_black(),
                    px(width),
                    color,
                    gpui::BorderStyle::Solid,
                )
            };
            window.paint_quad(edge(3., 3., ring));
            window.paint_quad(edge(0., 1., line));
        },
    )
    // Out to the box's own edge: an absolute child starts inside the border.
    .absolute()
    .inset(-FRAME_WIDTH)
}

/// A field's label: always visible above its box, in medium primary ink.
pub(crate) fn input_label(label: impl Into<SharedString>, theme: &Theme) -> gpui::Div {
    div()
        .text_size(input::LABEL.px(theme))
        .font_weight(FontWeight::MEDIUM)
        .text_color(theme.text_primary)
        .child(label.into())
}

/// A picker's search row: 36px tall, `px_2p5`, and Default-size input text.
/// No rule below it (quiet chrome, D32): the list or the section label under
/// it already starts a new block. Put the `ComposerInput` in a
/// `flex_1` child; a leading search icon takes `IconSize::Medium`.
pub(crate) fn picker_search_frame<E: Styled>(el: E, theme: &Theme) -> E {
    el.flex_none()
        .h(picker::search_height(theme))
        .px(picker::search_padding_x(theme))
        .flex()
        .items_center()
        .gap(input::gap(theme))
        .overflow_hidden()
        .text_size(TextSize::Default.px(theme))
}

/// The search field every picker, menu and filter shares: the picker head
/// ([`picker_search_frame`]), a muted search glass, and `input` (a
/// `ComposerInput` entity, whose placeholder resolves at paint through
/// `with_placeholder_key`) filling the rest of the row. Callers add a test
/// selector, a width or an ink.
pub(crate) fn search_field(input: impl IntoElement, theme: &Theme) -> gpui::Div {
    picker_search_frame(div(), theme)
        .child(icon(
            "icons/search.svg",
            input::ICON.px(theme),
            theme.text_muted,
        ))
        .child(div().flex_1().min_w_0().child(input))
}

/// A page's own search field: the same glass and input in a field's frame,
/// where [`search_field`] heads a menu or a rail and needs none.
pub(crate) fn page_search_field<T: Render + Focusable>(
    input: Entity<T>,
    theme: &Theme,
) -> gpui::Div {
    input_field_frame(div(), theme)
        .child(focus_edge(&input, theme))
        .child(icon(
            "icons/search.svg",
            input::ICON.px(theme),
            theme.text_muted,
        ))
        .child(div().flex_1().min_w_0().child(input))
}

/// Builds a field's [`focus_edge`] once the theme is known.
type EdgeBuilder = Box<dyn FnOnce(&Theme) -> AnyElement>;

/// A text field: [`input_field_frame`] at full width with the input filling
/// the row and the box following its focus.
///
/// ```ignore
/// TextField::new(self.name_input.clone()).render(&theme)
/// TextField::new(body_input).multiline(px(96.)).render(&theme)
/// ```
pub(crate) struct TextField {
    input: AnyElement,
    edge: Option<EdgeBuilder>,
    min_h: Option<Pixels>,
    invalid: bool,
}

impl TextField {
    pub(crate) fn new<T: Render + Focusable>(input: Entity<T>) -> Self {
        let focused = input.clone();
        Self {
            edge: Some(Box::new(move |theme| {
                focus_edge(&focused, theme).into_any_element()
            })),
            ..Self::holding(input)
        }
    }

    fn holding(input: impl IntoElement) -> Self {
        Self {
            input: input.into_any_element(),
            edge: None,
            min_h: None,
            invalid: false,
        }
    }

    /// A multi-line field at least `min_h` tall (never below the one-line
    /// height). Its input column stretches to the whole box, so a click
    /// anywhere in the field lands in the text, not only on its first line.
    pub(crate) fn multiline(mut self, min_h: Pixels) -> Self {
        self.min_h = Some(min_h);
        self
    }

    /// The value was turned down: an error edge. Say what to fix in the line
    /// under the field; the edge alone never carries it.
    pub(crate) fn invalid(mut self, invalid: bool) -> Self {
        self.invalid = invalid;
        self
    }

    pub(crate) fn render(self, theme: &Theme) -> gpui::Div {
        let mut frame = input_field_frame(div(), theme).w_full().min_w_0();
        if self.invalid {
            frame = frame.border_color(theme.tone_border(Tone::Error));
        }
        let frame = frame.children(self.edge.map(|edge| edge(theme)));
        match self.min_h {
            None => frame.child(div().flex_1().min_w_0().child(self.input)),
            Some(min_h) => {
                // `input_field_frame` centres a one-line input; GPUI has no
                // `items_stretch`, so set the alignment directly.
                let mut frame = frame
                    .min_h(min_h.max(input::min_height(theme)))
                    .py(DynamicSpacing::Base08.px(theme));
                frame.style().align_items = Some(gpui::AlignItems::Stretch);
                frame.child(div().flex_1().min_w_0().flex().flex_col().child(self.input))
            }
        }
    }
}

/// A labelled form control: the label with an
/// optional action at its right edge and an optional hint under it, then the
/// control, then an optional help line. Padding is the caller's: a form row
/// sits in a dialog body, a settings card or a page.
///
/// ```ignore
/// FormRow::new(tr!("worktree.field.name"), TextField::new(input).render(&theme))
///     .hint(tr!("worktree.field.name_hint"))
///     .render(&theme)
/// ```
pub(crate) struct FormRow {
    label: SharedString,
    hint: Option<SharedString>,
    action: Option<AnyElement>,
    control: AnyElement,
    help: Option<AnyElement>,
}

impl FormRow {
    pub(crate) fn new(label: impl Into<SharedString>, control: impl IntoElement) -> Self {
        Self {
            label: label.into(),
            hint: None,
            action: None,
            control: control.into_any_element(),
            help: None,
        }
    }

    /// A quiet line under the label: what the field is for.
    pub(crate) fn hint(mut self, hint: impl Into<SharedString>) -> Self {
        self.hint = Some(hint.into());
        self
    }

    /// A control at the label row's right edge (a "Generate" button).
    pub(crate) fn action(mut self, action: impl IntoElement) -> Self {
        self.action = Some(action.into_any_element());
        self
    }

    /// A line under the control — validation, a count, a resolved value. The
    /// caller builds it, because its ink can carry state (a warning).
    pub(crate) fn help(mut self, help: impl IntoElement) -> Self {
        self.help = Some(help.into_any_element());
        self
    }

    pub(crate) fn render(self, theme: &Theme) -> gpui::Div {
        let head = form_label_with(self.label, self.hint, self.action, theme);
        div()
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(input::label_gap(theme))
            .child(head)
            .child(self.control)
            .children(self.help)
    }
}

/// A form row's head on its own — the label and an optional hint — for a
/// control group that is not a single field (a row of choice chips).
pub(crate) fn form_label(
    label: impl Into<SharedString>,
    hint: Option<SharedString>,
    theme: &Theme,
) -> gpui::Div {
    form_label_with(label.into(), hint, None, theme)
}

fn form_label_with(
    label: SharedString,
    hint: Option<SharedString>,
    action: Option<AnyElement>,
    theme: &Theme,
) -> gpui::Div {
    let label = input_label(label, theme);
    let label = match action {
        Some(action) => div()
            .w_full()
            .flex()
            .items_center()
            .justify_between()
            .gap(DynamicSpacing::Base08.px(theme))
            .child(label)
            .child(action),
        None => label,
    };
    div()
        .flex()
        .flex_col()
        .gap(DynamicSpacing::Base02.px(theme))
        .child(label)
        .children(hint.map(|hint| {
            div()
                .text_size(TextSize::Small.px(theme))
                .text_color(theme.text_muted)
                .child(hint)
        }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::ThemeId;

    #[test]
    fn a_multiline_field_stretches_its_input_and_never_shrinks_below_one_line() {
        let theme = Theme::for_id(ThemeId::ALL[0]);
        let mut one_line = TextField::holding(div()).render(&theme);
        let mut tall = TextField::holding(div())
            .multiline(gpui::px(1.))
            .render(&theme);
        let (one_line, tall) = (one_line.style(), tall.style());
        assert_eq!(tall.align_items, Some(gpui::AlignItems::Stretch));
        assert_ne!(one_line.align_items, Some(gpui::AlignItems::Stretch));
        assert_eq!(
            tall.min_size.height, one_line.min_size.height,
            "floor is one line"
        );
        assert_eq!(one_line.background, Some(field_face(&theme).into()));
    }

    /// The shared frame owns the field's face, so a field built on it is a
    /// glass well on glass and the palette's `background` everywhere else —
    /// and no surface paints that face again as an opaque slab.
    #[test]
    fn the_field_frame_is_a_glass_well_on_glass() {
        use crate::theme::SurfaceTreatment;
        let base = Theme::dark();
        let glass = base.with_wallpaper(SurfaceTreatment {
            active: true,
            ..SurfaceTreatment::OPAQUE
        });
        for theme in [base, glass] {
            let mut field = input_field_frame(div(), &theme);
            assert_eq!(
                field.style().background,
                Some(field_face(&theme).into())
            );
        }
        assert!(field_face(&glass).a < 0.5);
        for id in ThemeId::ALL {
            let theme = Theme::for_id(id);
            let face = theme.surface_elevated.blend(field_face(&theme));
            let ratio = crate::theme::appearance::contrast(theme.text_muted, face);
            assert!(ratio >= 4.5, "{id:?} placeholder: {ratio:.2}");
        }
        for (name, source) in [
            ("settings", include_str!("../app/settings.rs")),
            ("mcp", include_str!("../app/mcp_ui.rs")),
            ("view", include_str!("../app/view.rs")),
            ("session", include_str!("../app/session.rs")),
        ] {
            for (ix, _) in source.match_indices("input_field_frame(div(), &theme)") {
                let window = &source[ix..(ix + 900).min(source.len())];
                assert!(
                    !window.contains(".bg(theme.background)"),
                    "{name} repaints a field's face opaque"
                );
            }
        }
    }
}
