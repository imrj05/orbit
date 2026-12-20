//! Conversation scroller — an original, plain-GPUI implementation built on
//! [`gpui::ListState`] (no component library).
//!
//! Provides tail following, append/prepend/splice, item remeasure,
//! scroll-to-row, and a jump-to-latest control when the reader leaves the
//! live edge.
//!
//! GPUI 0.2.2 has no `FollowMode::Tail`; [`ListAlignment::Bottom`] plus a
//! past-the-end `scroll_to` is the equivalent: the last row's bottom stays
//! against the viewport while it grows.

use std::{
    cell::{Cell, RefCell},
    ops::Range,
    rc::Rc,
    time::{Duration, Instant},
};

use gpui::{
    div, linear_color_stop, linear_gradient, prelude::*, px, rems, svg, ElementId, Hsla,
    ListAlignment, ListOffset, ListScrollEvent, ListState, Pixels,
};

use crate::motion::{Lift, LiftExt};
use crate::theme::tokens::{ButtonSize, Radius, StyledExt};
use crate::theme::Theme;
use crate::ui::prelude::{button_frame, icon_button_frame, PressedRamp, TipExt, BUTTON_GROUP};
use crate::ui::style::surface::SurfaceExt;

const LIST_OVERDRAW: f32 = 400.0;

/// How long after a toggle its row counts as just toggled. Not a motion
/// duration: it only has to outlast one, including a slow first frame.
const TOGGLE_WINDOW: Duration = Duration::from_secs(1);

/// Entity-owned scrolling state for the transcript list.
#[derive(Clone)]
pub struct MessageScrollerState {
    list: ListState,
    following_tail: Rc<Cell<bool>>,
    /// First row currently visible in the viewport — the "reader is here"
    /// hint that drives the navigation rail's active tick.
    visible_start: Rc<Cell<usize>>,
    /// New content arrived while the reader was away from the live edge —
    /// the jump-to-latest control says so until they return.
    unread: Rc<Cell<bool>>,
    /// Rows whose height changed but that the list has not been told about
    /// yet. gpui's `splice` leaves a row at 0 px until the next layout, and a
    /// wheel event in that gap computes the scroll range without it: one
    /// notch up while an answer streams snapped the reader back to the live
    /// edge (#204). So [`Self::remeasure_items`] only records the rows, and
    /// [`Self::list_state_for_frame`] applies them right before the list lays
    /// out, where no input can land in between. Structural edits apply it
    /// first, so its row indices are never shifted under it.
    pending_remeasure: Rc<RefCell<Option<Range<usize>>>>,
    /// The scrollable extent the last layout measured, held from the moment a
    /// remeasure is applied until the next frame starts. The rows it
    /// invalidates read as 0 px until the list lays them out, which is after
    /// the same render decides the jump-to-latest control and the rail; with
    /// the streaming answer as most of the transcript, a reader scrolled up
    /// lost both on every heartbeat (PR #221 review).
    extent_before_remeasure: Rc<Cell<Option<Pixels>>>,
    /// The row the reader last opened or closed something in, and when.
    last_toggle: Rc<Cell<Option<(usize, Instant)>>>,
}

impl MessageScrollerState {
    /// Create state for `item_count` rows and enable tail following.
    pub fn new(item_count: usize) -> Self {
        let list = ListState::new(item_count, ListAlignment::Bottom, px(LIST_OVERDRAW));
        let following_tail = Rc::new(Cell::new(true));
        let visible_start = Rc::new(Cell::new(0));
        {
            let following_tail = following_tail.clone();
            let visible_start = visible_start.clone();
            list.set_scroll_handler(move |event: &ListScrollEvent, _, cx| {
                // Bottom alignment: `is_scrolled` means the reader left the tail.
                following_tail.set(!event.is_scrolled);
                visible_start.set(event.visible_range.start);
                cx.refresh_windows();
            });
        }
        Self {
            list,
            following_tail,
            visible_start,
            unread: Rc::new(Cell::new(false)),
            pending_remeasure: Rc::new(RefCell::new(None)),
            extent_before_remeasure: Rc::new(Cell::new(None)),
            last_toggle: Rc::new(Cell::new(None)),
        }
    }

    /// Record that content changed. When the reader is away from the live
    /// edge this flags the jump-to-latest control; while following, it's a
    /// no-op (the content is already in view).
    pub fn note_activity(&self) {
        if !self.is_following_tail() {
            self.unread.set(true);
        }
    }

    /// True when content changed while the reader was scrolled up.
    pub fn has_unread(&self) -> bool {
        self.unread.get()
    }

    /// Whether the reader opened or closed something in row `ix` just now.
    ///
    /// Opened content fades in only when this holds. Rows are rebuilt as they
    /// scroll into view, when another session is shown and while an answer
    /// streams, and none of those is the reader opening something.
    pub fn just_toggled(&self, ix: usize) -> bool {
        self.last_toggle
            .get()
            .is_some_and(|(row, at)| row == ix && at.elapsed() < TOGGLE_WINDOW)
    }

    /// First row currently in view (viewport-top hint for the rail).
    ///
    /// Kept current by the wheel handler and by every programmatic scroll
    /// ([`Self::scroll_to_item`], [`Self::scroll_by`], [`Self::scroll_to_end`],
    /// [`Self::reset`]); gpui only fires the scroll handler for wheel and
    /// scrollbar gestures, so those paths must refresh it by hand or the rail
    /// keeps highlighting the turn the reader left behind.
    pub fn first_visible_index(&self) -> usize {
        self.visible_start.get()
    }

