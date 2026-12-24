//! Badges and pickers. A [`Badge`] reports a state and never acts; a
//! [`ChipButton`] is a trigger that opens a picker.
//!
//! Anything a user presses is a [`crate::ui::button::Button`] (or a picker), so
//! a decorative label can never be mistaken for a control. A badge takes one of
//! five tones. Content that carries meaning in its own hue (a run state, a
//! file's status) may pass that ink through [`Badge::tinted`].

use gpui::{
    div, prelude::FluentBuilder as _, AnyElement, App, FontWeight, Hsla, InteractiveElement, IntoElement, MouseButton,
    MouseDownEvent, MouseUpEvent, ParentElement, Pixels, Role, SharedString,
    StatefulInteractiveElement, Styled, Window,
};

use crate::motion::{Hover, Lift, LiftExt};
use crate::ui::a11y::{toggled, A11yExt};
use crate::theme::{
    tokens::{button, ButtonSize, DynamicSpacing, IconSize, Radius, RaisedExt, TextSize, LABEL_LINE_HEIGHT},
    Theme, Tone,
};
use crate::ui::button::button_frame;
use crate::ui::icon::{dropdown_chevron, icon};
use crate::ui::style::control::{TipExt, DISABLED_DIM};

/// The "Experimental" tag on a feature that is not stable yet (remote SSH
/// sessions): a badge in the warning tone. The word carries the
/// meaning; the tone only reinforces it.
pub(crate) fn experimental_badge(theme: &Theme) -> AnyElement {
    gpui::div()
        .flex_none()
        .debug_selector(|| "experimental-badge".to_string())
        .child(
            Badge::new(tr!("common.experimental"), Tone::Warning).render(theme),
        )
        .into_any_element()
}

/// The quiet "Experimental" tag for a dense list (the Work in picker's Remote
/// section label): muted XSmall text with no face (quiet chrome, D32), so a
/// list of places does not read as a list of warnings or a row of pills.
/// Settings, where the word explains a feature, keeps the warning-toned
/// [`experimental_badge`].
pub(crate) fn experimental_tag(theme: &Theme) -> AnyElement {
    gpui::div()
        .flex_none()
        .debug_selector(|| "experimental-tag".to_string())
        .text_size(TextSize::XSmall.px(theme))
        .text_color(theme.text_muted)
        .child(tr!("common.experimental"))
        .into_any_element()
}

/// The wash behind a badge whose ink is the caller's own.
const TINTED_WASH: f32 = 0.12;

/// A short label on something else, 18px tall: a state, a count, a source.
/// [`Self::bare`] drops the box for a status in a row, where the mark carries
/// the tone and the word stays in body ink.
pub(crate) struct Badge {
    label: AnyElement,
    tone: Tone,
    ink: Option<Hsla>,
    leading: Option<AnyElement>,
    bare: bool,
}

impl Badge {
    pub(crate) fn new(label: impl Into<SharedString>, tone: Tone) -> Self {
        Self::with_content(label.into().into_any_element(), tone)
    }

    /// A number whose digits roll as it changes.
    pub(crate) fn count(count: usize, tone: Tone) -> Self {
        Self::with_content(
            crate::ui::text::number("badge-count", count.to_string()).into_any_element(),
            tone,
        )
    }

    /// A badge in the content's own hue.
    pub(crate) fn tinted(label: impl Into<SharedString>, ink: Hsla) -> Self {
        Self {
            ink: Some(ink),
            ..Self::new(label, Tone::Neutral)
        }
    }

    fn with_content(label: AnyElement, tone: Tone) -> Self {
        Self {
            label,
            tone,
            ink: None,
            leading: None,
            bare: false,
        }
    }

    /// A mark before the label, sized `IconSize::Indicator` (`XSmall` when
    /// [`Self::bare`]).
    pub(crate) fn leading(mut self, leading: impl IntoElement) -> Self {
        self.leading = Some(leading.into_any_element());
        self
    }

