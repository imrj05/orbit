//! Buttons: the one place a button's variant is decided.
//!
//! Two tiers live here (docs/plans/ui-component-layer.md §3.2):
//!
//! - **Frames and recipes** (`button_frame`, `icon_button_frame`,
//!   `quiet_icon_button`, …) — zero-cost seams that
//!   return `Self` for call sites that own their whole tree.
//! - **[`Button`]** — the labeled action. It owns the variant → treatment map
//!   (fill, hairline, ink, hover, press), the leading glyph, the loading
//!   spinner and the disabled state, and it attaches the caller's handler only
//!   while the button can act. Surfaces keep the label (`tr!` at the call
//!   site) and what the click does.

use gpui::{
    div, relative, AnyElement, ClickEvent, Div, ElementId, FontWeight, Hsla, InteractiveElement,
    IntoElement, MouseButton, MouseDownEvent, MouseUpEvent, ParentElement, Role, SharedString, Stateful,
    StatefulInteractiveElement, Styled, Window,
};

use crate::motion::{Lift, LiftExt, Lifted};
use crate::motion::interactive::Press;
use crate::motion::{Hover, Hovered};
use crate::theme::{
    tokens::{button, ButtonSize, FrameExt, TextSize},
    Theme, Tone,
};
use crate::ui::a11y::{toggled, A11yExt};
use crate::ui::feedback::{refresh_glyph, spinner, REFRESH_ICON};
use crate::ui::icon::{icon, BUTTON_GROUP};
use crate::ui::style::control::{
    ControlExt, PressedRamp, TipExt, DISABLED_DIM, PRESS_DIM,
};

/// How strongly a button's own icon draws beside its label.
const BUTTON_ICON_STRENGTH: f32 = 0.8;

/// What a [`Button`] means. Each variant is one treatment, defined once in
/// [`variant_treatment`]; a surface picks a meaning, never a colour.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ButtonVariant {
    /// The one filled action of a group.
    Primary,
    /// The alternative beside a primary, and any action that needs an edge to
    /// be found: a faint face, a hairline and primary ink.
    Secondary,
    /// A lighter alternative with a wash and no edge. It also suits a control
    /// floating on glass, where the wash is translucent.
    Tertiary,
    /// No fill and no edge; the wash appears under the pointer only.
    Ghost,
    /// The confirming action of an irreversible step (Delete, in the
    /// confirmation that asked): solid red. The entry that opens the
    /// confirmation stays [`Self::QuietDestructive`].
    Destructive,
    /// A destructive action that is quiet at rest: secondary chrome with error
    /// ink, warming to the error wash under the pointer.
    QuietDestructive,
}

impl ButtonVariant {
    #[cfg(test)]
    const ALL: [Self; 6] = [
        Self::Primary,
        Self::Secondary,
        Self::Tertiary,
        Self::Ghost,
        Self::Destructive,
        Self::QuietDestructive,
    ];

    /// The ink a glyph inside this variant takes at rest, so a caller's own
    /// leading icon matches the label.
    pub(crate) fn ink(self, theme: &Theme) -> Hsla {
        match self {
            Self::Primary => theme.primary_foreground(),
            Self::Secondary | Self::Tertiary | Self::Ghost => theme.text_primary,
            Self::Destructive => theme.danger_fg(),
            Self::QuietDestructive => theme.error,
        }
    }

    /// The variant's hover: both ends of everything that changes under the
    /// pointer, so the whole treatment moves on one clock.
    pub(crate) fn fade(self, theme: &Theme) -> Hover {
        match self {
            Self::Primary => Hover::fill(theme.primary(), theme.action_hover),
            Self::Secondary => Hover::fill(theme.control(), theme.control_hover()),
            Self::Tertiary => Hover::fill(theme.hover_wash(), theme.selected_wash()),
            Self::Ghost => Hover::wash(theme),
            Self::Destructive => Hover::fill(theme.danger(), theme.danger_hover()),
            Self::QuietDestructive => {
                Hover::fill(theme.control(), theme.tone_wash(Tone::Error))
                    .with_edge(theme.border_strong, theme.tone_border(Tone::Error))
            }
        }
    }

    /// The fill the pointer holds down, or a dim where the hover already is
    /// the variant's deepest step.
    fn press(self, theme: &Theme) -> Press {
        match self {
            Self::Primary => Press::Fill(PressedRamp::Action.fill(theme)),
            Self::Secondary => Press::Fill(theme.control_pressed()),
            Self::Tertiary => Press::Fill(theme.pressed_wash()),
            Self::Ghost => Press::Fill(theme.selected_wash()),
            Self::Destructive => Press::Fill(theme.danger_pressed()),
            Self::QuietDestructive => Press::Dim(PRESS_DIM),
        }
    }
}