    /// Point the reader hint at `ix` without waiting for the list's scroll
    /// handler — programmatic scrolls never invoke it.
    fn note_visible_start(&self, ix: usize) {
        self.visible_start
            .set(ix.min(self.item_count().saturating_sub(1)));
    }

    /// The list state as it stands, for tests that read offsets. Rendering
    /// uses [`Self::list_state_for_frame`].
    #[cfg(test)]
    pub fn list_state(&self) -> ListState {
        self.list.clone()
    }

    /// The list state for the `list()` element this frame lays out. Applies a
    /// pending remeasure first, so the rows it invalidates are measured in the
    /// same frame — call it from `render`, never from an input handler.
    pub fn list_state_for_frame(&self) -> ListState {
        // The previous frame laid out whatever it applied, so its held extent
        // is no longer needed.
        self.extent_before_remeasure.set(None);
        self.apply_pending_remeasure();
        self.list.clone()
    }

    pub fn item_count(&self) -> usize {
        self.list.item_count()
    }

    /// How far the transcript can scroll, as far as the chrome is concerned:
    /// the list's own figure, or the last layout's while remeasured rows wait
    /// for layout (see `extent_before_remeasure`).
    fn scroll_extent(&self) -> Pixels {
        let live = self.list.max_offset_for_scrollbar().y;
        self.extent_before_remeasure
            .get()
            .map_or(live, |held| held.max(live))
    }

    /// True when the reader has left the live edge and there is room to scroll.
    pub fn is_scrolled_up(&self) -> bool {
        self.scroll_extent() > px(0.) && !self.is_following_tail()
    }

    /// True when the transcript holds more content than the viewport shows
    /// (drives the navigation-rail visibility).
    pub fn is_scrollable(&self) -> bool {
        self.scroll_extent() > px(0.)
    }

    pub fn is_following_tail(&self) -> bool {
        self.following_tail.get()
    }

    /// Reset to `item_count` rows and resume tail following.
    pub fn reset(&self, item_count: usize) {
        self.unread.set(false);
        // A reset remeasures every row anyway, and the old indices may not
        // exist in the new list.
        self.pending_remeasure.borrow_mut().take();
        self.extent_before_remeasure.set(None);
        self.list.reset(item_count);
        self.scroll_to_end();
    }

    /// Replace `old_range` with `count` new rows.
    ///
    /// Returns `false` when the range is outside the current list.
    pub fn splice(&self, old_range: Range<usize>, count: usize) -> bool {
        if !self.valid_range(&old_range) {
            return false;
        }
        self.apply_pending_remeasure();
        self.list.splice(old_range, count);
        self.stick_if_following();
        true
    }

    /// Append `count` rows to the end of the list.
    pub fn append(&self, count: usize) -> bool {
        let item_count = self.item_count();
        self.splice(item_count..item_count, count)
    }

    /// Mark rows in `range` for remeasurement (streaming growth). The list
    /// learns of it on the next frame (see `pending_remeasure`).
    pub fn remeasure_items(&self, range: Range<usize>) -> bool {
        if !self.valid_range(&range) || range.start == range.end {
            return false;
        }
        let mut pending = self.pending_remeasure.borrow_mut();
        *pending = Some(match pending.take() {
            Some(held) => held.start.min(range.start)..held.end.max(range.end),
            None => range,
        });
        true
    }

    /// Tell the list about the rows [`Self::remeasure_items`] recorded.
    fn apply_pending_remeasure(&self) {
        let Some(range) = self.pending_remeasure.borrow_mut().take() else {
            return;
        };
        if !self.valid_range(&range) {
            return;
        }
        // These are the same rows, not replacements. GPUI's splice clears
        // the intra-row offset when the anchor lies in the invalidated range;
        // streaming a tall answer must not move the reader on every delta.
        let anchor = (!self.is_following_tail()).then(|| self.list.logical_scroll_top());
        // Hold the measured extent before the splice zeroes these rows.
        self.extent_before_remeasure.set(Some(self.scroll_extent()));
        let count = range.end - range.start;
        self.list.splice(range, count);
        if let Some(anchor) = anchor {
            self.list.scroll_to(anchor);
        } else {
            self.stick_if_following();
        }
    }

    /// Remeasure one row whose height changed from an expand/collapse, keeping
    /// the transcript exactly where the reader left it.
    ///
    /// While tail-following, a plain remeasure re-pins the list to the bottom
    /// and yanks the growing row out of view. Freeze the live edge into an
    /// explicit item anchor first (which also leaves tail-following, so the
    /// view stops chasing the bottom).
    ///
    /// Either way the anchor is re-applied after the splice: gpui's `splice`
    /// zeroes the offset when the changed row *is* the anchor, which otherwise
    /// snaps that row's top to the viewport top (the "it jumps when I open a
    /// card in the message I'm reading" case). Restoring the captured pair
    /// leaves the row under the reader fixed and lets the card open in place.
    pub fn remeasure_toggle(&self, ix: usize) -> bool {
        self.last_toggle.set(Some((ix, Instant::now())));
        if ix >= self.item_count() {
            return false;
        }
        self.apply_pending_remeasure();
        // Only freeze an anchor when there is content to scroll. A transcript
        // shorter than the viewport is bottom-pinned; materializing an anchor
        // there would snap the whole run to the top.
        let anchor = if self.is_following_tail() {
            if self.is_scrollable() {
                // `logical_scroll_top` reads as past-the-end while following;
                // move back one viewport to turn the visible top item into the
                // anchor.
                let viewport = self.list.viewport_bounds().size.height;
                self.list.scroll_by(-viewport);
                let anchor = self.list.logical_scroll_top();
                if anchor.item_ix < self.item_count() {
                    self.following_tail.set(false);
                    // Programmatic scrolls skip the scroll handler; keep the
                    // rail's "reader is here" hint on the frozen top row.
                    self.visible_start.set(anchor.item_ix);
                    Some(anchor)
                } else {
                    None
                }
            } else {
                None
            }
        } else {
            // Already anchored by the reader's own scroll.
            Some(self.list.logical_scroll_top())
        };

        self.list.splice(ix..ix + 1, 1);
        if let Some(anchor) = anchor {
            self.list.scroll_to(anchor);
        } else {
            self.stick_if_following();
        }
        true
    }

