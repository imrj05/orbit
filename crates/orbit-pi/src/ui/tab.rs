//! Tabs: a horizontally scrolling strip of [`Tab`]s, each a glyph, a
//! truncating label, an optional unsaved dot and a close button.
//!
//! The tab owns its look in both states — the active fill and primary ink,
//! the resting muted ink and quiet hover (retargeted together with the active
//! wash through `motion::control`), the press — and its density, which
//! follows its [`ButtonSize`]. The caller owns what the tab is (glyph, label,
//! localized close tooltip), what selecting it does (`on_click` on the returned
//! element) and what closing it does. [`tab_strip`] owns the row: one line,
//! never wrapping, scrolling sideways past its edge instead of crushing tabs.

use gpui::{
    div, px, AnyElement, App, ClickEvent, ElementId, FontWeight, InteractiveElement, IntoElement,
    ParentElement, Pixels, Role, ScrollHandle,
    SharedString, Stateful, StatefulInteractiveElement, Styled, Window,
};

use crate::theme::{
    tokens::{button, ButtonSize, DynamicSpacing, Motion, TextSize},
    Theme,
};
use crate::ui::button::IconButton;
use crate::motion::Hover;

type CloseHandler = Box<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>;

/// The inline padding and the glyph-label gap for a tab of `size`: a
/// Default tab is a step tighter than the Medium every strip uses.
fn density(size: ButtonSize, theme: &Theme) -> (Pixels, Pixels) {
    match size {
        ButtonSize::Medium | ButtonSize::Large => (
            DynamicSpacing::Base08.px(theme),
            DynamicSpacing::Base06.px(theme),
        ),
        _ => (
            DynamicSpacing::Base06.px(theme),
            DynamicSpacing::Base04.px(theme),
        ),
    }
}

/// Tabs and vertical navigation share one selection treatment. Only the wash
/// follows the destination; handlers, type weight and the new content switch
/// immediately. No page subtree or list geometry is part of this animation.
pub(crate) struct NavigationItem {
    row: Stateful<gpui::Div>,
    name: SharedString,
    theme: Theme,
    hover: Hover,
    selected: bool,
    wash: gpui::Hsla,
}

impl NavigationItem {
    pub(crate) fn new(
        row: Stateful<gpui::Div>,
        name: impl Into<SharedString>,
        theme: Theme,
        hover: Hover,
        selected: bool,
        wash: gpui::Hsla,
    ) -> Self {
        Self {
            row: row.aria_selected(selected),
            name: name.into(),
            theme,
            hover,
            selected,
            wash,
        }
    }
}

// As with Hovered, keep the caller's handlers on the actual hit target.
impl InteractiveElement for NavigationItem {
    fn interactivity(&mut self) -> &mut gpui::Interactivity {
        self.row.interactivity()
    }
}

impl StatefulInteractiveElement for NavigationItem {}

impl Styled for NavigationItem {
    fn style(&mut self) -> &mut gpui::StyleRefinement {
        self.row.style()
    }
}

impl IntoElement for NavigationItem {
    type Element = AnyElement;

    fn into_element(self) -> AnyElement {
        let wash = self.wash;
        let hover = self.hover;
        crate::motion::control(
            self.row,
            self.name,
            &self.theme,
            Motion::Interaction,
            Motion::Layout,
            if self.selected { 1. } else { 0. },
            move |row, pointer, selected| {
                let (fill, ink) = hover.at(pointer);
                let row = match ink {
                    Some(ink) => row.text_color(ink),
                    None => row,
                };
                if selected >= 1. {
                    row.bg(wash)
                } else {
                    let base = fill.unwrap_or_else(|| wash.opacity(0.));
                    row.bg(crate::motion::blend(base, wash, selected))
                }
            },
        )
        .pressed()
        .into_any_element()
    }
}

/// One tab.
///
/// ```ignore
/// Tab::new("viewer-tab-3", name)
///     .size(ButtonSize::Medium)
///     .glyph(file_glyph)
///     .active(index == self.active)
///     .dirty(tab.dirty)
///     .close("viewer-tab-close-3", tr!("explorer.close_tab"), on_close)
///     .render(&theme)
///     .on_click(on_select)
/// ```
pub(crate) struct Tab {
    id: ElementId,
    label: SharedString,
    glyph: Option<AnyElement>,
    size: ButtonSize,
    max_w: Pixels,
    active: bool,
    dirty: bool,
    count: usize,
    close: Option<(ElementId, SharedString, CloseHandler)>,
}