/// The variant's rest treatment; its hover is [`ButtonVariant::fade`].
fn variant_treatment<E: Styled + StatefulInteractiveElement>(
    el: E,
    theme: &Theme,
    variant: ButtonVariant,
) -> E {
    let el = el.text_color(variant.ink(theme));
    match variant {
        ButtonVariant::Primary => el
            .frame_half(gpui::transparent_black())
            .bg(theme.primary())
            .shadow(theme.action_shadow()),
        ButtonVariant::Destructive => el
            .frame_half(gpui::transparent_black())
            .bg(theme.danger())
            .shadow(theme.action_shadow()),
        ButtonVariant::Secondary | ButtonVariant::QuietDestructive => el
            .frame_half(theme.border_strong)
            .bg(theme.control())
            .shadow(theme.control_shadow()),
        ButtonVariant::Tertiary => el
            .frame_half(gpui::transparent_black())
            .bg(theme.hover_wash()),
        ButtonVariant::Ghost => el,
    }
}

/// A labeled action button.
///
/// ```ignore
/// Button::new("save", ButtonVariant::Primary)
///     .label(save_label)          // localized by the caller
///     .icon("icons/check.svg")
///     .tip(save_hint)
///     .disabled(!dirty)
///     .on_click(&theme, |_, window, cx| save(window, cx))
/// ```
///
/// The result is the keyed `Div`, so a caller can still add a tooltip, focus
/// tracking, a key context or a debug selector. Disabled and loading buttons
/// render the disabled state and **never** receive the handler.
pub(crate) struct Button {
    id: ElementId,
    variant: ButtonVariant,
    size: ButtonSize,
    label: Option<SharedString>,
    icon: Option<&'static str>,
    leading: Option<AnyElement>,
    disabled: bool,
    loading: bool,
    tip: Option<SharedString>,
    focus: Option<gpui::FocusHandle>,
}

impl Button {
    pub(crate) fn new(id: impl Into<SharedString>, variant: ButtonVariant) -> Self {
        Self::keyed(ElementId::Name(id.into()), variant)
    }

    /// [`Self::new`] for an id that is not a string — a row's
    /// `ElementId::NamedInteger`, so a list of buttons keys each by index.
    pub(crate) fn keyed(id: impl Into<ElementId>, variant: ButtonVariant) -> Self {
        Self {
            id: id.into(),
            variant,
            size: ButtonSize::Medium,
            label: None,
            icon: None,
            leading: None,
            disabled: false,
            loading: false,
            tip: None,
            focus: None,
        }
    }

    /// Make the button a keyboard stop: it tracks `focus`, shows the focus
    /// treatment the frame inherits, and Enter / Space run its `on_click`
    /// (GPUI fires a focused element's click listeners on those keys). Wire
    /// the handler with [`Self::on_click`] — a mouse-up or mouse-down
    /// handler is pointer-only.
    pub(crate) fn focus(mut self, focus: &gpui::FocusHandle) -> Self {
        self.focus = Some(focus.clone());
        self
    }

    /// A tooltip that stays available while the button is disabled or busy,
    /// so the reason it cannot act is still readable.
    pub(crate) fn tip(mut self, tip: impl Into<SharedString>) -> Self {
        self.tip = Some(tip.into());
        self
    }

    /// Frame height, padding, label and icon size all follow this; Medium by
    /// default, the settings and dialog-footer size.
    pub(crate) fn size(mut self, size: ButtonSize) -> Self {
        self.size = size;
        self
    }