    /// Scroll to the row at `index`, if it exists. Leaves tail following.
    pub fn scroll_to_item(&self, index: usize) -> bool {
        if index >= self.item_count() {
            return false;
        }
        self.following_tail.set(false);
        self.list.scroll_to(ListOffset {
            item_ix: index,
            offset_in_item: px(0.),
        });
        // A programmatic scroll skips the list's handler; without this the
        // rail (and repeated ⌘↑/⌘↓ jumps) would read a stale viewport top.
        self.note_visible_start(index);
        true
    }

    /// Resume tail following and scroll to the latest row.
    pub fn scroll_to_end(&self) {
        self.unread.set(false);
        self.following_tail.set(true);
        self.list.scroll_to(ListOffset {
            item_ix: self.item_count(),
            offset_in_item: px(0.),
        });
        // The live edge is the newest content; a follow-up jump uses the
        // reader hint, so keep it pointing at the tail rather than a stale row.
        self.note_visible_start(self.item_count());
    }

    /// Scroll the transcript by `distance` pixels — positive moves toward the
    /// live edge, negative back through history. Used to chain a wheel event
    /// from a nested scroll area (the "Thought" card) once it bottoms out.
    pub fn scroll_by(&self, distance: Pixels) {
        if distance == px(0.) {
            return;
        }
        // At the tail GPUI's logical offset is past-the-end, a full viewport
        // below the actual scroll top. Clamp that sentinel to the real pixel
        // range before applying a chained wheel delta; otherwise small upward
        // gestures over a Thought card get clamped straight back to the tail.
        let max = self.list.max_offset_for_scrollbar().y;
        let current = (-self.list.scroll_px_offset_for_scrollbar().y).clamp(px(0.), max);
        let target = (current + distance).clamp(px(0.), max);
        if target == max {
            self.scroll_to_end();
        } else {
            self.following_tail.set(false);
            self.list
                .set_offset_from_scrollbar(gpui::point(px(0.), -target));
            // Programmatic scrolling does not invoke the list's scroll handler.
            self.note_visible_start(self.list.logical_scroll_top().item_ix);
        }
    }

    fn stick_if_following(&self) {
        if self.is_following_tail() {
            self.scroll_to_end();
        }
    }

    fn valid_range(&self, range: &Range<usize>) -> bool {
        range.start <= range.end && range.end <= self.item_count()
    }
}

/// Viewport + jump-to-latest chrome around a virtualized `list()`.
pub fn render_scroller(
    state: MessageScrollerState,
    theme: Theme,
    list: impl IntoElement,
) -> impl IntoElement {
    let scrolled_up = state.is_scrolled_up();
    div()
        .id(ElementId::Name("message-scroller".into()))
        .relative()
        .w_full()
        .min_w_0()
        .h_full()
        .min_h_0()
        .overflow_hidden()
        .child(
            div()
                .id(ElementId::Name("message-scroller-viewport".into()))
                .w_full()
                .min_w_0()
                .h_full()
                .min_h_0()
                .child(list),
        )
        .when(scrolled_up, |shell| {
            shell
                .child(render_bottom_fade(theme))
                .child(render_jump_button(state, theme))
        })
}

/// The two colours a scroller edge fades between.
///
/// The page is translucent over a wallpaper, so a fade that ends *opaque* can
/// never match it: every extra layer pulls the strip toward the palette canvas
/// and leaves a darker band with a hard edge right above the composer. With a
/// backdrop pass the strip therefore blends sharp into frosted pixels, without
/// adding a tint that would change the picture's brightness. Without one, the
/// strip falls back to the page's composited appearance
/// ([`Theme::page_appearance`]).
pub(crate) fn fade_stops(theme: Theme) -> (Hsla, Hsla) {
    match theme.glass_sigma() {
        Some(_) => {
            let clear = theme.background.opacity(0.);
            (clear, clear)
        }
        None => {
            let page = theme.page_appearance();
            (page.opacity(0.), page)
        }
    }
}

fn render_bottom_fade(theme: Theme) -> gpui::Stateful<gpui::Div> {
    let (clear, end) = fade_stops(theme);
    let fade = div()
        .id(ElementId::Name("message-scroller-fade".into()))
        .absolute()
        .left_0()
        .right_0()
        .bottom_0()
        .h(rems(3.))
        .bg(linear_gradient(
            180.,
            linear_color_stop(clear, 0.),
            linear_color_stop(end, 1.),
        ));
    match theme.glass_sigma() {
        // The marker paints no border. It smoothly mixes sharp into frosted
        // backdrop over the strip's original bounds, avoiding a hard blur onset.
        Some(sigma) => fade
            .border_1()
            .border_color(gpui::backdrop_blur_fade_marker(sigma)),
        None => fade,
    }
}