    /// No box: a mark and a word on the row's own surface.
    pub(crate) fn bare(mut self) -> Self {
        self.bare = true;
        self
    }

    /// The finished badge, for a caller that adds an id, a selector or a tip.
    pub(crate) fn element(mut self, theme: &Theme) -> gpui::Div {
        let leading = self.leading.take();
        let label = std::mem::replace(&mut self.label, gpui::Empty.into_any_element());
        self.frame(theme).children(leading).child(label)
    }

    pub(crate) fn render(self, theme: &Theme) -> AnyElement {
        self.element(theme).into_any_element()
    }

    fn frame(&self, theme: &Theme) -> gpui::Div {
        let el = div()
            .flex_none()
            .flex()
            .items_center()
            .whitespace_nowrap()
            .text_size(TextSize::Small.px(theme))
            .line_height(gpui::relative(LABEL_LINE_HEIGHT));
        if self.bare {
            return el
                .gap(DynamicSpacing::Base06.px(theme))
                .text_color(theme.text_secondary);
        }
        let (ink, wash) = match self.ink {
            Some(ink) => (ink, ink.opacity(TINTED_WASH)),
            None => (theme.tone_ink(self.tone), theme.tone_wash(self.tone)),
        };
        el.h(ButtonSize::Compact.height(theme))
            .px(theme.ui_px(5.))
            .gap(DynamicSpacing::Base04.px(theme))
            .rounded(Radius::Compact.px(theme))
            .bg(wash)
            .font_weight(FontWeight::MEDIUM)
            .text_color(ink)
    }
}

/// Where a trigger sits, which decides its look.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ChipStyle {
    /// In a toolbar (the composer's access, workflow, model and thinking
    /// pickers): no face or edge at rest, a wash under the pointer and a
    /// deeper one while its list is open.
    Picker,
    /// In a form or a filter row: the control face and edge of a field, with
    /// the two-way chevron that says "one of a list".
    Select,
}

/// A trigger chip: an optional glyph, an optional label and a caret, opening
/// a picker. `open` is whether that picker is showing.
///
/// The chip owns its look in every state; the caller owns the label (localized),
/// the picker, and the handler, which [`ChipButton::on_mouse_up`] /
/// [`ChipButton::on_mouse_down`] attach.
pub(crate) struct ChipButton {
    id: SharedString,
    style: ChipStyle,
    size: ButtonSize,
    icon: Option<&'static str>,
    label: Option<SharedString>,
    label_max_w: Option<Pixels>,
    max_w: Option<Pixels>,
    open: bool,
    caret: bool,
    tip: Option<SharedString>,
    selector: Option<SharedString>,
    trailing: Option<AnyElement>,
    leading: Option<AnyElement>,
    disabled: bool,
    shrink: bool,
    mark: Option<ChipMark>,
    mono: bool,
    label_tip: Option<SharedString>,
    applied: bool,
    subdued: bool,
    placeholder: bool,
    min_w: Option<Pixels>,
}

/// What a chip that is not a trigger reports.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ChipMark {
    /// One choice among several (a radio): `true` is the one in force.
    Choice(bool),
    /// An independent on/off: `true` is on, and a check says so.
    Toggle(bool),
    /// An independent on/off whose own glyph says which: no check, no fill.
    Glyph(bool),
}

impl ChipMark {
    fn on(self) -> bool {
        matches!(self, Self::Choice(true) | Self::Toggle(true))
    }
}

impl ChipButton {
    pub(crate) fn new(id: impl Into<SharedString>, style: ChipStyle) -> Self {
        Self {
            id: id.into(),
            style,
            size: ButtonSize::Medium,
            icon: None,
            label: None,
            label_max_w: None,
            max_w: None,
            open: false,
            caret: true,
            tip: None,
            selector: None,
            trailing: None,
            leading: None,
            disabled: false,
            shrink: false,
            mark: None,
            mono: false,
            label_tip: None,
            applied: false,
            subdued: false,
            placeholder: false,
            min_w: None,
        }
    }