    /// The localized label. Resolve it with `tr!` at the call site.
    pub(crate) fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = Some(label.into());
        self
    }

    /// A leading glyph at the frame's icon size, tinted with the variant's ink.
    pub(crate) fn icon(mut self, path: &'static str) -> Self {
        self.icon = Some(path);
        self
    }

    /// A caller-built leading element, for a glyph at a non-standard size or a
    /// live indicator. Takes precedence over [`Self::icon`].
    pub(crate) fn leading(mut self, leading: impl IntoElement) -> Self {
        self.leading = Some(leading.into_any_element());
        self
    }

    pub(crate) fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// Work in flight: the refresh arrow turns in place, and a spinner replaces
    /// any other icon (a caller-built `leading`
    /// stays — it is its own indicator), the label stays so the button keeps
    /// its width, and the button cannot be pressed again.
    pub(crate) fn loading(mut self, loading: bool) -> Self {
        self.loading = loading;
        self
    }

    fn can_act(&self) -> bool {
        !self.disabled && !self.loading
    }

    /// The finished button with no handler — for a caller that wires its own
    /// event (and is then responsible for honouring `disabled`).
    pub(crate) fn render(self, theme: &Theme) -> Hovered<Stateful<Div>> {
        let can_act = self.can_act();
        let id = self.id.clone();
        let name = SharedString::from(format!("{id}"));
        let mut el = button_frame(div().id(id.clone()), theme, self.size).group(BUTTON_GROUP);
        if let Some(focus) = &self.focus {
            el = el.track_focus(focus);
        }
        let el = variant_treatment(el.font_weight(FontWeight::MEDIUM), theme, self.variant);
        let el = if can_act {
            el.cursor_pointer()
        } else if self.loading {
            // In flight reads as the variant, not as greyed out: the work is
            // real and the button will come back. No hover: it cannot act.
            el.cursor_default()
        } else {
            // The same button, dimmed: its size and meaning hold still.
            el.shadow_none().opacity(DISABLED_DIM).cursor_not_allowed()
        };
        let ink = self.variant.ink(theme).opacity(BUTTON_ICON_STRENGTH);
        let icon_px = button::icon_size(self.size).px(theme);
        // A caller's own leading element wins even while loading: it is the
        // live indicator (a refresh glyph that turns while it works).
        let leading = if let Some(leading) = self.leading {
            Some(leading)
        } else if self.loading {
            let id = ElementId::Name(SharedString::from(format!("{id}-loading")));
            Some(if self.icon == Some(REFRESH_ICON) {
                refresh_glyph(id, icon_px, true, ink, *theme)
            } else {
                spinner(id, icon_px, ink, *theme)
            })
        } else {
            self.icon
                .map(|path| icon(path, icon_px, ink).into_any_element())
        };
        let el = match (self.tip, &self.label) {
            (Some(tip), Some(label)) => el.labelled_tip(label.clone(), tip),
            (Some(tip), None) => el.tip(tip),
            (None, _) => el,
        }
        .a11y_disabled(!can_act);
        // The label gives way before the frame does: in a button squeezed by
        // its row (a half-width sidebar action, a long translation) it ends
        // in an ellipsis instead of spilling past the edge; the icon stays.
        let el = el.children(leading).children(
            self.label
                .map(|label| div().min_w_0().truncate().child(label)),
        );
        // A button that cannot act has nothing to fade to.
        let hover = if can_act {
            self.variant.fade(theme)
        } else {
            Hover::none()
        };
        let button = crate::motion::fade(el, name, theme, hover);
        if !can_act {
            return button;
        }
        button.with_press(self.variant.press(theme))
    }

    /// The button acting on a click (press and release on the button).
    pub(crate) fn on_click(
        self,
        theme: &Theme,
        handler: impl Fn(&ClickEvent, &mut Window, &mut gpui::App) + 'static,
    ) -> Hovered<Stateful<Div>> {
        let can_act = self.can_act();
        let el = self.render(theme);
        if can_act {
            el.on_click(handler)
        } else {
            el
        }
    }

    /// The button acting on the left button's release — the spelling surfaces
    /// inside clickable rows use so the row's own mouse-down never fires it.
    pub(crate) fn on_mouse_up(
        self,
        theme: &Theme,
        handler: impl Fn(&MouseUpEvent, &mut Window, &mut gpui::App) + 'static,
    ) -> Hovered<Stateful<Div>> {
        let can_act = self.can_act();
        let el = self.render(theme);
        if can_act {
            el.on_mouse_up(MouseButton::Left, handler)
        } else {
            el
        }
    }

    /// The button acting on the left button's press, for toolbars whose
    /// popovers dismiss on mouse-down.
    pub(crate) fn on_mouse_down(
        self,
        theme: &Theme,
        handler: impl Fn(&MouseDownEvent, &mut Window, &mut gpui::App) + 'static,
    ) -> Hovered<Stateful<Div>> {
        let can_act = self.can_act();
        let el = self.render(theme);
        if can_act {
            el.on_mouse_down(MouseButton::Left, handler)
        } else {
            el
        }
    }

    /// The button with its hover cross-faded on `Motion::Interaction` rather
    /// than swapped on one frame — the settings and session-panel register.
    /// `attach` wires the caller's events and runs only while the button can
    /// act; a variant with no fade ([`ButtonVariant::fade`]) keeps its swap.
    /// Kept for its call sites: [`Self::render`] already fades, so this only
    /// lets a caller attach handlers to the control before it becomes an
    /// element.
    pub(crate) fn faded(
        self,
        theme: &Theme,
        attach: impl FnOnce(Hovered<Stateful<Div>>) -> Hovered<Stateful<Div>>,
    ) -> AnyElement {
        attach(self.render(theme)).into_any_element()
    }
}

/// A labeled button's frame, Zed's `ButtonLike`: the size's height and
/// horizontal padding, Base04 between icon and label, [`button::radius`],
/// and a one-line label at 1× line height (Zed's `UiLabel`) so it sits
/// inside even a 22px button. The label size follows [`button::label_size`]
/// and an icon inside it takes [`ButtonSize::icon_size`], so every button's
/// glyph matches its frame. Callers keep colors, border, hover, press, and
/// click handling.
pub(crate) fn button_frame<E: Styled + StatefulInteractiveElement>(
    el: E,
    theme: &Theme,
    size: ButtonSize,
) -> E {
    let el = aim_target(el, theme, size);
    let el = el
        .role(Role::Button)
        .flex_none()
        .px(size.padding_x(theme))
        .flex()
        .items_center()
        .justify_center()
        .gap(button::gap(theme))
        .rounded(button::radius(size).px(theme))
        .whitespace_nowrap()
        .text_size(button::label_size(size).px(theme))
        .line_height(relative(crate::theme::tokens::LABEL_LINE_HEIGHT));
    focus_ring(el, theme, size)
}

/// The control's height, and the least a pointer can aim at. A dense frame
/// (18px or 16px) grows to a 24px target and gives the difference back as
/// negative margin, so the row around it keeps its height and its glyph stays
/// where it was.
fn aim_target<E: Styled>(el: E, theme: &Theme, size: ButtonSize) -> E {
    let spill = size.target_spill(theme);
    let el = el.h(size.height(theme) + spill * 2.);
    if spill > gpui::px(0.) { el.my(-spill) } else { el }
}