fn render_jump_button(state: MessageScrollerState, theme: Theme) -> impl IntoElement {
    let theme = theme.for_floating();
    // Content arrived while the reader was scrolled up: the round jump
    // affordance grows a "New activity" label so the stream's continued
    // progress is visible from anywhere in the transcript.
    let unread = state.has_unread();
    let button = div()
        .id(ElementId::Name("message-scroller-jump".into()))
        .debug_selector(|| "message-scroller-jump".to_string())
        .group(BUTTON_GROUP);
    let button = if unread {
        // Bespoke: the labelled form of the same floating, frosted jump control as its icon twin.
        button_frame(button, &theme, ButtonSize::Large)
    } else {
        // Bespoke: a floating, frosted, fully round control over the
        // transcript, with its own elevation; not a toolbar icon button.
        icon_button_frame(button, &theme, ButtonSize::Large)
    };
    div()
        .id(ElementId::Name("message-scroller-jump-layer".into()))
        .absolute()
        .left_0()
        .right_0()
        .bottom(px(8.))
        .w_full()
        .flex()
        .justify_center()
        .child(
            // Keep the floating control distinct from the transcript and
            // center the arrow in its own stable icon box.
            button
                .relative()
                .elevation_2_borderless(&theme)
                .frosted_floating_card(&theme, theme.border_strong, Radius::Full.px(&theme))
                .rounded_full()
                .tip(tr!("message_scroller.jump_to_latest"))
                .cursor_pointer()
                .lift(&theme, Lift::state(&theme))
                .pressed_state(&theme, PressedRamp::Wash)
                .on_click(move |_, _, cx| {
                    state.scroll_to_end();
                    cx.refresh_windows();
                })
                .child(
                    div()
                        .debug_selector(|| "message-scroller-jump-icon".to_string())
                        .flex_none()
                        .size(ButtonSize::Large.icon_size().px(&theme))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(
                            // No optical nudge: `arrow-down.svg` is drawn on
                            // its 24×24 box's centre (shaft at x 12, y 5–19),
                            // so the box's centre is the arrow's. A 1px
                            // up-left nudge here used to pull it visibly off
                            // the ring's centre.
                            svg()
                                .debug_selector(|| "message-scroller-jump-arrow".to_string())
                                .path("icons/arrow-down.svg")
                                .size_full()
                                .text_color(theme.text_primary),
                        ),
                )
                .when(unread, |button| {
                    button.child(
                        div()
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(theme.text_primary)
                            .child(tr!("message_scroller.new_activity")),
                    )
                }),
        )
}

#[cfg(test)]
mod tests {
    // Exercise the actual Metal pipeline, including its opaque-quad prepass.
    #[cfg(target_os = "macos")]
    #[test]
    #[ignore = "requires a Metal device"]
    fn metal_backdrop_blurs_only_earlier_draws() -> anyhow::Result<()> {
        use gpui::{point, size, Bounds, ContentMask, DevicePixels, Quad, ScaledPixels, Scene};

        let mut renderer = gpui_platform::current_headless_renderer()?.unwrap();
        let extent = size(DevicePixels(64), DevicePixels(64));
        let rect = |x, width| Bounds {
            origin: point(ScaledPixels(x), ScaledPixels(0.)),
            size: size(ScaledPixels(width), ScaledPixels(64.)),
        };
        let full = rect(0., 64.);
        let base = Quad {
            bounds: full,
            content_mask: ContentMask { bounds: full },
            ..Default::default()
        };
        for fade in [false, true] {
            let mut scene = Scene::default();
            scene.insert_primitive(Quad { background: gpui::black().into(), ..base });
            scene.insert_primitive(Quad {
                bounds: rect(32., 32.),
                background: gpui::white().into(),
                ..base
            });
            scene.push_layer();
            scene.insert_primitive(Quad {
                border_color: if fade {
                    gpui::backdrop_blur_fade_marker(4.)
                } else {
                    gpui::backdrop_blur_marker(4.)
                },
                ..base
            });
            scene.insert_primitive(Quad {
                bounds: rect(8., 4.),
                background: gpui::white().into(),
                ..base
            });
            scene.pop_layer();
            scene.finish();
            let image = renderer.render_scene_to_image(&scene, extent)?;
            let red = |x, y| image.get_pixel(x, y)[0];
            assert!(red(7, 60) < 5 && red(8, 60) > 250, "foreground leaked into glass");
            assert!((50..200).contains(&red(31, 60)), "expected a softened edge");
            assert_eq!(red(31, 3) < 10, fade);
        }
        Ok(())
    }

    use super::*;

    /// The transcript's bottom fade must never print a band the page does not
    /// have. Over a wallpaper the page is translucent, so an opaque stop is
    /// always different from the page beside it. With a backdrop pass the strip
    /// frosts instead, without a palette wash changing the picture's brightness.
    /// Without one it falls back to the page's composited appearance.
    #[test]
    fn the_scroller_fade_matches_the_page_instead_of_printing_a_band() {
        use crate::theme::{SurfaceTreatment, ThemeId};

        let plain = Theme::for_id(ThemeId::OrbitOnyx);
        let (clear, end) = fade_stops(plain);
        assert_eq!(clear.a, 0., "the near stop is fully cleared");
        assert_eq!(
            end, plain.surface,
            "no wallpaper: the workspace card's fill is the page, not the window canvas"
        );

        let page: gpui::Hsla = gpui::Rgba {
            r: 0.09,
            g: 0.1,
            b: 0.14,
            a: 1.,
        }
        .into();
        let frosted = plain.with_wallpaper(SurfaceTreatment {
            active: true,
            full_window: true,
            glass: true,
            card_alpha: 0.65,
            panel_alpha: 0.88,
            page: Some(page),
            ..SurfaceTreatment::OPAQUE
        });
        let (clear, end) = fade_stops(frosted);
        assert_eq!(clear.a, 0.);
        assert_eq!(end.a, 0., "the frost adds no palette tint");
        let mut edge = render_bottom_fade(frosted);
        assert_eq!(
            edge.style().border_color,
            frosted.glass_sigma().map(gpui::backdrop_blur_fade_marker),
            "the edge must fade blur coverage, not just its background tint"
        );

        let unfrosted = frosted.with_wallpaper(SurfaceTreatment {
            glass: false,
            ..frosted.wallpaper
        });
        let (_, end) = fade_stops(unfrosted);
        assert_eq!(end, unfrosted.page_appearance());
        assert_eq!(end.a, 1., "without a backdrop pass it has to cover");
        assert_eq!(render_bottom_fade(unfrosted).style().border_color, None);
    }

