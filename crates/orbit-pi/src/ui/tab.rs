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
//!
//! [`Tab::attached`] is the browser look the terminal wears: the active tab is a
//! shape that curves out into the [`attached_band`] under an [`attached_strip`],
//! and the others are faded labels parted by thin dividers.

use std::cell::Cell;

use gpui::{
    canvas, div, fill, point, px, AnyElement, App, Bounds, ClickEvent, ElementId, FontWeight, Hsla,
    InteractiveElement, IntoElement, ParentElement, Path, PathBuilder, Pixels, ScrollHandle,
    SharedString, Stateful, StatefulInteractiveElement, Styled, Window,
};

use crate::theme::{
    tokens::{button, ButtonSize, DynamicSpacing, Motion, Radius, TextSize},
    Theme,
};
use crate::ui::button::IconButton;
use crate::motion::Hover;

type CloseHandler = Box<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>;

/// The inline padding and the glyph-label gap for a tab of `size`: the
/// terminal's Default tabs are a step tighter than the file viewer's Medium.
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
    /// An attached tab's content, held back so its shape paints behind it.
    attached: Option<AnyElement>,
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
            row,
            name: name.into(),
            theme,
            hover,
            selected,
            wash,
            attached: None,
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
        if let Some(content) = self.attached {
            let content = Cell::new(Some(content));
            let radius = Radius::Medium.px(&self.theme);
            return crate::motion::control(
                self.row,
                self.name,
                &self.theme,
                Motion::Interaction,
                Motion::Layout,
                if self.selected { 1. } else { 0. },
                move |row, pointer, selected| {
                    let (pill, ink) = hover.at(pointer);
                    let row = match ink {
                        Some(ink) => row.text_color(ink),
                        None => row,
                    };
                    row.child(attached_shape(wash, selected, pill, radius))
                        .children(content.take())
                },
            )
            .into_any_element();
        }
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
    /// `Some(divider)` for the browser look.
    attached: Option<bool>,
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
            attached: None,
        }
    }

    /// The browser look, for a tab in an [`attached_strip`]. `divider` draws
    /// the thin rule before this tab; leave it out beside the active one, whose
    /// own edge already parts them.
    pub(crate) fn attached(mut self, divider: bool) -> Self {
        self.attached = Some(divider);
        self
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
        if let Some(divider) = self.attached {
            return self.render_attached(divider, theme);
        }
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
            .h(self.size.height(theme))
            .max_w(self.max_w)
            // Never shrink below a readable width: past the strip's edge the
            // row scrolls instead of crushing every tab.
            .flex_none()
            .px(padding)
            .flex()
            .items_center()
            .gap(gap)
            .rounded(button::RADIUS.px(theme))
            .cursor_pointer()
            .text_size(TextSize::Small.px(theme))
            .text_color(ink);
        let el = el
            .children(self.glyph)
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .font_weight(if active {
                        FontWeight::MEDIUM
                    } else {
                        FontWeight::NORMAL
                    })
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
            Hover::wash(theme).with_ink(theme.text_muted, theme.text_secondary)
        };
        NavigationItem::new(el, fade_name, *theme, hover, active, theme.pressed_wash())
    }

    fn render_attached(self, divider: bool, theme: &Theme) -> NavigationItem {
        let active = self.active;
        let fade_name: SharedString = format!("tab:{}", self.id).into();
        let ink = if active {
            theme.text_primary
        } else {
            theme.text_muted
        };
        let padding = DynamicSpacing::Base12.px(theme);
        let row = div()
            .id(self.id)
            .group(fade_name.clone())
            .relative()
            .flex_none()
            .h_full()
            .max_w(self.max_w)
            .px(padding)
            .flex()
            .items_center()
            .gap(DynamicSpacing::Base06.px(theme))
            .cursor_pointer()
            .text_size(TextSize::Small.px(theme))
            .text_color(ink);
        // One weight in both states, so selecting a tab never moves the others.
        let label = div().min_w_0().truncate().child(self.label);
        // Every tab keeps the button's room; only the active and the hovered
        // one show it.
        let close = self.close.map(|(id, tip, on_close)| {
            let button = IconButton::new(id, "icons/x.svg")
                .size(ButtonSize::None)
                .ink(ink)
                .tip(tip)
                .on_click(theme, move |event, window, cx| {
                    on_close(event, window, cx);
                    cx.stop_propagation();
                });
            crate::motion::follow(
                div().flex_none().child(button),
                fade_name.clone(),
                fade_name.clone(),
                theme,
                active,
            )
        });
        // On the seam with the tab before: out past this tab's own padding.
        let rule = divider.then(|| {
            div()
                .absolute()
                .left(-padding)
                .top_0()
                .bottom_0()
                .flex()
                .items_center()
                .child(div().w(px(1.)).h(px(14.)).bg(theme.overlay_strong))
        });
        let content = div()
            .min_w_0()
            .flex()
            .items_center()
            .gap(DynamicSpacing::Base06.px(theme))
            .children(rule)
            .children(self.glyph)
            .child(label)
            .children(close)
            .into_any_element();
        let hover = if active {
            Hover::none()
        } else {
            Hover::wash(theme).with_ink(theme.text_muted, theme.text_secondary)
        };
        let mut item =
            NavigationItem::new(row, fade_name, *theme, hover, active, theme.pressed_wash());
        item.attached = Some(content);
        item
    }
}