/// The ring sits outside a full-size control. A dense one keeps it inside:
/// its neighbours and its row's clipping edge are closer than the ring is wide.
fn focus_ring<E: Styled + InteractiveElement>(el: E, theme: &Theme, size: ButtonSize) -> E {
    if size.target_spill(theme) > gpui::px(0.) {
        el.focus_ring_reserved(theme)
    } else {
        el.focus_ring_outside(theme)
    }
}

/// Geometry and focus treatment for an icon-only button; callers own its content and actions,
/// and name it with `.tip(…)`.
pub(crate) fn icon_button_frame<E: Styled + StatefulInteractiveElement>(
    el: E,
    theme: &Theme,
    size: ButtonSize,
) -> E {
    let spill = size.target_spill(theme);
    let el = aim_target(el, theme, size)
        .role(Role::Button)
        .flex_none()
        .w(size.height(theme) + spill * 2.);
    let el = if spill > gpui::px(0.) { el.mx(-spill) } else { el };
    let el = el
        .flex()
        .items_center()
        .justify_center()
        .rounded(button::icon_radius(size).px(theme));
    focus_ring(el, theme, size)
}

/// A text disclosure: a medium, muted label beside a `disclosure_chevron`,
/// whose ink lifts under the pointer — a transcript section or turn that folds.
/// The caller adds the chevron (leading or trailing), the label and any note,
/// and the click; the frame owns the look so every fold reads alike.
pub(crate) fn disclosure_toggle(
    id: impl Into<ElementId>,
    theme: &Theme,
    size: ButtonSize,
) -> Lifted {
    button_frame(div().id(id), theme, size)
        // Its hover is ink alone, so the padding is only a hit area: pull it
        // out and the label starts on the column's own edge.
        .ml(-size.padding_x(theme))
        .cursor_pointer()
        .font_weight(FontWeight::MEDIUM)
        .text_color(theme.text_muted)
        .lift(theme, Lift::ink(theme))
}

/// Quiet icon action; callers supply content, tooltip and event handling.
pub(crate) fn quiet_icon_button(
    el: Stateful<Div>,
    theme: &Theme,
    size: ButtonSize,
) -> Lifted {
    icon_button_frame(el, theme, size)
        .cursor_pointer()
        .lift(theme, Lift::state(theme))
        .pressed_state(theme, PressedRamp::Wash)
}

/// Icon navigation control with the existing open and pressed treatments.
/// The caller supplies the localized tooltip, icon and mouse action.
pub(crate) fn navigation_icon_button(
    el: Stateful<Div>,
    theme: &Theme,
    size: ButtonSize,
    open: bool,
) -> Lifted {
    let button = icon_button_frame(el, theme, size);
    let button = if open {
        button.bg(theme.selected_wash())
    } else {
        button
    };
    button
        .cursor_pointer()
        .lift(theme, Lift::wash(theme).only_if(!open))
        .pressed_state(
            theme,
            if open {
                PressedRamp::Selected
            } else {
                PressedRamp::Wash
            },
        )
}

/// An icon-only action: one tinted glyph in a square frame, with a tooltip
/// naming it (an icon alone is never the only label).
///
/// ```ignore
/// IconButton::new("copy", "icons/copy.svg")
///     .size(ButtonSize::Compact)
///     .tip(copy_label)            // localized by the caller
///     .on_click(&theme, |_, _, cx| copy(cx))
/// ```
///
/// Like [`Button`], it attaches the handler only while it can act, and
/// returns the keyed `Div` for a caller that needs focus or a key context.
pub(crate) struct IconButton {
    id: ElementId,
    icon: &'static str,
    glyph: Option<AnyElement>,
    size: ButtonSize,
    ink: Option<Hsla>,
    tip: Option<SharedString>,
    disabled: bool,
    open: bool,
}

impl IconButton {
    pub(crate) fn new(id: impl Into<ElementId>, icon: &'static str) -> Self {
        Self {
            id: id.into(),
            icon,
            glyph: None,
            size: ButtonSize::Default,
            ink: None,
            tip: None,
            disabled: false,
            open: false,
        }
    }

    /// The button's popover or panel is showing: it holds the active fill,
    /// and its glyph takes primary ink.
    pub(crate) fn open(mut self, open: bool) -> Self {
        self.open = open;
        self
    }

    /// An icon button whose glyph is caller-built — a live refresh glyph that
    /// turns while work runs, a status dot. Size it to the frame's icon size.
    pub(crate) fn glyph(id: impl Into<ElementId>, glyph: impl IntoElement) -> Self {
        let mut button = Self::new(id, "");
        button.glyph = Some(glyph.into_any_element());
        button
    }

    pub(crate) fn size(mut self, size: ButtonSize) -> Self {
        self.size = size;
        self
    }

    /// The glyph's ink at rest; `text_secondary` when unset.
    pub(crate) fn ink(mut self, ink: Hsla) -> Self {
        self.ink = Some(ink);
        self
    }

    pub(crate) fn tip(mut self, tip: impl Into<SharedString>) -> Self {
        self.tip = Some(tip.into());
        self
    }