    #[test]
    fn frosted_scroller_edge_preserves_wallpaper_brightness_in_every_palette() {
        use crate::theme::{SurfaceTreatment, ThemeId};

        for id in ThemeId::ALL {
            let plain = Theme::for_id(id);
            for page in [gpui::black(), gpui::white()] {
                let frosted = plain.with_wallpaper(SurfaceTreatment {
                    active: true,
                    full_window: true,
                    glass: true,
                    panel_alpha: 0.88,
                    page: Some(page),
                    ..SurfaceTreatment::OPAQUE
                });
                let (clear, end) = fade_stops(frosted);
                assert_eq!(clear.a, 0.);
                assert_eq!(
                    end.a, 0.,
                    "{id:?}: frost must mix sharp/soft pixels, not dim or tint the wallpaper"
                );
                let fallback = frosted.with_wallpaper(SurfaceTreatment {
                    glass: false,
                    ..frosted.wallpaper
                });
                assert_eq!(fade_stops(fallback).1, page);
            }
        }
    }

    struct JumpProbe(MessageScrollerState);

    impl gpui::Render for JumpProbe {
        fn render(
            &mut self,
            _: &mut gpui::Window,
            _: &mut gpui::Context<Self>,
        ) -> impl IntoElement {
            div().size_full().relative().child(render_jump_button(
                self.0.clone(),
                Theme::for_id(crate::theme::ThemeId::OrbitOnyx),
            ))
        }
    }

    #[gpui::test]
    fn jump_control_and_arrow_are_centered_in_the_transcript(cx: &mut gpui::TestAppContext) {
        let cx = cx.add_empty_window();
        let probe = cx.update(|_, cx| cx.new(|_| JumpProbe(MessageScrollerState::new(1))));
        let _ = cx.draw(
            gpui::point(px(0.), px(0.)),
            gpui::size(px(600.), px(400.)),
            |_, _| div().size_full().child(probe.clone()),
        );
        let button = cx
            .debug_bounds("message-scroller-jump")
            .expect("jump button");
        let icon = cx
            .debug_bounds("message-scroller-jump-icon")
            .expect("jump icon");
        let center = |origin: Pixels, size: Pixels| origin + size / 2.;
        assert_eq!(center(button.origin.x, button.size.width), px(300.));
        assert_eq!(
            center(icon.origin.x, icon.size.width),
            center(button.origin.x, button.size.width)
        );
        assert_eq!(
            center(icon.origin.y, icon.size.height),
            center(button.origin.y, button.size.height)
        );
        // The glyph itself sits on the ring's centre too, not nudged off it.
        let arrow = cx
            .debug_bounds("message-scroller-jump-arrow")
            .expect("jump arrow");
        assert_eq!(
            center(arrow.origin.x, arrow.size.width),
            center(button.origin.x, button.size.width)
        );
        assert_eq!(
            center(arrow.origin.y, arrow.size.height),
            center(button.origin.y, button.size.height)
        );
    }

    type RowHeights = Rc<std::cell::RefCell<std::collections::HashMap<usize, f32>>>;

    /// A bottom-aligned transcript standing in for real message rows: each row
    /// is 40 px unless `heights` gives it a taller one, which is how an opened
    /// thinking/tool card changes a row's size.
    struct TranscriptProbe {
        state: MessageScrollerState,
        heights: RowHeights,
    }

    impl gpui::Render for TranscriptProbe {
        fn render(
            &mut self,
            _: &mut gpui::Window,
            _: &mut gpui::Context<Self>,
        ) -> impl gpui::IntoElement {
            let heights = self.heights.clone();
            crate::ui::list::virtual_list(self.state.list_state_for_frame(), move |ix, _, _| {
                let height = heights.borrow().get(&ix).copied().unwrap_or(40.);
                gpui::div()
                    .id(gpui::ElementId::NamedInteger("probe-row".into(), ix as u64))
                    .debug_selector(move || format!("probe-row-{ix}"))
                    .w_full()
                    .h(px(height))
                    .child(format!("row {ix}"))
                    .into_any_element()
            })
            .w_full()
        }
    }

    /// Open a probe at a 600×400 window and return its first painted frame.
    fn draw_probe(
        cx: &mut gpui::VisualTestContext,
        probe: &gpui::Entity<TranscriptProbe>,
    ) -> gpui::Size<gpui::Pixels> {
        let space = gpui::size(px(600.), px(400.));
        let origin = gpui::point(px(0.), px(0.));
        let _ = cx.draw(origin, space, |_, _| {
            gpui::div().size_full().child(probe.clone())
        });
        space
    }

    fn wheel(cx: &mut gpui::VisualTestContext, dy: f32) {
        cx.simulate_event(gpui::ScrollEvent {
            position: gpui::point(px(300.), px(200.)),
            delta: gpui::ScrollDelta::Pixels(gpui::point(px(0.), px(dy))),
            ..Default::default()
        });
    }