    /// Rest the label on muted ink: the qualifier half of a joined pair (the
    /// thinking level after the model name) reads as a modifier of its
    /// neighbour, not a second control. Open and lit still take primary ink.
    pub(crate) fn subdued(mut self) -> Self {
        self.subdued = true;
        self
    }

    /// Nothing is chosen yet: the label is a prompt ("Choose base") or the
    /// default the control follows, in a field's placeholder ink. It keeps that
    /// ink while open and under the pointer, until a choice replaces it.
    pub(crate) fn placeholder(mut self, placeholder: bool) -> Self {
        self.placeholder = placeholder;
        self
    }

    /// At least this wide, with the label at the start and the caret at the end,
    /// so a column of selects shares both edges.
    pub(crate) fn min_w(mut self, width: Pixels) -> Self {
        self.min_w = Some(width);
        self
    }

    /// The full value on hover over a truncated label — a folder path, a long
    /// branch — separate from the chip's own [`Self::tip`] naming the control.
    pub(crate) fn label_tip(mut self, tip: impl Into<SharedString>) -> Self {
        self.label_tip = Some(tip.into());
        self
    }

    /// Draw the label in the code face — a tool or command name is machine
    /// text, the register the transcript uses for an identifier.
    pub(crate) fn mono(mut self) -> Self {
        self.mono = true;
        self
    }

    /// Make the chip a **choice** — one of several, like a radio — instead of
    /// a trigger. The choice in force takes the selected fill and the control
    /// edge, held under the pointer so hovering never reads as
    /// deselecting it. No caret: a choice opens nothing.
    pub(crate) fn selected(mut self, selected: bool) -> Self {
        self.mark = Some(ChipMark::Choice(selected));
        self.caret = false;
        self
    }

    /// Make the chip an **on/off toggle**. On, it reads like a selected
    /// choice and carries a leading check, so the state never rests on the
    /// fill alone. No caret.
    pub(crate) fn checked(mut self, checked: bool) -> Self {
        self.mark = Some(ChipMark::Toggle(checked));
        self.caret = false;
        self
    }

    /// Make the chip an on/off toggle whose **glyph** carries the state: the
    /// caller swaps an outline for its filled form, as a favorite's star does.
    /// The shape differs, not the color alone. No caret, check or fill.
    pub(crate) fn glyph_toggle(mut self, on: bool) -> Self {
        self.mark = Some(ChipMark::Glyph(on));
        self.caret = false;
        self
    }

    /// Whether the chip shows the held "on" treatment (open trigger,
    /// selected choice or checked toggle).
    fn lit(&self) -> bool {
        self.open || self.applied || self.mark.is_some_and(ChipMark::on)
    }

    /// A trigger whose filter is **in force** (a label picked, a scope
    /// narrowed): primary ink, with the caret kept — it still opens its picker,
    /// and only `open` turns the caret. A select takes the control edge; a
    /// toolbar picker has no edge, so it holds the selected wash instead.
    pub(crate) fn applied(mut self, applied: bool) -> Self {
        self.applied = applied;
        self
    }

    pub(crate) fn size(mut self, size: ButtonSize) -> Self {
        self.size = size;
        self
    }

    /// A caller-built mark in place of [`Self::icon`] — a provider logo in
    /// its brand tint. Size it to `size.icon_size()`.
    pub(crate) fn leading(mut self, leading: impl IntoElement) -> Self {
        self.leading = Some(leading.into_any_element());
        self
    }