    pub(crate) fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// The finished button with no handler.
    pub(crate) fn render(self, theme: &Theme) -> Hovered<Stateful<Div>> {
        // The fade keys off the button's own id, so two icon buttons in one row
        // never share a clock.
        let name = SharedString::from(format!("{}", self.id));
        let el = icon_button_frame(div().id(self.id), theme, self.size).group(BUTTON_GROUP);
        let el = if self.disabled {
            el.cursor_not_allowed().opacity(DISABLED_DIM)
        } else {
            // The fade owns the hover, so the frame adds none.
            el.cursor_pointer()
        };
        let ink = if self.open {
            theme.text_primary
        } else {
            self.ink.unwrap_or(theme.text_secondary)
        };
        let el = match self.tip {
            Some(tip) => el.tip(tip),
            None => el,
        }
        .a11y_disabled(self.disabled);
        let el = if self.open {
            el.aria_expanded(true)
        } else {
            el
        };
        let el = match self.glyph {
            Some(glyph) => el.child(glyph),
            None => el.child(icon(self.icon, self.size.icon_size().px(theme), ink)),
        };
        // A disabled control cannot act, so it has nothing to fade to.
        let hover = if self.disabled {
            Hover::none()
        } else {
            faded_icon_hover(theme, self.open)
        };
        let button = crate::motion::fade(el, name, theme, hover);
        if self.disabled {
            button
        } else {
            button.with_press(Press::Fill(PressedRamp::Wash.fill(theme)))
        }
    }

    pub(crate) fn on_click(
        self,
        theme: &Theme,
        handler: impl Fn(&ClickEvent, &mut Window, &mut gpui::App) + 'static,
    ) -> Hovered<Stateful<Div>> {
        let enabled = !self.disabled;
        let el = self.render(theme);
        if enabled {
            el.on_click(handler)
        } else {
            el
        }
    }

    pub(crate) fn on_mouse_up(
        self,
        theme: &Theme,
        handler: impl Fn(&MouseUpEvent, &mut Window, &mut gpui::App) + 'static,
    ) -> Hovered<Stateful<Div>> {
        let enabled = !self.disabled;
        let el = self.render(theme);
        if enabled {
            el.on_mouse_up(MouseButton::Left, handler)
        } else {
            el
        }
    }

    pub(crate) fn on_mouse_down(
        self,
        theme: &Theme,
        handler: impl Fn(&MouseDownEvent, &mut Window, &mut gpui::App) + 'static,
    ) -> Hovered<Stateful<Div>> {
        let enabled = !self.disabled;
        let el = self.render(theme);
        if enabled {
            el.on_mouse_down(MouseButton::Left, handler)
        } else {
            el
        }
    }

    /// The button with its hover faded in on `Motion::Interaction` instead of
    /// swapped on one frame, and the `open` fill held under the pointer.
    /// `attach` adds the caller's handler and any extras (a reveal-on-row-hover
    /// opacity, an anchored popover child); it runs only while the button can
    /// act.
    /// Kept for its call sites: [`Self::render`] already fades, so this only
    /// lets a caller attach handlers to the control before it becomes an
    /// element.
    pub(crate) fn faded(
        self,
        theme: &Theme,
        attach: impl FnOnce(Hovered<Stateful<Div>>) -> Hovered<Stateful<Div>>,
    ) -> AnyElement {
        attach(self.render(theme)).into_any_element()
    }
}

/// A faded icon button's hover. Open holds the active fill at rest and under
/// the pointer, so hovering an open control never reads as closing it.
fn faded_icon_hover(theme: &Theme, open: bool) -> Hover {
    if open {
        Hover::over(Some(theme.selected_wash()), theme.selected_wash())
    } else {
        Hover::wash(theme)
    }
}

type SegmentHandler = Box<dyn Fn(&ClickEvent, &mut Window, &mut gpui::App) + 'static>;

struct Segment {
    id: ElementId,
    label: AnyElement,
    selected: bool,
    enabled: bool,
    selector: Option<SharedString>,
    on_select: SegmentHandler,
}

/// A segmented control: options on one quiet track, exactly one chosen. The
/// group owns the geometry, the track, the chosen fill, the medium label,
/// disabled options and how both states move: the ink and the chosen fill
/// cross-fade together in place, so a click reads as one transition. Callers
/// own the labels (localized) and what choosing does.
///
/// ```ignore
/// ButtonGroup::new()
///     .segment("mode-plan", tr!("subagents_ui.mode_plan"), mode == Plan, on_plan)
///     .segment("mode-build", tr!("subagents_ui.mode_build"), mode == Build, on_build)
///     .render(&theme)
/// ```
pub(crate) struct ButtonGroup {
    size: ButtonSize,
    segments: Vec<Segment>,
}

impl ButtonGroup {
    pub(crate) fn new() -> Self {
        Self {
            size: ButtonSize::Medium,
            segments: Vec::new(),
        }
    }

    /// The whole track's height, so the group lines up with the buttons and
    /// selects in its row: `Medium` (the default) or `Large`.
    pub(crate) fn size(mut self, size: ButtonSize) -> Self {
        self.size = size;
        self
    }