    /// Guard: one small notch moves a tail-following reader off the live edge.
    /// (`StateInner::scroll` clamps the past-the-end tail to the real maximum
    /// first; this harness repaints between events, which normalizes the
    /// anchor, so it does not reproduce the original overshoot by itself.)
    #[gpui::test]
    fn one_wheel_notch_leaves_the_tail(cx: &mut gpui::TestAppContext) {
        let state = MessageScrollerState::new(40);
        let heights: RowHeights =
            Rc::new(std::cell::RefCell::new(std::collections::HashMap::new()));
        let cx = cx.add_empty_window();
        let probe = cx.update(|_, cx| {
            cx.new(|_| TranscriptProbe {
                state: state.clone(),
                heights: heights.clone(),
            })
        });
        // Follow the tail the way the transcript does: a past-the-end anchor.
        state.scroll_to_end();
        draw_probe(cx, &probe);
        assert!(state.is_following_tail());

        wheel(cx, 20.);
        draw_probe(cx, &probe);
        assert!(
            !state.is_following_tail(),
            "a 20px notch moves the reader off the live edge"
        );
    }

    /// Guard: after "Jump to latest", scrolling down keeps the reader on the
    /// live edge. (The list's wheel listener now reads the live offset per
    /// event instead of replaying the gesture onto the offset from its first
    /// paint; the replay needs a frame that reuses the listener without a
    /// repaint, which this harness cannot produce.)
    #[gpui::test]
    fn a_wheel_event_after_jumping_to_latest_does_not_replay_the_gesture(
        cx: &mut gpui::TestAppContext,
    ) {
        let state = MessageScrollerState::new(40);
        let heights: RowHeights =
            Rc::new(std::cell::RefCell::new(std::collections::HashMap::new()));
        let cx = cx.add_empty_window();
        let probe = cx.update(|_, cx| {
            cx.new(|_| TranscriptProbe {
                state: state.clone(),
                heights: heights.clone(),
            })
        });
        draw_probe(cx, &probe);

        wheel(cx, 300.);
        assert!(!state.is_following_tail());
        // Jump to latest without a repaint in between: the same listener
        // handles the next event.
        state.scroll_to_end();
        assert!(state.is_following_tail());

        wheel(cx, -20.);
        draw_probe(cx, &probe);
        assert!(
            state.is_following_tail(),
            "scrolling down at the bottom keeps the reader on the live edge"
        );
    }

    /// Expanding a card while tail-following must not re-pin the list to the
    /// bottom: the row under the reader stays put and the card grows below it.
    #[gpui::test]
    fn remeasure_toggle_keeps_the_reader_anchored(cx: &mut gpui::TestAppContext) {
        let state = MessageScrollerState::new(40);
        let heights: RowHeights =
            Rc::new(std::cell::RefCell::new(std::collections::HashMap::new()));
        let cx = cx.add_empty_window();
        let probe = cx.update(|_, cx| {
            cx.new(|_| TranscriptProbe {
                state: state.clone(),
                heights: heights.clone(),
            })
        });
        draw_probe(cx, &probe);
        let before = cx.debug_bounds("probe-row-30").expect("row 30 visible");
        assert!(state.is_following_tail(), "starts at the live edge");

        heights.borrow_mut().insert(38, 500.);
        state.remeasure_toggle(38);
        draw_probe(cx, &probe);

        assert!(
            !state.is_following_tail(),
            "toggling leaves tail-following so the view holds still"
        );
        let after = cx
            .debug_bounds("probe-row-30")
            .expect("row 30 still visible");
        assert_eq!(
            after.top(),
            before.top(),
            "the row under the reader did not move"
        );
    }

    /// The failing shape: the changed row is itself the row pinned to the top
    /// of the viewport. gpui's splice zeroes that row's scroll offset, so the
    /// anchor has to be re-applied or the row's top snaps to the viewport top.
    #[gpui::test]
    fn remeasure_toggle_holds_a_pinned_row_that_is_itself_toggled(cx: &mut gpui::TestAppContext) {
        let state = MessageScrollerState::new(40);
        let heights: RowHeights =
            Rc::new(std::cell::RefCell::new(std::collections::HashMap::new()));
        // A tall row 29 sits under the viewport top (offset 420), with rows
        // 30..39 (30 px each) beneath it so the anchor holds while it grows.
        heights.borrow_mut().insert(29, 520.);
        for ix in 30..40 {
            heights.borrow_mut().insert(ix, 30.);
        }
        let cx = cx.add_empty_window();
        let probe = cx.update(|_, cx| {
            cx.new(|_| TranscriptProbe {
                state: state.clone(),
                heights: heights.clone(),
            })
        });
        draw_probe(cx, &probe);
        let before = cx
            .debug_bounds("probe-row-29")
            .expect("row 29 is the pinned row");
        assert!(before.top() < px(0.), "row 29 is scrolled under the top");

        heights.borrow_mut().insert(29, 700.);
        state.remeasure_toggle(29);
        draw_probe(cx, &probe);

        let after = cx.debug_bounds("probe-row-29").expect("row 29 visible");
        assert_eq!(
            after.top(),
            before.top(),
            "toggling the pinned row keeps its offset instead of snapping to the top"
        );
    }

    /// A run shorter than the viewport stays bottom-pinned through a toggle —
    /// freezing an anchor would snap it to the top of the panel.
    #[gpui::test]
    fn remeasure_toggle_keeps_a_short_run_bottom_pinned(cx: &mut gpui::TestAppContext) {
        let state = MessageScrollerState::new(5);
        let heights: RowHeights =
            Rc::new(std::cell::RefCell::new(std::collections::HashMap::new()));
        let cx = cx.add_empty_window();
        let probe = cx.update(|_, cx| {
            cx.new(|_| TranscriptProbe {
                state: state.clone(),
                heights: heights.clone(),
            })
        });
        draw_probe(cx, &probe);
        let before = cx.debug_bounds("probe-row-4").expect("row 4 visible");

        heights.borrow_mut().insert(4, 200.);
        state.remeasure_toggle(4);
        draw_probe(cx, &probe);

        assert!(
            state.is_following_tail(),
            "a run that still fits stays at the live edge"
        );
        let after = cx.debug_bounds("probe-row-4").expect("row 4 visible");
        assert_eq!(
            after.bottom(),
            before.bottom(),
            "the run stays pinned to the bottom of the panel"
        );
    }