impl Tab {
    pub(crate) fn new(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            glyph: None,
            size: ButtonSize::Default,
            max_w: px(220.),
            active: false,
            dirty: false,
            count: 0,
            close: None,
        }
    }

    pub(crate) fn size(mut self, size: ButtonSize) -> Self {
        self.size = size;
        self
    }

    /// The label truncates past this width.
    pub(crate) fn max_w(mut self, max_w: Pixels) -> Self {
        self.max_w = max_w;
        self
    }

    /// The leading mark (a file glyph, a shell profile icon), XSmall.
    pub(crate) fn glyph(mut self, glyph: impl IntoElement) -> Self {
        self.glyph = Some(glyph.into_any_element());
        self
    }

    pub(crate) fn active(mut self, active: bool) -> Self {
        self.active = active;
        self
    }

    /// Unsaved changes: an accent dot after the label.
    pub(crate) fn dirty(mut self, dirty: bool) -> Self {
        self.dirty = dirty;
        self
    }

    /// How many items the tab holds (changed files, new issues): a quiet
    /// badge after the label. Zero shows nothing, so an empty tab stays calm.
    pub(crate) fn count(mut self, count: usize) -> Self {
        self.count = count;
        self
    }

    /// A close button keyed `id`, named by `tip`. Its click does not reach the
    /// tab's own `on_click`: closing shrinks the strip, and a bubbling select
    /// would run against a stale index.
    pub(crate) fn close(
        mut self,
        id: impl Into<ElementId>,
        tip: impl Into<SharedString>,
        on_close: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.close = Some((id.into(), tip.into(), Box::new(on_close)));
        self
    }

    /// The tab; the caller attaches `on_click` (select) and any tooltip.
    ///
    /// The returned [`NavigationItem`] forwards handlers to the tab itself.
    pub(crate) fn render(self, theme: &Theme) -> NavigationItem {
        let active = self.active;
        // The fade's key: stable per tab and namespaced, so a strip's tab
        // ids cannot collide with another surface's transition names.
        let fade_name: SharedString = format!("tab:{}", self.id).into();
        let (padding, gap) = density(self.size, theme);
        let ink = if active {
            theme.text_primary
        } else {
            theme.text_muted
        };
        let el = div()
            .id(self.id)
            .role(Role::Tab)
            .aria_label(self.label.clone())
            .h(self.size.height(theme))
            .max_w(self.max_w)
            // Never shrink below a readable width: past the strip's edge the
            // row scrolls instead of crushing every tab.
            .flex_none()
            .px(padding)
            .flex()
            .items_center()
            .gap(gap)
            .rounded(button::icon_radius(self.size).px(theme))
            .cursor_pointer()
            .text_size(match self.size {
                ButtonSize::Medium | ButtonSize::Large => TextSize::Default.px(theme),
                _ => TextSize::Small.px(theme),
            })
            .text_color(ink);
        let el = el
            .children(self.glyph)
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    // One weight in both states, so choosing a tab never moves
                    // the others.
                    .font_weight(FontWeight::MEDIUM)
                    .child(self.label),
            )
            .children((self.count > 0).then(|| {
                // Quiet in both states: the label already carries the tab's
                // emphasis, the number only says how much is behind it.
                div()
                    .text_size(TextSize::XSmall.px(theme))
                    .text_color(theme.text_muted)
                    .child(count_label(self.count))
            }))
            .children(self.dirty.then(|| {
                div()
                    .size(DynamicSpacing::Base06.px(theme))
                    .flex_none()
                    .rounded_full()
                    .bg(theme.accent)
            }));
        let el = match self.close {
            Some((id, tip, on_close)) => el.child(
                IconButton::new(id, "icons/x.svg")
                    .size(ButtonSize::None)
                    .ink(ink)
                    .tip(tip)
                    .on_click(theme, move |event, window, cx| {
                        on_close(event, window, cx);
                        cx.stop_propagation();
                    }),
            ),
            None => el,
        };
        let hover = if active {
            Hover::wash(theme)
        } else {
            Hover::wash(theme).with_ink(theme.text_muted, theme.text_primary)
        };
        NavigationItem::new(el, fade_name, *theme, hover, active, theme.selected_wash())
    }
}

/// A tab count as printed: past 99 the exact number stops being useful and
/// would widen the tab, so it reads "99+".
fn count_label(count: usize) -> String {
    if count > 99 {
        "99+".to_owned()
    } else {
        count.to_string()
    }
}