    /// One option. `on_select` runs on a click; it is not attached to the
    /// chosen option or a disabled one.
    pub(crate) fn segment(
        mut self,
        id: impl Into<ElementId>,
        label: impl IntoElement,
        selected: bool,
        on_select: impl Fn(&ClickEvent, &mut Window, &mut gpui::App) + 'static,
    ) -> Self {
        self.segments.push(Segment {
            id: id.into(),
            label: label.into_any_element(),
            selected,
            enabled: true,
            selector: None,
            on_select: Box::new(on_select),
        });
        self
    }

    /// Disable the last added option: it keeps its place (the group keeps
    /// its shape as availability changes) but cannot be chosen.
    pub(crate) fn disabled(mut self, disabled: bool) -> Self {
        if let Some(segment) = self.segments.last_mut() {
            segment.enabled = !disabled;
        }
        self
    }

    /// A test selector for the last added option.
    pub(crate) fn selector(mut self, selector: impl Into<SharedString>) -> Self {
        if let Some(segment) = self.segments.last_mut() {
            segment.selector = Some(selector.into());
        }
        self
    }

    pub(crate) fn render(self, theme: &Theme) -> Div {
        let theme = *theme;
        let inset = gpui::px(2.);
        // The segments fill the track, so its height is the group's own.
        let height = self.size.height(&theme);
        let mut row = div()
            .h(height)
            .flex()
            .flex_none()
            .items_center()
            .gap(inset)
            .p(inset)
            .rounded(button::RADIUS.px(&theme))
            .bg(theme.hover_wash());
        let count = self.segments.len();
        for (index, segment) in self.segments.into_iter().enumerate() {
            let name = match &segment.id {
                ElementId::Name(name) => name.clone(),
                other => SharedString::from(format!("{other}")),
            };
            let mut el = button_frame(div().id(segment.id), &theme, ButtonSize::Default)
                .h(height - inset * 2.)
                .rounded(button::icon_radius(ButtonSize::Default).px(&theme))
                .text_size(TextSize::Small.px(&theme))
                .font_weight(FontWeight::MEDIUM)
                .role(Role::RadioButton)
                .aria_toggled(toggled(segment.selected))
                .aria_position_in_set(index + 1)
                .aria_size_of_set(count)
                .a11y_disabled(!segment.enabled)
                .child(segment.label);
            if let Some(selector) = segment.selector {
                el = el.debug_selector(move || selector.to_string());
            }
            if !segment.enabled {
                row = row.child(
                    el.text_color(theme.text_disabled)
                        .cursor_not_allowed(),
                );
                continue;
            }
            let el = if segment.selected {
                el.cursor_default()
                    .shadow(vec![crate::theme::tokens::drop_shadow(1., 3., 0.05)])
            } else {
                el.cursor_pointer().on_click(segment.on_select)
            };
            row = row.child(crate::motion::control(
                el,
                name,
                &theme,
                crate::theme::tokens::Motion::Interaction,
                crate::theme::tokens::Motion::Interaction,
                if segment.selected { 1.0 } else { 0.0 },
                move |el, hover, selected| {
                    let chosen = theme.segment();
                    el.bg(crate::motion::blend(chosen.opacity(0.), chosen, selected))
                        .text_color(crate::motion::blend(
                            crate::motion::blend(theme.text_muted, theme.text_secondary, hover),
                            theme.text_primary,
                            selected,
                        ))
                },
            ));
        }
        row
    }
}

/// An inline text link: accent ink over a hover wash, an optional trailing
/// "opens elsewhere" arrow, and no frame — it
/// sits in a line of text or a meta row, not in a toolbar. Anything framed is
/// a [`Button`]; a link is for navigation (a URL, a page), never a command.
///
/// ```ignore
/// LinkButton::new("update-changelog-link", tr!("updater_ui.view_changelog"))
///     .external()
///     .size(TextSize::Small)
///     .on_click(&theme, move |_, _, cx| cx.open_url(&url))
/// ```
pub(crate) struct LinkButton {
    id: ElementId,
    label: SharedString,
    external: bool,
    underline: bool,
    grow: bool,
    size: Option<crate::theme::tokens::TextSize>,
}