    /// The trigger cannot open now (a run is in flight): the same chip dimmed,
    /// with no hover and no handler. A disabled chip is
    /// never shown open.
    pub(crate) fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        if disabled {
            self.open = false;
        }
        self
    }

    /// Let the chip shrink inside its row (`min_w_0`, never wider than the
    /// row) so a truncating label gives way first.
    pub(crate) fn shrink(mut self) -> Self {
        self.shrink = true;
        self
    }

    /// Cap the whole chip; a truncating label gives way first. For a chip in
    /// a crowded row where its label may not push anything off — a long
    /// GitHub label beside the search field this one sits beside.
    pub(crate) fn max_w(mut self, width: Pixels) -> Self {
        self.max_w = Some(width);
        self
    }

    /// A glyph after the label, before the caret — a lock on a read-only mode.
    pub(crate) fn trailing(mut self, trailing: impl IntoElement) -> Self {
        self.trailing = Some(trailing.into_any_element());
        self
    }

    pub(crate) fn icon(mut self, path: &'static str) -> Self {
        self.icon = Some(path);
        self
    }

    pub(crate) fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = Some(label.into());
        self
    }

    /// Truncate the label past this width (a long model or folder name).
    pub(crate) fn label_max_w(mut self, width: Pixels) -> Self {
        self.label_max_w = Some(width);
        self
    }

    pub(crate) fn open(mut self, open: bool) -> Self {
        self.open = open && !self.disabled;
        self
    }

    /// Hide the caret — an icon-only chip whose tooltip names it.
    pub(crate) fn caret(mut self, caret: bool) -> Self {
        self.caret = caret;
        self
    }

    pub(crate) fn tip(mut self, tip: impl Into<SharedString>) -> Self {
        self.tip = Some(tip.into());
        self
    }

    /// A test hook (`debug_selector`); the label gets `<selector>-label`.
    pub(crate) fn selector(mut self, selector: impl Into<SharedString>) -> Self {
        self.selector = Some(selector.into());
        self
    }

    /// The label's ink at rest; every state above rest is primary, except a
    /// placeholder, which holds its own.
    fn rest_ink(&self, theme: &Theme) -> Hsla {
        if self.placeholder {
            theme.text_muted
        } else if self.lit() || self.style == ChipStyle::Select {
            theme.text_primary
        } else if self.subdued {
            theme.text_muted
        } else {
            theme.text_secondary
        }
    }

    /// The fill the chip holds at rest, `None` for a bare picker.
    fn rest_fill(&self, theme: &Theme) -> Option<Hsla> {
        let marked = self.mark.is_some_and(ChipMark::on);
        match self.style {
            _ if marked => Some(theme.selected_wash()),
            ChipStyle::Picker => (self.open || self.applied).then(|| theme.selected_wash()),
            ChipStyle::Select if self.open => Some(theme.control_pressed()),
            ChipStyle::Select => Some(theme.control()),
        }
    }

    fn frame(&self, theme: &Theme) -> gpui::Stateful<gpui::Div> {
        let marked = self.mark.is_some_and(ChipMark::on);
        let mut el = button_frame(div().id(self.id.clone()), theme, self.size)
            .text_color(self.rest_ink(theme));
        el = match self.style {
            ChipStyle::Picker => el
                .px(DynamicSpacing::Base08.px(theme).min(self.size.padding_x(theme)))
                .rounded(button::icon_radius(self.size).px(theme)),
            ChipStyle::Select => el
                .border_color(if marked || self.applied {
                    theme.border_control()
                } else {
                    theme.border_strong
                })
                .shadow(theme.control_shadow()),
        };
        if let Some(fill) = self.rest_fill(theme) {
            el = el.bg(fill);
        }
        el = if self.disabled {
            el.shadow_none().opacity(DISABLED_DIM).cursor_not_allowed()
        } else {
            el.cursor_pointer()
        };
        if self.shrink {
            el = el.min_w_0().max_w_full();
        }
        if let Some(max_w) = self.max_w {
            el = el.max_w(max_w);
        }
        if let Some(min_w) = self.min_w {
            el = el.min_w(min_w);
        }
        if let Some(selector) = self.selector.clone() {
            el = el.debug_selector(move || selector.to_string());
        }
        el = match (self.tip.clone(), self.label.clone()) {
            (Some(tip), Some(label)) => el.labelled_tip(label, tip),
            (Some(tip), None) => el.tip(tip),
            (None, _) => el,
        };
        el = match self.mark {
            Some(ChipMark::Choice(on)) => el.role(Role::RadioButton).aria_toggled(toggled(on)),
            Some(ChipMark::Toggle(on) | ChipMark::Glyph(on)) => el.role(Role::CheckBox).aria_toggled(toggled(on)),
            // A trigger says whether its menu is open.
            None => el.aria_expanded(self.open),
        };
        el.a11y_disabled(self.disabled)
    }

    fn content(self, el: gpui::Stateful<gpui::Div>, theme: &Theme) -> gpui::Stateful<gpui::Div> {
        let open = self.open;
        let check = (self.mark == Some(ChipMark::Toggle(true))).then(|| {
            icon(
                "icons/check.svg",
                self.size.icon_size().px(theme),
                theme.text_primary,
            )
            .into_any_element()
        });
        let picker = self.style == ChipStyle::Picker;
        let icon_ink = theme.text_secondary;
        let caret_ink = if picker { theme.text_muted } else { theme.text_secondary };
        let spread = self.min_w.is_some();
        let caret_id = SharedString::from(format!("{}-caret-turn", self.id));
        let leading = self.leading.or_else(|| {
            self.icon.map(|path| {
                icon(path, self.size.icon_size().px(theme), icon_ink).into_any_element()
            })
        });
        el.children(check)
            .children(leading)
            .children(self.label.map(|label| {
                // A chip is one line. Without this a CJK label, which may
                // break between any two characters, has a one-glyph
                // min-content width and folds when its row is tight.
                let mut text = div()
                    .whitespace_nowrap()
                    .when(spread, |text| text.flex_grow_1());
                if self.mono {
                    text = text
                        .font_family(crate::theme::code_font_family())
                        .text_size(theme.code_px(11.));
                }
                if let Some(selector) = self.selector.clone() {
                    text = text.debug_selector(move || format!("{selector}-label"));
                }
                let text = match self.label_max_w {
                    Some(width) => text.min_w_0().max_w(width).truncate(),
                    None if self.shrink || self.max_w.is_some() => text.min_w_0().truncate(),
                    None => text,
                };
                match self.label_tip {
                    Some(tip) => text
                        .id(SharedString::from(format!("{}-label", self.id)))
                        .tip(tip)
                        .child(label)
                        .into_any_element(),
                    None => text.child(label).into_any_element(),
                }
            }))
            .children(self.trailing)
            .children(self.caret.then(|| {
                if picker {
                    dropdown_chevron(caret_id, open, IconSize::XSmall.px(theme), caret_ink, theme)
                } else {
                    icon(
                        "icons/chevrons-up-down.svg",
                        IconSize::XSmall.px(theme),
                        caret_ink,
                    )
                    .into_any_element()
                }
            }))
    }

    fn finish(self, el: gpui::Stateful<gpui::Div>, theme: &Theme) -> AnyElement {
        let name = self.id.clone();
        let rest = self.rest_fill(theme);
        let hover = if self.disabled {
            Hover::none()
        } else if self.open
            || self.mark.is_some_and(ChipMark::on)
            || (self.applied && self.style == ChipStyle::Picker)
        {
            // An open trigger, a selected choice, a checked toggle or a
            // toolbar filter in force holds its fill under the pointer.
            Hover::over(rest, rest.unwrap_or_else(|| theme.selected_wash()))
        } else {
            let over = match self.style {
                ChipStyle::Picker => theme.hover_wash(),
                ChipStyle::Select => theme.control_hover(),
            };
            Hover::over(rest, over).with_ink(
                self.rest_ink(theme),
                if self.placeholder { theme.text_muted } else { theme.text_primary },
            )
        };
        let el = self.content(el, theme);
        crate::motion::hover(el, name, theme, hover)
    }

    pub(crate) fn on_mouse_up(
        self,
        theme: &Theme,
        handler: impl Fn(&MouseUpEvent, &mut Window, &mut App) + 'static,
    ) -> AnyElement {
        let el = self.frame(theme);
        let el = if self.disabled {
            el
        } else {
            el.on_mouse_up(MouseButton::Left, handler)
        };
        self.finish(el, theme)
    }

    /// The chip with no handler — a disabled or placeholder trigger.
    pub(crate) fn render(self, theme: &Theme) -> AnyElement {
        let el = self.frame(theme);
        self.finish(el, theme)
    }

    pub(crate) fn on_click(
        self,
        theme: &Theme,
        handler: impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static,
    ) -> AnyElement {
        let el = self.frame(theme);
        let el = if self.disabled {
            el
        } else {
            gpui::StatefulInteractiveElement::on_click(el, handler)
        };
        self.finish(el, theme)
    }

    pub(crate) fn on_mouse_down(
        self,
        theme: &Theme,
        handler: impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static,
    ) -> AnyElement {
        let el = self.frame(theme);
        let el = if self.disabled {
            el
        } else {
            el.on_mouse_down(MouseButton::Left, handler)
        };
        self.finish(el, theme)
    }
}