    #[gpui::test]
    fn streaming_preserves_the_readers_offset_inside_the_live_row(cx: &mut gpui::TestAppContext) {
        let state = MessageScrollerState::new(3);
        let heights: RowHeights =
            Rc::new(std::cell::RefCell::new(std::collections::HashMap::new()));
        heights.borrow_mut().insert(2, 1200.);
        let cx = cx.add_empty_window();
        let probe = cx.update(|_, cx| {
            cx.new(|_| TranscriptProbe {
                state: state.clone(),
                heights: heights.clone(),
            })
        });
        draw_probe(cx, &probe);
        cx.simulate_event(gpui::ScrollEvent {
            position: gpui::point(px(300.), px(200.)),
            delta: gpui::ScrollDelta::Pixels(gpui::point(px(0.), px(150.))),
            ..Default::default()
        });
        draw_probe(cx, &probe);
        assert!(!state.is_following_tail());
        let before = state.list_state().logical_scroll_top();
        assert_eq!(before.item_ix, 2);
        assert!(before.offset_in_item > px(0.));
        let top = cx.debug_bounds("probe-row-2").unwrap().top();

        for height in [1300., 1450., 1600.] {
            heights.borrow_mut().insert(2, height);
            assert!(state.remeasure_items(2..3));
            state.note_activity();
            draw_probe(cx, &probe);
            assert_eq!(
                state.list_state().logical_scroll_top().offset_in_item,
                before.offset_in_item
            );
            assert_eq!(cx.debug_bounds("probe-row-2").unwrap().top(), top);
            assert!(!state.is_following_tail());
            assert!(state.has_unread());
        }

        state.scroll_to_end();
        heights.borrow_mut().insert(2, 1800.);
        state.remeasure_items(2..3);
        draw_probe(cx, &probe);
        assert!(state.is_following_tail());
        assert!(!state.has_unread());
        assert_eq!(cx.debug_bounds("probe-row-2").unwrap().bottom(), px(400.));
    }

    #[gpui::test]
    fn streaming_and_appending_below_history_keep_the_visible_row_fixed(
        cx: &mut gpui::TestAppContext,
    ) {
        let state = MessageScrollerState::new(40);
        let heights: RowHeights =
            Rc::new(std::cell::RefCell::new(std::collections::HashMap::new()));
        let cx = cx.add_empty_window();
        let probe = cx.update(|_, cx| {
            cx.new(|_| TranscriptProbe {
                state: state.clone(),
                heights: heights.clone(),
            })
        });
        draw_probe(cx, &probe);
        state.scroll_to_item(20);
        draw_probe(cx, &probe);
        let before = cx.debug_bounds("probe-row-20").unwrap();

        heights.borrow_mut().insert(39, 1200.);
        state.remeasure_items(39..40);
        state.append(1);
        state.note_activity();
        draw_probe(cx, &probe);

        assert_eq!(cx.debug_bounds("probe-row-20").unwrap().top(), before.top());
        assert!(!state.is_following_tail());
        assert!(state.has_unread());
    }

    #[gpui::test]
    fn chained_scroll_leaves_the_tail_and_resumes_following_at_the_bottom(
        cx: &mut gpui::TestAppContext,
    ) {
        let state = MessageScrollerState::new(3);
        let heights: RowHeights =
            Rc::new(std::cell::RefCell::new(std::collections::HashMap::new()));
        heights.borrow_mut().insert(2, 1200.);
        let cx = cx.add_empty_window();
        let probe = cx.update(|_, cx| {
            cx.new(|_| TranscriptProbe {
                state: state.clone(),
                heights: heights.clone(),
            })
        });
        draw_probe(cx, &probe);
        let bottom = cx.debug_bounds("probe-row-2").unwrap();

        // A small residual from a nested Thought card must move immediately,
        // not require a single gesture larger than the viewport.
        state.scroll_by(px(-20.));
        draw_probe(cx, &probe);
        assert!(!state.is_following_tail());
        assert_eq!(
            cx.debug_bounds("probe-row-2").unwrap().top(),
            bottom.top() + px(20.)
        );
        assert_eq!(state.first_visible_index(), 2);
        state.note_activity();

        state.scroll_by(px(20.));
        draw_probe(cx, &probe);
        assert!(state.is_following_tail());
        assert!(!state.has_unread());
        assert_eq!(cx.debug_bounds("probe-row-2").unwrap().top(), bottom.top());
    }