impl LinkButton {
    pub(crate) fn new(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            external: false,
            underline: false,
            grow: false,
            size: None,
        }
    }

    /// The trailing arrow: the link leaves the app (a browser page).
    pub(crate) fn external(mut self) -> Self {
        self.external = true;
        self
    }

    /// Underline the label, for a link that is the line's whole content (a
    /// fetched URL) and would otherwise read as plain accent text.
    pub(crate) fn underline(mut self) -> Self {
        self.underline = true;
        self
    }

    /// Take the row's remaining width and truncate the label past it.
    pub(crate) fn grow(mut self) -> Self {
        self.grow = true;
        self
    }

    /// The label size; it inherits the line's size when unset. A medium
    /// weight goes with an explicit size (a standalone link).
    pub(crate) fn size(mut self, size: crate::theme::tokens::TextSize) -> Self {
        self.size = Some(size);
        self
    }

    fn frame(&self, theme: &Theme) -> Stateful<Div> {
        let mut el = div()
            .id(self.id.clone())
            .role(Role::Link)
            .flex()
            .items_center()
            .gap(crate::theme::tokens::DynamicSpacing::Base04.px(theme))
            .cursor_pointer()
            .text_color(theme.accent_text);
        el = if self.grow {
            el.flex_1().min_w_0()
        } else {
            el.flex_none()
        };
        if let Some(size) = self.size {
            el = el.text_size(size.px(theme)).font_weight(FontWeight::MEDIUM);
        }
        el
    }

    pub(crate) fn on_click(
        self,
        theme: &Theme,
        handler: impl Fn(&ClickEvent, &mut Window, &mut gpui::App) + 'static,
    ) -> AnyElement {
        let name = match &self.id {
            ElementId::Name(name) => name.clone(),
            other => SharedString::from(format!("{other}")),
        };
        let mut label = div().min_w_0().truncate().child(self.label.clone());
        if self.underline {
            label = label.underline();
        }
        let el = self
            .frame(theme)
            .on_click(handler)
            .child(label)
            .children(self.external.then(|| {
                icon(
                    "icons/arrow-up-right.svg",
                    crate::theme::tokens::IconSize::XSmall.px(theme),
                    theme.accent_text,
                )
            }));
        crate::motion::hover(el, name, theme, Hover::wash(theme))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::ThemeId;
    use gpui::{div, Fill};

    fn background(button: Button, theme: &Theme) -> Option<Fill> {
        let mut el = button.render(theme);
        el.style().background.clone()
    }

    #[test]
    fn disabling_a_segment_marks_the_last_one_added() {
        let group = ButtonGroup::new()
            .segment("a", "A", true, |_, _, _| {})
            .segment("b", "B", false, |_, _, _| {})
            .disabled(true);
        assert!(group.segments[0].enabled);
        assert!(!group.segments[1].enabled);
    }

    /// Both labels are 12px, so they need the body-text ratio on the fill
    /// they actually sit on: the track, and the chosen fill over it.
    #[test]
    fn segment_labels_read_on_the_track_and_the_chosen_fill() {
        use crate::theme::appearance::contrast;
        for id in ThemeId::ALL {
            let theme = Theme::for_id(id);
            for ground in [theme.background, theme.surface, theme.surface_elevated] {
                let track = ground.blend(theme.hover_wash());
                let chosen = track.blend(theme.segment());
                assert!(contrast(theme.text_muted, track) >= 4.5, "{id:?} rest");
                assert!(contrast(theme.text_primary, chosen) >= 4.5, "{id:?} chosen");
                assert_ne!(track, chosen, "{id:?} the choice shows");
            }
        }
    }

    /// Controls that share a row share a height at both sizes a row can take.
    #[gpui::test]
    fn a_rows_controls_are_one_height(cx: &mut gpui::TestAppContext) {
        use crate::ui::chip::{ChipButton, ChipStyle};
        use crate::ui::tab::Tab;

        struct Row(ButtonSize);
        impl gpui::Render for Row {
            fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
                let theme = Theme::dark();
                let at = |name: &'static str, el: gpui::AnyElement| {
                    div().debug_selector(move || name.into()).flex_none().child(el)
                };
                div()
                    .flex()
                    .items_start()
                    .child(at(
                        "row-button",
                        Button::new("b", ButtonVariant::Secondary)
                            .size(self.0)
                            .label("Save")
                            .render(&theme)
                            .into_any_element(),
                    ))
                    .child(at(
                        "row-select",
                        ChipButton::new("c", ChipStyle::Select)
                            .size(self.0)
                            .label("Option")
                            .on_mouse_up(&theme, |_, _, _| {}),
                    ))
                    .child(at(
                        "row-tab",
                        Tab::new("t", "main.rs").size(self.0).render(&theme).into_any_element(),
                    ))
                    .child(at(
                        "row-group",
                        ButtonGroup::new()
                            .size(self.0)
                            .segment("on", "On", true, |_, _, _| {})
                            .segment("off", "Off", false, |_, _, _| {})
                            .render(&theme)
                            .into_any_element(),
                    ))
            }
        }

        for size in [ButtonSize::Medium, ButtonSize::Large] {
            let (_row, cx) = cx.add_window_view(|_, _| Row(size));
            cx.update(|window, cx| window.draw(cx).clear(cx));
            for name in ["row-button", "row-select", "row-tab", "row-group"] {
                let height = cx.debug_bounds(name).expect(name).size.height;
                assert_eq!(height, size.height(&Theme::dark()), "{name} at {size:?}");
            }
        }
    }

    /// Nothing a person clicks is under 24px, and the dense frames give the
    /// growth back so their rows keep their height.
    #[test]
    fn dense_buttons_are_a_full_target_with_their_old_footprint() {
        let theme = Theme::dark();
        let px_of = |length: Option<gpui::Length>| match length {
            Some(gpui::Length::Definite(gpui::DefiniteLength::Absolute(
                gpui::AbsoluteLength::Pixels(px),
            ))) => px,
            _ => gpui::px(0.),
        };
        for size in [ButtonSize::None, ButtonSize::Compact, ButtonSize::Default, ButtonSize::Medium] {
            let mut el = icon_button_frame(div().id("probe"), &theme, size);
            let style = el.style();
            let (h, w) = (px_of(style.size.height), px_of(style.size.width));
            assert!(h >= gpui::px(24.) && w >= gpui::px(24.), "{size:?}: {w:?}x{h:?}");
            assert_eq!(h + px_of(style.margin.top) * 2., size.height(&theme), "{size:?}");
            assert_eq!(w + px_of(style.margin.left) * 2., size.height(&theme), "{size:?}");
        }
    }

    #[test]
    fn a_link_is_accent_ink_and_grows_only_when_asked() {
        for id in ThemeId::ALL {
            let theme = Theme::for_id(id);
            let link = LinkButton::new("l", "Changelog");
            let mut quiet = link.frame(&theme);
            assert_eq!(
                quiet.style().text.color,
                Some(theme.accent_text),
                "{id:?}"
            );
            assert_eq!(quiet.style().flex_shrink, Some(0.), "{id:?}");
            let mut grown = LinkButton::new("g", "https://example.com")
                .grow()
                .frame(&theme);
            assert_eq!(grown.style().flex_grow, Some(1.), "{id:?}");
        }
    }

    #[test]
    fn primary_resolves_to_the_action_role_in_every_palette() {
        for id in ThemeId::ALL {
            let theme = Theme::for_id(id);
            for size in [ButtonSize::Default, ButtonSize::Medium, ButtonSize::Large] {
                let fill = background(
                    Button::new("p", ButtonVariant::Primary)
                        .size(size)
                        .label("Go"),
                    &theme,
                );
                assert_eq!(fill, Some(theme.action.into()), "{id:?} {size:?}");
            }
        }
    }

    #[test]
    fn disabled_and_loading_buttons_cannot_act() {
        let enabled = Button::new("a", ButtonVariant::Primary);
        assert!(enabled.can_act());
        assert!(!Button::new("b", ButtonVariant::Primary)
            .disabled(true)
            .can_act());
        assert!(!Button::new("c", ButtonVariant::Secondary)
            .loading(true)
            .can_act());
    }

    #[test]
    fn a_disabled_button_is_the_same_button_dimmed() {
        let theme = Theme::dark();
        for variant in ButtonVariant::ALL {
            let mut off = Button::new("d", variant).disabled(true).render(&theme);
            let mut on = Button::new("e", variant).render(&theme);
            assert_eq!(off.style().background, on.style().background, "{variant:?}");
            assert_eq!(off.style().border_widths, on.style().border_widths, "{variant:?}");
            assert_eq!(off.style().padding, on.style().padding, "{variant:?}");
            assert_eq!(off.style().opacity, Some(DISABLED_DIM), "{variant:?}");
        }
    }

    #[test]
    fn loading_keeps_the_variant_fill() {
        let theme = Theme::dark();
        let fill = background(
            Button::new("l", ButtonVariant::Primary)
                .label("x")
                .loading(true),
            &theme,
        );
        assert_eq!(fill, Some(theme.action.into()));
    }

    #[test]
    fn a_disabled_icon_button_does_not_offer_to_act() {
        let theme = Theme::dark();
        let mut live = IconButton::new("a", "icons/plus.svg").render(&theme);
        let mut off = IconButton::new("b", "icons/plus.svg")
            .disabled(true)
            .render(&theme);
        assert_eq!(
            live.style().mouse_cursor,
            Some(gpui::CursorStyle::PointingHand)
        );
        assert_eq!(
            off.style().mouse_cursor,
            Some(gpui::CursorStyle::OperationNotAllowed)
        );
        // Same frame either way: disabling never moves the layout.
        assert_eq!(live.style().size, off.style().size);
    }

    #[test]
    fn an_open_icon_button_keeps_its_fill_under_the_pointer() {
        let theme = Theme::dark();
        let open = faded_icon_hover(&theme, true);
        assert_eq!(open.at(0.).0, Some(theme.surface_selected));
        assert_eq!(open.at(1.).0, Some(theme.surface_selected));
        let closed = faded_icon_hover(&theme, false).at(0.).0;
        assert!(closed.is_none_or(|fill| fill.a == 0.), "rests unfilled");
    }

    #[test]
    fn reduced_motion_preserves_swap_hover_variants() {
        let mut theme = Theme::dark();
        theme.ui.motion = crate::theme::MotionPreference::Reduced;
        for variant in ButtonVariant::ALL {
            Button::new("swap-hover", variant).render(&theme).into_any_element();
        }
    }

    /// Every variant that answers the pointer fades, and what it fades from is
    /// what it paints at rest, so a hover can never start with a jump.
    #[test]
    fn every_variant_fades_from_its_own_rest() {
        for id in ThemeId::ALL {
            let theme = Theme::for_id(id);
            for variant in ButtonVariant::ALL {
                if variant == ButtonVariant::Ghost {
                    continue;
                }
                let mut rest = variant_treatment(div().id("rest"), &theme, variant);
                let painted = rest
                    .style()
                    .background
                    .as_ref()
                    .and_then(|fill| fill.color())
                    .and_then(|fill| fill.as_solid());
                let hover = variant.fade(&theme);
                assert_eq!(hover.at(0.).0, painted, "{id:?} {variant:?}");
                assert_ne!(hover.at(1.).0, painted, "{id:?} {variant:?}");
            }
        }
    }
}