type RemoveHandler = Box<dyn Fn(&MouseUpEvent, &mut Window, &mut App)>;
type OpenHandler = Box<dyn Fn(&gpui::ClickEvent, &mut Window, &mut App)>;

/// A file attached to something being composed — a prompt's attachment, a bug
/// report's screenshot: a thumbnail or glyph, the truncated name (its full
/// value in the tooltip), optional metadata (a size), and a nested remove
/// button.
///
/// **Only the remove button removes.** A chip large enough to read the name is
/// large enough to hit by accident, so the body never deletes; with
/// [`Self::on_open`] it previews instead.
pub(crate) struct FileChip {
    id: gpui::ElementId,
    visual: AnyElement,
    name: SharedString,
    name_tip: Option<SharedString>,
    /// Replaces the plain name: a caller that needs the path as selectable
    /// text (a sent message's file) passes its own element here.
    name_element: Option<AnyElement>,
    meta: Option<SharedString>,
    selector: Option<SharedString>,
    max_name_w: Pixels,
    face: Option<Hsla>,
    remove_tip: SharedString,
    remove: Option<RemoveHandler>,
    open: Option<OpenHandler>,
}

impl FileChip {
    pub(crate) fn new(
        id: impl Into<gpui::ElementId>,
        visual: impl IntoElement,
        name: impl Into<SharedString>,
    ) -> Self {
        Self {
            id: id.into(),
            visual: visual.into_any_element(),
            name: name.into(),
            name_tip: None,
            name_element: None,
            meta: None,
            selector: None,
            max_name_w: gpui::px(180.),
            face: None,
            remove_tip: SharedString::default(),
            remove: None,
            open: None,
        }
    }