/// The strip a run of [`Tab`]s of `size` sits in: full height, one line, its
/// own horizontal scroller tracked by `scroll` (so a caller can reveal a tab
/// with `scroll_to_item`).
pub(crate) fn tab_strip(
    id: impl Into<ElementId>,
    scroll: &ScrollHandle,
    size: ButtonSize,
    theme: &Theme,
) -> Stateful<gpui::Div> {
    div()
        .id(id.into())
        .h_full()
        .flex()
        .items_center()
        .gap(density(size, theme).1)
        .overflow_x_scroll()
        .track_scroll(scroll)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::ThemeId;

    #[test]
    fn active_tabs_fill_and_resting_tabs_stay_quiet() {
        for id in ThemeId::ALL {
            let theme = Theme::for_id(id);
            let active = Tab::new("a", "main.rs").active(true).render(&theme);
            let mut resting = Tab::new("b", "lib.rs").render(&theme);
            assert!(active.selected && !resting.selected, "{id:?}");
            assert_eq!(active.wash, theme.selected_wash(), "{id:?}");
            assert!(resting.style().background.is_none(), "{id:?}");
            assert_eq!(
                resting.style().text.color,
                Some(theme.text_muted),
                "{id:?}"
            );
        }
    }

    /// A resting tab fades its hover on the shared layer instead of swapping
    /// it on one frame, keyed by its own id.
    #[gpui::test]
    fn a_resting_tab_fades_its_hover(cx: &mut gpui::TestAppContext) {
        use crate::motion::registry::Transitions;
        use gpui::{point, Modifiers};

        struct Probe(Theme);

        impl gpui::Render for Probe {
            fn render(
                &mut self,
                _: &mut gpui::Window,
                _: &mut gpui::Context<Self>,
            ) -> impl IntoElement {
                div().w_full().h_full().pt(px(200.0)).child(
                    Tab::new("tab-probe", "main.rs")
                        .render(&self.0)
                        .debug_selector(|| "tab-probe".into())
                        // Callers still chain handlers after `render`.
                        .on_click(|_, _, _| {}),
                )
            }
        }

        let (_probe, cx) = cx.add_window_view(|_, _| Probe(Theme::dark()));
        cx.update(|window, cx| window.draw(cx).clear(cx));
        let tab = cx.debug_bounds("tab-probe").expect("the tab lays out");
        cx.simulate_mouse_move(tab.center(), None, Modifiers::none());
        cx.update(|window, cx| window.draw(cx).clear(cx));
        let hovered = Transitions::get("tab:tab-probe").expect("the hover is tracked");
        assert_eq!(hovered.to(), 1.0);

        cx.simulate_mouse_move(point(px(600.0), px(10.0)), None, Modifiers::none());
        cx.update(|window, cx| window.draw(cx).clear(cx));
        assert_eq!(Transitions::get("tab:tab-probe").map(|t| t.to()), Some(0.0));
    }

    #[gpui::test]
    fn tab_selection_retargets_but_content_updates_do_not_replay(cx: &mut gpui::TestAppContext) {
        use crate::motion::registry::Transitions;

        struct Probe(bool, usize);
        impl gpui::Render for Probe {
            fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
                Tab::new("nav-probe", "Changes")
                    .active(self.0)
                    .count(self.1)
                    .render(&Theme::dark())
            }
        }

        let (probe, cx) = cx.add_window_view(|_, _| Probe(false, 0));
        cx.update(|window, cx| window.draw(cx).clear(cx));
        let selection = || {
            Transitions::get(ElementId::NamedInteger("tab:nav-probe".into(), u64::MAX)).unwrap()
        };
        assert_eq!(selection().to(), 0.);
        let mut show = |active, count| {
            cx.update(|window, cx| {
                probe.update(cx, |probe, cx| {
                    *probe = Probe(active, count);
                    cx.notify();
                });
                window.draw(cx).clear(cx);
            });
            selection()
        };
        let selected = show(true, 1);
        assert_eq!(selected.to(), 1.);
        assert_eq!(show(true, 2).generation(), selected.generation());
        let reversed = show(false, 2);
        assert_eq!(reversed.to(), 0.);
        assert!(reversed.generation() > selected.generation());
    }

    #[test]
    fn a_count_caps_at_ninety_nine() {
        assert_eq!(count_label(1), "1");
        assert_eq!(count_label(99), "99");
        assert_eq!(count_label(100), "99+");
    }

    #[test]
    fn density_follows_the_tab_size() {
        let theme = Theme::for_id(ThemeId::ALL[0]);
        let (default_pad, default_gap) = density(ButtonSize::Default, &theme);
        let (medium_pad, medium_gap) = density(ButtonSize::Medium, &theme);
        assert!(medium_pad > default_pad);
        assert!(medium_gap > default_gap);
    }
}