    /// Issue #204: scrolling up while a run streams jumped around. The
    /// heartbeat remeasures the streaming row, which leaves it unmeasured (0 px
    /// in the list's height sum) until the next frame; a wheel event landing in
    /// that gap computed the scroll range without the answer being read. One
    /// notch must move the reader by one notch, whatever the heartbeat did.
    #[gpui::test]
    fn a_wheel_notch_between_a_remeasure_and_the_next_frame_moves_one_notch(
        cx: &mut gpui::TestAppContext,
    ) {
        let state = MessageScrollerState::new(40);
        let heights: RowHeights =
            Rc::new(std::cell::RefCell::new(std::collections::HashMap::new()));
        // The streaming answer: the last row, taller than the viewport.
        heights.borrow_mut().insert(39, 1200.);
        let cx = cx.add_empty_window();
        let probe = cx.update(|_, cx| {
            cx.new(|_| TranscriptProbe {
                state: state.clone(),
                heights: heights.clone(),
            })
        });
        draw_probe(cx, &probe);

        // The reader scrolls up into the answer they are reading.
        wheel(cx, 300.);
        draw_probe(cx, &probe);
        assert!(!state.is_following_tail());
        let before = cx.debug_bounds("probe-row-39").unwrap().top();

        for step in 1..=3 {
            // The heartbeat grows the answer and remeasures it…
            heights.borrow_mut().insert(39, 1200. + 40. * step as f32);
            state.remeasure_items(39..40);
            // …and a wheel notch arrives before the next frame lays it out.
            wheel(cx, 20.);
            draw_probe(cx, &probe);
            assert!(
                !state.is_following_tail(),
                "step {step}: scrolling up must not snap back to the live edge"
            );
            assert_eq!(
                cx.debug_bounds("probe-row-39").unwrap().top(),
                before + px(20. * step as f32),
                "step {step}: one 20px notch moves the answer down by 20px"
            );
        }
    }

    /// PR #221 review: applying a remeasure leaves the streaming row at 0 px
    /// until layout, and the jump-to-latest control is decided in the same
    /// render. When that row is most of the transcript, a reader scrolled up
    /// lost the control (and the fade) on every heartbeat.
    #[gpui::test]
    fn the_jump_control_stays_while_a_remeasure_is_applied(cx: &mut gpui::TestAppContext) {
        let state = MessageScrollerState::new(3);
        let heights: RowHeights =
            Rc::new(std::cell::RefCell::new(std::collections::HashMap::new()));
        // Two short rows and the streaming answer, which is nearly all of it.
        heights.borrow_mut().insert(2, 1200.);
        let cx = cx.add_empty_window();
        let probe = cx.update(|_, cx| {
            cx.new(|_| TranscriptProbe {
                state: state.clone(),
                heights: heights.clone(),
            })
        });
        draw_probe(cx, &probe);
        wheel(cx, 300.);
        draw_probe(cx, &probe);
        assert!(state.is_scrolled_up(), "the reader left the live edge");

        heights.borrow_mut().insert(2, 1240.);
        state.remeasure_items(2..3);
        // What the transcript's render does: build the list for this frame,
        // then decide the jump control.
        let _ = state.list_state_for_frame();
        assert!(
            state.is_scrolled_up(),
            "a row waiting for layout must not hide the jump control"
        );
        assert!(state.is_scrollable());

        draw_probe(cx, &probe);
        assert!(state.is_scrolled_up());
    }

    /// The remembered extent is the last layout's, so a transcript that really
    /// shrank stops reporting room to scroll once it is laid out again.
    #[gpui::test]
    fn the_remembered_extent_follows_the_next_layout(cx: &mut gpui::TestAppContext) {
        let state = MessageScrollerState::new(3);
        let heights: RowHeights =
            Rc::new(std::cell::RefCell::new(std::collections::HashMap::new()));
        heights.borrow_mut().insert(2, 1200.);
        let cx = cx.add_empty_window();
        let probe = cx.update(|_, cx| {
            cx.new(|_| TranscriptProbe {
                state: state.clone(),
                heights: heights.clone(),
            })
        });
        draw_probe(cx, &probe);
        assert!(state.is_scrollable());

        heights.borrow_mut().insert(2, 40.);
        state.remeasure_items(2..3);
        draw_probe(cx, &probe);
        draw_probe(cx, &probe);
        assert!(
            !state.is_scrollable(),
            "three 40px rows fit a 400px viewport"
        );
    }

    #[test]
    fn programmatic_scroll_updates_the_viewport_hint() {
        let state = MessageScrollerState::new(40);
        assert_eq!(state.first_visible_index(), 0);
        // A rail tick / ⌘↑ jump moves the reader hint without a wheel event.
        assert!(state.scroll_to_item(12));
        assert!(!state.is_following_tail());
        assert_eq!(state.first_visible_index(), 12);
        // A second jump from the same state must advance the hint, so
        // repeated keyboard jumps keep walking instead of re-reading row 12.
        assert!(state.scroll_to_item(30));
        assert_eq!(state.first_visible_index(), 30);
        // Resuming the tail repoints the hint at the newest content.
        state.scroll_to_end();
        assert!(state.is_following_tail());
        assert_eq!(state.first_visible_index(), 39);
        // A refused scroll must not move the hint.
        assert!(!state.scroll_to_item(40));
        assert_eq!(state.first_visible_index(), 39);
    }

    #[test]
    fn state_starts_following_tail() {
        let state = MessageScrollerState::new(3);
        assert_eq!(state.item_count(), 3);
        assert!(state.is_following_tail());
        assert!(!state.is_scrolled_up());
    }

    #[test]
    fn append_prepend_splice_and_reset() {
        let state = MessageScrollerState::new(3);
        assert!(state.append(2));
        assert_eq!(state.item_count(), 5);
        assert!(state.splice(0..0, 1));
        assert_eq!(state.item_count(), 6);
        assert!(!state.splice(5..7, 0));
        assert!(state.remeasure_items(0..6));
        assert!(!state.remeasure_items(6..7));
        assert!(state.scroll_to_item(2));
        assert!(!state.is_following_tail());
        assert!(!state.scroll_to_item(6));
        state.scroll_to_end();
        assert!(state.is_following_tail());
        state.reset(2);
        assert_eq!(state.item_count(), 2);
        assert!(state.is_following_tail());
    }
}