    /// The full name (or path) on hover over the truncated label.
    pub(crate) fn name_tip(mut self, tip: impl Into<SharedString>) -> Self {
        self.name_tip = Some(tip.into());
        self
    }

    /// Paint `element` in the name slot instead of the plain name. It is
    /// clipped at the name width, not ellipsized, so selection offsets keep
    /// matching the full text it carries.
    pub(crate) fn name_element(mut self, element: impl IntoElement) -> Self {
        self.name_element = Some(element.into_any_element());
        self
    }

    /// The chip's face, when it sits somewhere `surface_elevated` alone would
    /// not read (a glass bubble passes its `card_fill`).
    pub(crate) fn face(mut self, fill: Hsla) -> Self {
        self.face = Some(fill);
        self
    }

    pub(crate) fn meta(mut self, meta: impl Into<SharedString>) -> Self {
        self.meta = Some(meta.into());
        self
    }

    /// A test hook; the remove button gets `remove-<selector>`.
    pub(crate) fn selector(mut self, selector: impl Into<SharedString>) -> Self {
        self.selector = Some(selector.into());
        self
    }

    pub(crate) fn max_name_width(mut self, width: Pixels) -> Self {
        self.max_name_w = width;
        self
    }

    /// The nested remove button: its localized tooltip and handler.
    pub(crate) fn on_remove(
        mut self,
        tip: impl Into<SharedString>,
        handler: impl Fn(&MouseUpEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.remove_tip = tip.into();
        self.remove = Some(Box::new(handler));
        self
    }

    /// Clicking the chip's body previews the file.
    pub(crate) fn on_open(
        mut self,
        handler: impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.open = Some(Box::new(handler));
        self
    }

    pub(crate) fn render(self, theme: &Theme) -> AnyElement {
        use crate::ui::button::IconButton;
        let remove_id = format!(
            "remove-{}",
            self.selector.clone().unwrap_or_else(|| format!("{}", self.id).into())
        );
        // A chip that neither opens nor removes is a read-out: it answers no
        // hover, so it never promises an action it does not have.
        let interactive = self.remove.is_some() || self.open.is_some();
        let chip = button_frame(div().id(self.id), theme, ButtonSize::Medium)
            .border_1()
            .border_color(theme.hairline())
            .raised(
                self.face
                    .unwrap_or_else(|| theme.control_face(theme.surface_elevated)),
                theme,
            );
        let mut chip = chip.lift(theme, Lift::edge(theme).only_if(interactive));
        if let Some(selector) = self.selector.clone() {
            chip = chip.debug_selector(move || selector.to_string());
        }
        let mut name = div()
            .id(SharedString::from(format!("{remove_id}-name")))
            .min_w_0()
            .max_w(self.max_name_w)
            .text_color(theme.text_secondary);
        if let Some(selector) = self.selector.clone() {
            name = name.debug_selector(move || format!("{selector}-name"));
        }
        name = match self.name_element {
            Some(_) => name.overflow_hidden().whitespace_nowrap(),
            None => name.truncate(),
        };
        if let Some(tip) = self.name_tip {
            name = name.tip(tip);
        }
        let label = match self.name_element {
            Some(element) => element,
            None => self.name.into_any_element(),
        };
        let chip = chip
            .child(self.visual)
            .child(name.child(label))
            .children(self.meta.map(|meta| {
                div()
                    .flex_none()
                    .text_size(TextSize::XSmall.px(theme))
                    .text_color(theme.text_muted)
                    .child(meta)
            }))
            .children(self.remove.map(|remove| {
                let selector = remove_id.clone();
                IconButton::glyph(
                    gpui::ElementId::Name(remove_id.clone().into()),
                    icon("icons/x.svg", IconSize::XSmall.px(theme), theme.text_muted),
                )
                .size(ButtonSize::Compact)
                .tip(self.remove_tip.clone())
                .on_mouse_up(theme, move |event, window, cx| {
                    // Nested in the chip: the chip's own open must not fire.
                    cx.stop_propagation();
                    remove(event, window, cx);
                })
                .debug_selector(move || selector.clone())
            }));
        match self.open {
            Some(open) => gpui::StatefulInteractiveElement::on_click(
                chip.cursor_pointer(),
                move |event, window, cx| open(event, window, cx),
            )
            .into_any_element(),
            None => chip.into_any_element(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::ThemeId;

    fn fill_and_edge(chip: ChipButton, theme: &Theme) -> (Option<gpui::Fill>, Option<gpui::Hsla>) {
        let mut el = chip.frame(theme);
        let style = el.style();
        (style.background.clone(), style.border_color)
    }

    fn select() -> ChipButton {
        ChipButton::new("c", ChipStyle::Select)
    }

    #[test]
    fn open_selected_checked_and_applied_each_take_their_role() {
        for id in ThemeId::ALL {
            let theme = Theme::for_id(id);
            let rest = fill_and_edge(select(), &theme);
            assert_eq!(rest, (Some(theme.control().into()), Some(theme.border_strong)), "{id:?}");
            assert_eq!(
                fill_and_edge(select().open(true), &theme),
                (Some(theme.control_pressed().into()), Some(theme.border_strong)),
                "{id:?}"
            );
            assert_eq!(
                fill_and_edge(select().applied(true), &theme),
                (Some(theme.control().into()), Some(theme.border_control())),
                "{id:?}"
            );
            for on in [select().selected(true), select().checked(true)] {
                assert_eq!(
                    fill_and_edge(on, &theme),
                    (Some(theme.surface_selected.into()), Some(theme.border_control())),
                    "{id:?}"
                );
            }
            for off in [select().selected(false), select().checked(false)] {
                assert_eq!(fill_and_edge(off, &theme), rest, "{id:?}");
            }
        }
    }

    /// An unset select reads like an empty field, open or not; a chosen value
    /// takes body ink.
    #[test]
    fn an_unset_select_wears_placeholder_ink() {
        for id in ThemeId::ALL {
            let theme = Theme::for_id(id);
            assert_eq!(select().rest_ink(&theme), theme.text_primary, "{id:?}");
            for unset in [select().placeholder(true), select().placeholder(true).open(true)] {
                assert_eq!(unset.rest_ink(&theme), theme.text_muted, "{id:?}");
            }
        }
    }

    /// A toolbar filter in force keeps its wash and says nothing about its
    /// menu: the caret and the expanded state follow `open` alone.
    #[test]
    fn an_applied_picker_is_washed_but_not_open() {
        for id in ThemeId::ALL {
            let theme = Theme::for_id(id);
            let picker = || ChipButton::new("c", ChipStyle::Picker);
            assert_eq!(picker().rest_fill(&theme), None, "{id:?}");
            let applied = picker().applied(true);
            assert_eq!(applied.rest_fill(&theme), Some(theme.selected_wash()), "{id:?}");
            assert_eq!(applied.rest_ink(&theme), theme.text_primary, "{id:?}");
            assert!(applied.caret && !applied.open);
        }
    }

    #[test]
    fn choices_and_toggles_open_nothing() {
        assert!(select().caret);
        assert!(select().applied(true).caret);
        assert!(!select().selected(true).caret);
        assert!(!select().checked(false).caret);
        assert!(select().checked(true).lit());
        assert!(select().applied(true).lit());
        assert!(!select().checked(false).lit());
    }

    /// Disabling a chip only dims it: no fill or edge appears, and its size
    /// does not move. The composer's model and thinking pickers sit flush as
    /// one setting and must not split into two boxes while a run is in flight.
    #[test]
    fn a_disabled_chip_is_never_open_and_only_dims() {
        for id in ThemeId::ALL {
            let theme = Theme::for_id(id);
            for style in [ChipStyle::Picker, ChipStyle::Select] {
                let chip = ChipButton::new("c", style).disabled(true).open(true);
                assert!(!chip.open, "{id:?}");
                let mut off = chip.frame(&theme);
                let mut rest = ChipButton::new("r", style).frame(&theme);
                let (off, rest) = (off.style(), rest.style());
                assert_eq!(off.background, rest.background, "{id:?} {style:?}");
                assert_eq!(off.border_color, rest.border_color, "{id:?} {style:?}");
                assert_eq!(off.border_widths, rest.border_widths, "{id:?} {style:?}");
                assert_eq!(off.padding, rest.padding, "{id:?} {style:?}");
                assert_eq!(off.opacity, Some(DISABLED_DIM), "{id:?} {style:?}");
            }
        }
    }

    #[test]
    fn a_badge_tints_its_box_and_a_bare_one_has_none() {
        for id in ThemeId::ALL {
            let theme = Theme::for_id(id);
            for tone in [Tone::Neutral, Tone::Accent, Tone::Success, Tone::Warning, Tone::Error] {
                let mut boxed = Badge::new("Merged", tone).frame(&theme);
                let mut bare = Badge::new("Merged", tone).bare().frame(&theme);
                let (boxed, bare) = (boxed.style(), bare.style());
                assert_eq!(boxed.background, Some(theme.tone_wash(tone).into()), "{id:?}");
                assert_eq!(boxed.text.color, Some(theme.tone_ink(tone)), "{id:?}");
                assert!(bare.background.is_none(), "{id:?}");
                assert!(bare.size.height.is_none(), "{id:?}");
            }
        }
    }
}