/// How far the active attached tab curves out past its own sides. The strip
/// pads by the same amount, so the first tab's curve is not clipped.
const FLARE: f32 = 8.;

/// The band an [`attached_strip`] stands on. The active tab flows into it, so
/// it paints the tab's own fill and the two never overlap: on glass that fill
/// is translucent and would show the overlap.
pub(crate) fn attached_band(theme: &Theme) -> gpui::Div {
    div()
        .flex_none()
        .w_full()
        .h(px(2.))
        .bg(theme.pressed_wash())
}

/// What paints behind an attached tab: the shape at the selection's strength,
/// or a small pill under the pointer.
fn attached_shape(
    wash: Hsla,
    selected: f32,
    pill: Option<Hsla>,
    radius: Pixels,
) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            if let Some(pill) = pill.filter(|_| selected < 1.) {
                let pill_bounds = Bounds::from_corners(
                    bounds.origin + point(px(4.), px(2.)),
                    bounds.bottom_right() - point(px(4.), px(4.)),
                );
                let pill = pill.opacity(1. - selected);
                window.paint_quad(fill(pill_bounds, pill).corner_radii(radius));
            }
            if selected > 0. {
                if let Ok(path) = attached_path(bounds) {
                    window.paint_path(path, wash.opacity(selected));
                }
            }
        },
    )
    .absolute()
    .inset_0()
    .size_full()
}

/// The active tab's outline, clockwise from its left foot: out to the band,
/// up the side, round the top corners, and back down to the right foot.
fn attached_path(bounds: Bounds<Pixels>) -> anyhow::Result<Path> {
    let (left, right) = (bounds.left(), bounds.right());
    let (top, bottom) = (bounds.top(), bounds.bottom());
    let foot = px(FLARE);
    let corner = px(FLARE);
    let mut path = PathBuilder::fill();
    path.move_to(point(left - foot, bottom));
    path.arc_to(
        point(foot, foot),
        px(0.),
        false,
        false,
        point(left, bottom - foot),
    );
    path.line_to(point(left, top + corner));
    path.arc_to(
        point(corner, corner),
        px(0.),
        false,
        true,
        point(left + corner, top),
    );
    path.line_to(point(right - corner, top));
    path.arc_to(
        point(corner, corner),
        px(0.),
        false,
        true,
        point(right, top + corner),
    );
    path.line_to(point(right, bottom - foot));
    path.arc_to(
        point(foot, foot),
        px(0.),
        false,
        false,
        point(right + foot, bottom),
    );
    path.close();
    path.build()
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

/// The strip a run of [`Tab::attached`] tabs sits in. They touch and fill its
/// height, so the caller leaves the room above; it scrolls like [`tab_strip`].
pub(crate) fn attached_strip(
    id: impl Into<ElementId>,
    scroll: &ScrollHandle,
) -> Stateful<gpui::Div> {
    div()
        .id(id.into())
        .h_full()
        .px(px(FLARE))
        .flex()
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
            assert_eq!(active.wash, theme.surface_active, "{id:?}");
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

    /// Pixels of the attached look: the active tab curves out past its own side
    /// into the band, in the band's exact fill, with its top corner rounded off
    /// and nothing painted above the curve.
    #[cfg(target_os = "macos")]
    #[test]
    fn the_active_attached_tab_flows_into_the_band() {
        use gpui::AppContext as _;
        use std::sync::Arc;

        struct Probe(Theme);
        impl gpui::Render for Probe {
            fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
                let theme = &self.0;
                let scroll = ScrollHandle::new();
                // The tab's side is at x = FLARE; its box spans y 4..30.
                div().size_full().bg(theme.background).child(
                    div()
                        .h(px(32.))
                        .w_full()
                        .flex()
                        .flex_col()
                        .child(
                            div().flex_1().min_h_0().pt(px(4.)).child(
                                attached_strip("strip", &scroll).child(
                                    Tab::new("only", "            ")
                                        .active(true)
                                        .attached(false)
                                        .render(theme),
                                ),
                            ),
                        )
                        .child(attached_band(theme)),
                )
            }
        }

        for id in [ThemeId::Orbit, ThemeId::OrbitLight] {
            let theme = Theme::for_id(id);
            let mut cx = gpui::HeadlessAppContext::with_platform(
                Arc::new(gpui::NoopTextSystem::new()),
                Arc::new(crate::assets::Assets),
                gpui_platform::current_headless_renderer,
            );
            let window = cx
                .open_window(gpui::size(px(200.), px(40.)), |_, cx| {
                    cx.set_global(theme);
                    cx.new(|_| Probe(theme))
                })
                .expect("open headless fixture");
            let image = cx
                .capture_screenshot(window.into())
                .expect("Metal readback");
            let at = |x: f32, y: f32| image.get_pixel((x * 2.) as u32, (y * 2.) as u32).0;
            let near = |a: [u8; 4], b: [u8; 4]| a.iter().zip(b).all(|(a, b)| a.abs_diff(b) <= 1);
            let (band, canvas) = (at(150., 31.), at(150., 10.));
            assert!(!near(band, canvas), "{id:?}: the band is visible");
            assert!(near(at(20., 16.), band), "{id:?}: the tab is filled");
            assert!(near(at(7., 29.), band), "{id:?}: the foot meets the band");
            assert!(near(at(7., 15.), canvas), "{id:?}: the side is clean");
            assert!(near(at(8.5, 4.5), canvas), "{id:?}: the corner is round");
        }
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
