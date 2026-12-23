//! Real Metal readback without app startup or user state. GPUI's no-op text
//! system measures synthetic labels but doesn't rasterize glyphs; sample surfaces,
//! edges and geometry, not typography.

use std::sync::Arc;

use gpui::{
    div, px, rgb, size, AppContext, Context, Entity, HeadlessAppContext, Hsla, InteractiveElement,
    IntoElement, NoopTextSystem, ParentElement, Pixels, Render, Rgba, Styled, Window,
};

use crate::ui::{
    button::{Button, ButtonVariant},
    confirm::ConfirmPrompt,
    row::{nav_row, nav_row_fill, NavRowHeight},
    switch::switch,
};
use crate::{
    app::OrbitApp,
    composer::ComposerInput,
    theme::{tokens::ButtonSize, MotionPreference, Theme, ThemeId},
    transcript_view::user_message_bubble,
};

struct Controls(Theme);

impl Render for Controls {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let theme = &self.0;
        div()
            .size_full()
            .bg(theme.background)
            .flex()
            .items_center()
            .p(px(8.))
            .gap(px(8.))
            .child(
                Button::new("primary", ButtonVariant::Primary)
                    .size(ButtonSize::Large)
                    .render(theme)
                    .w(px(64.)),
            )
            .child(switch("off", "Off", false, theme, |_, _| {}))
            .child(switch("on", "On", true, theme, |_, _| {}))
    }
}

/// Readback of one headless render, at 2x device resolution.
struct Probe {
    theme: Theme,
    image: image::RgbaImage,
}

impl Probe {
    /// Every device pixel of a logical pixel is exactly `color`.
    fn at(&self, x: u32, y: u32, color: Hsla) {
        self.within(x, y, color, 1);
    }

    /// [`Self::at`] with room for `steps` of 8-bit rounding: a translucent edge
    /// over a translucent fill is rounded once per layer.
    fn within(&self, x: u32, y: u32, color: Hsla, steps: u8) {
        let expected = u32::from(Rgba::from(color)).to_be_bytes();
        for dx in 0..2 {
            for dy in 0..2 {
                let actual = self.image.get_pixel(x * 2 + dx, y * 2 + dy).0;
                assert!(
                    actual.iter().zip(expected).all(|(a, b)| a.abs_diff(b) <= steps),
                    "{:?} {:?} at ({x}, {y}): expected {expected:?}, got {actual:?}",
                    self.theme.theme_id, self.theme.ui.motion
                );
            }
        }
    }
}

fn capture<V: Render + 'static>(
    theme: Theme,
    width: u32,
    height: u32,
    build: impl FnOnce(Theme, &mut gpui::App) -> V,
) -> Probe {
    let mut cx = HeadlessAppContext::with_platform(
        Arc::new(NoopTextSystem::new()),
        Arc::new(crate::assets::Assets),
        gpui_platform::current_headless_renderer,
    );
    let window = cx
        .open_window(size(px(width as f32), px(height as f32)), |_, cx| {
            cx.set_global(theme);
            let view = build(theme, cx);
            cx.new(|_| view)
        })
        .expect("open headless fixture");
    let image = cx
        .capture_screenshot(window.into())
        .expect("Metal readback");

    // GPUI's test window is 2x. Check all four samples per logical pixel,
    // allowing one channel step for float conversion and GPU rounding.
    assert_eq!(image.dimensions(), (width * 2, height * 2));
    Probe { theme, image }
}

fn check_controls(mut theme: Theme) {
    theme.ui.motion = MotionPreference::Reduced;
    let probe = capture(theme, 166, 48, |theme, _| Controls(theme));
    // The 64×32 action has rounded corners and a clear gap before the switches.
    probe.at(8, 8, theme.background);
    probe.at(40, 9, theme.action);
    probe.at(40, 38, theme.action);
    // Past the contact shadow a light palette adds.
    probe.at(40, 46, theme.background);
    probe.at(75, 24, theme.background);
    // Each 30×18 track shows its own fill opposite the knob.
    let knob_off = if theme.has_ink_states() { theme.accent_fg } else { theme.background };
    probe.at(89, 24, knob_off);
    probe.at(104, 24, theme.border_control());
    probe.at(125, 24, theme.accent);
    probe.at(139, 24, theme.accent_fg);
}

#[test]
fn shared_controls_in_every_palette() {
    for id in ThemeId::ALL {
        check_controls(Theme::for_id(id));
    }
}

struct ChatSurfaces {
    theme: Theme,
    input: Entity<ComposerInput>,
}

impl Render for ChatSurfaces {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let theme = self.theme;
        let session = |name: &'static str, selected, cursor| {
            crate::motion::hover(
                nav_row(div().id(name), &theme, NavRowHeight::Item).child(name),
                name,
                &theme,
                nav_row_fill(&theme, selected, cursor),
            )
        };
        let prompt = "Review the changes";
        div()
            .size_full()
            .flex()
            .bg(theme.background)
            .child(
                div()
                    .w(px(160.))
                    .h_full()
                    .bg(theme.surface)
                    .flex()
                    .flex_col()
                    .p(px(8.))
                    .gap(px(4.))
                    .child(session("Open", true, false))
                    .child(session("Cursor", false, true))
                    .child(session("Idle", false, false)),
            )
            .child(
                div()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .items_end()
                    .p(px(16.))
                    .gap(px(24.))
                    .child(user_message_bubble(prompt, theme, None).child(prompt))
                    .child(
                        OrbitApp::composer_frame(&theme.for_composer(false), false)
                            .p(px(12.))
                            .child(self.input.clone()),
                    ),
            )
    }
}

#[test]
fn sidebar_navigation_transcript_bubble_and_composer_in_every_palette() {
    for (id, motion) in ThemeId::ALL.into_iter().flat_map(|id| {
        [MotionPreference::Full, MotionPreference::Reduced].map(|motion| (id, motion))
    }) {
        let mut theme = Theme::for_id(id);
        theme.ui.motion = motion;
        let probe = capture(theme, 480, 180, |theme, cx| ChatSurfaces {
            theme,
            input: cx.new(|cx| ComposerInput::new(cx).with_text("Add a test")),
        });
        // 32px sidebar items, clear corners, 4px gaps, and a flush pane seam.
        probe.at(8, 8, theme.surface);
        probe.at(80, 10, theme.surface.blend(theme.session_wash()));
        probe.at(80, 38, theme.surface.blend(theme.session_wash()));
        probe.at(80, 42, theme.surface);
        probe.at(80, 58, theme.surface.blend(theme.hover_wash()));
        probe.at(80, 86, theme.surface);
        probe.at(159, 22, theme.surface);
        probe.at(160, 22, theme.background);
        // The sent bubble is right-aligned, rounded; the Orbit pair outlines it.
        let bubble = theme
            .background
            .blend(theme.inspector_fill(theme.surface_elevated));
        probe.at(200, 30, theme.background);
        probe.at(463, 16, theme.background);
        probe.at(420, 18, bubble);
        probe.at(460, 34, bubble);
        probe.at(464, 34, theme.background);
        // The composer's frame spans the column behind a quiet divider.
        let edge = theme.hairline_subtle();
        let face = theme
            .background
            .blend(theme.composer_frame_fill());
        // On glass the outer border carries the blur marker; the hairline
        // is an inset child. An opaque composer paints its border directly.
        let inset = u32::from(theme.floating_glass_sigma().is_some());
        // The composer's frame is one solid pixel of translucent ink.
        probe.within(176 + inset, 100, face.blend(edge), 2);
        probe.at(320, 100, face);
        probe.at(320, 122, face);
        probe.within(463 - inset, 100, face.blend(edge), 2);
    }
}

struct Confirmation(Theme);

impl Render for Confirmation {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full().bg(self.0.background).child(
            ConfirmPrompt::new("remove", "Remove this folder?")
                .body("Files stay on disk.")
                .cancel_label("Cancel")
                .confirm_label("Remove")
                .width(px(320.))
                .layer(&self.0),
        )
    }
}

#[test]
fn confirmation_scrim_card_and_destructive_action_in_every_palette() {
    for id in ThemeId::ALL {
        let mut theme = Theme::for_id(id);
        theme.ui.motion = MotionPreference::Reduced;
        let probe = capture(theme, 520, 300, |theme, _| Confirmation(theme));
        let scrim = theme.background.blend(theme.scrim_modal());
        probe.at(4, 4, scrim);
        probe.at(515, 295, scrim);
        probe.at(
            260,
            120,
            scrim.blend(theme.inspector_fill(theme.surface_elevated)),
        );
        // The destructive answer is a solid fill at the card's lower right.
        let danger = u32::from(Rgba::from(theme.danger())).to_be_bytes();
        let filled = probe
            .image
            .enumerate_pixels()
            .filter(|(x, y, pixel)| {
                *x > 520 && *y > 300 && pixel.0.iter().zip(danger).all(|(a, b)| a.abs_diff(b) <= 1)
            })
            .count();
        assert!(filled > 1_000, "{id:?}: {filled} pixels of the danger fill");
    }
}

/// A frame narrower than one device pixel paints as partial coverage, and a
/// frame at one device pixel paints solid.
///
/// This is the guard for Orbit's `vendor/gpui` patch (`snap_border_widths`).
/// Upstream clamps every non-zero stroke up to one device pixel, so 0.2px and
/// 0.5px drew the same solid line; with the patch the shader's inner-edge
/// antialias turns 0.4 device pixels into 40 % coverage instead. The test
/// window is 2x, so 0.2px is 0.4 dp and 0.5px is 1.0 dp.
#[test]
fn a_sub_pixel_frame_covers_less_than_a_half_pixel_frame() {
    struct Frames;
    impl Render for Frames {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let square = |width: Pixels, ink: Rgba| {
                div()
                    .w(px(12.))
                    .h(px(12.))
                    .bg(rgb(0x000000))
                    .border(width)
                    .border_color(ink)
            };
            // Opaque borders take GPUI's "plain border" strip decomposition; a
            // translucent border takes the shaped path. Orbit's frames are
            // translucent, so both paths need to cover a sub-pixel width.
            let translucent = Rgba {
                r: 1.,
                g: 1.,
                b: 1.,
                a: 0.5,
            };
            div()
                .size_full()
                .bg(rgb(0x202020))
                .p(px(4.))
                .flex()
                .gap(px(4.))
                .child(square(px(0.2), rgb(0xffffff)))
                .child(square(px(0.5), rgb(0xffffff)))
                .child(square(px(0.2), translucent))
        }
    }

    let mut cx = HeadlessAppContext::with_platform(
        Arc::new(NoopTextSystem::new()),
        Arc::new(crate::assets::Assets),
        gpui_platform::current_headless_renderer,
    );
    let window = cx
        .open_window(size(px(56.), px(20.)), |_, cx| {
            cx.set_global(Theme::for_id(ThemeId::Orbit));
            cx.new(|_| Frames)
        })
        .expect("open headless fixture");
    let image = cx
        .capture_screenshot(window.into())
        .expect("Metal readback");
    assert_eq!(image.dimensions(), (112, 40), "the test window is 2x");

    // The squares start at 4, 20 and 36pt with a 12pt side, so their left edges
    // are the device columns at x = 8, 40 and 72. Read the outer column, then
    // the column just inside it, on the vertical middle.
    let outer_thin = image.get_pixel(8, 20).0[0];
    let inner_thin = image.get_pixel(9, 20).0[0];
    let outer_thick = image.get_pixel(40, 20).0[0];
    let inner_thick = image.get_pixel(41, 20).0[0];
    let outer_translucent = image.get_pixel(72, 20).0[0];

    // 1.0 device pixel of white on black is a solid column.
    assert!(
        outer_thick >= 250,
        "a 0.5px frame should fill its device pixel, got {outer_thick}"
    );
    // 0.4 device pixels is 40 % coverage: one column at ~102, and nothing spilling
    // into the next. Without the gpui patch this is 255, identical to 0.5px.
    assert!(
        (90..=115).contains(&outer_thin),
        "a 0.2px frame should paint ~40 % of one device pixel, got {outer_thin}"
    );
    assert!(
        outer_thin < outer_thick,
        "the sub-pixel frame must be lighter than the half-pixel frame"
    );
    assert!(
        inner_thin <= 4 && inner_thick <= 4,
        "the frame must not spill inward: thin {inner_thin}, thick {inner_thick}"
    );
    // A translucent border takes the shaped path instead of the plain-border
    // strips; 40 % coverage of a 50 % ink is ~51 of 255.
    assert!(
        (44..=58).contains(&outer_translucent),
        "a translucent 0.2px frame should paint ~20 % of one device pixel, got {outer_translucent}"
    );
    // The ratio is what `FRAME_INK` used to approximate, now produced by the
    // shader: a 0.2px frame is 40 % of a 0.5px frame, not an equal twin.
    let ratio = f32::from(outer_thin) / f32::from(outer_thick);
    assert!(
        (0.35..=0.45).contains(&ratio),
        "0.2px against 0.5px should be ~0.40 coverage, got {ratio:.3}"
    );
}

/// Over a full-window wallpaper the rail, the card and the gutter between and
/// around them are one dimmed picture. The gutter used to be the only place
/// the picture showed undimmed, so a bright one framed the card in light.
#[test]
fn a_full_window_wallpaper_is_dimmed_evenly_across_the_shell() {
    let mut cx = HeadlessAppContext::with_platform(
        Arc::new(gpui::NoopTextSystem::new()),
        Arc::new(crate::assets::Assets),
        gpui_platform::current_headless_renderer,
    );
    // A flat bright canvas stands in for the picture.
    let mut theme = Theme::for_id(crate::theme::ThemeId::Orbit);
    theme.background = gpui::rgb(0x2fa8ff).into();
    let theme = theme.with_wallpaper(crate::theme::SurfaceTreatment {
        active: true,
        full_window: true,
        panel_alpha: 0.7,
        ..crate::theme::SurfaceTreatment::OPAQUE
    });
    let window = cx
        .open_window(size(px(1200.), px(800.)), |_, cx| {
            cx.set_global(theme);
            cx.new(|cx| {
                let mut app = OrbitApp::new(cx);
                // Not the arrangement another test saved: an open dock would
                // cover the card this samples.
                app.layout_restored = true;
                app
            })
        })
        .unwrap();
    for settings in [false, true] {
        let sidebar = window
            .update(&mut cx, |app, _, cx| {
                for dependency in &mut app.deps {
                    dependency.installed = true;
                }
                app.setup_open = false;
                app.sidebar_visible = true;
                app.settings_open = settings;
                crate::motion::panel::settle(crate::motion::panel::SIDEBAR, true);
                cx.set_global(theme);
                cx.notify();
                if settings {
                    256.
                } else {
                    f32::from(app.sidebar_width)
                }
            })
            .unwrap();
        let image = cx.capture_screenshot(window.into()).unwrap();
        let scale = image.width() as f32 / 1200.;
        let at = |x: f32, y: f32| image.get_pixel((x * scale) as u32, (y * scale) as u32).0;
        let gutter = at(sidebar + 4., 400.);
        assert_eq!(at(sidebar - 2., 400.), gutter, "rail, settings {settings}");
        assert_eq!(at(sidebar + 14., 400.), gutter, "card, settings {settings}");
        assert_eq!(at(700., 3.), gutter, "top gutter, settings {settings}");
        assert_eq!(at(1196., 400.), gutter, "right gutter, settings {settings}");
    }
}

/// "Needs you" › Running reports live work, so its loader turns while sessions
/// run. It holds still under Reduce Motion, and when the queue is open with
/// nothing left running. The section is drawn alone: a pixel that changes
/// between two frames is the loader's.
#[test]
fn the_running_queues_loader_turns_only_while_sessions_run() {
    use super::attention::{AttentionCounts, AttentionQueue};
    use crate::app::sidebar::StatusLane;

    struct Section {
        app: Entity<OrbitApp>,
        running: usize,
        theme: Theme,
    }
    impl Render for Section {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            // Process-wide, and a test in another thread may have left it off.
            crate::theme::set_window_frontmost(true);
            let counts =
                AttentionCounts::tally(std::iter::repeat_n(StatusLane::Progress, self.running));
            let theme = self.theme;
            let section = self.app.update(cx, |app, cx| {
                app.sidebar_attention_section(counts, theme, cx)
            });
            div().size_full().bg(theme.background).children(section)
        }
    }

    for (running, motion, turns) in [
        (2, MotionPreference::Full, true),
        (2, MotionPreference::Reduced, false),
        (0, MotionPreference::Full, false),
    ] {
        let mut theme = Theme::for_id(ThemeId::Orbit);
        theme.ui.motion = motion;
        let mut cx = HeadlessAppContext::with_platform(
            Arc::new(NoopTextSystem::new()),
            Arc::new(crate::assets::Assets),
            gpui_platform::current_headless_renderer,
        );
        let window = cx
            .open_window(size(px(300.), px(90.)), |_, cx| {
                cx.set_global(theme);
                let app = cx.new(OrbitApp::new);
                // An open queue keeps its row at zero.
                app.update(cx, |app, _| {
                    app.sidebar_attention = Some(AttentionQueue::Running)
                });
                cx.new(|_| Section {
                    app,
                    running,
                    theme,
                })
            })
            .expect("open headless fixture");
        let before = cx.capture_screenshot(window.into()).expect("Metal readback");
        // A quarter of the loader's turn.
        cx.advance_clock(crate::theme::tokens::looping::SPIN / 4);
        window.update(&mut cx, |_, _, cx| cx.notify()).unwrap();
        let after = cx.capture_screenshot(window.into()).expect("Metal readback");
        let moved = before
            .pixels()
            .zip(after.pixels())
            .filter(|(a, b)| a != b)
            .count();
        assert_eq!(moved > 0, turns, "{running} running, {motion:?}: {moved} px");
    }
}

/// The agent's pointer over a mid-grey picture, resting and at work.
#[cfg(target_os = "macos")]
struct AgentPointers(Theme);

#[cfg(target_os = "macos")]
impl Render for AgentPointers {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let theme = self.0;
        div().size_full().bg(rgb(0x808080)).child(
            gpui::canvas(
                |_, _, _| {},
                move |_, _, window, _| {
                    for (x, busy, ring) in [(20., false, None), (70., true, None), (120., true, Some(1.))] {
                        let tip = gpui::point(px(x), px(20.));
                        if let Some(alpha) = ring {
                            super::computer_pointer_ui::paint_ring(
                                tip, px(20.), alpha, &theme, window,
                            );
                        }
                        super::computer_pointer_ui::paint_agent_pointer(
                            tip, px(20.), busy, 1., &theme, window,
                        );
                    }
                },
            )
            .size_full(),
        )
    }
}

#[cfg(target_os = "macos")]
#[test]
fn the_agents_pointer_reads_in_every_palette() {
    let grey: Hsla = rgb(0x808080).into();
    for id in ThemeId::ALL {
        let theme = Theme::for_id(id);
        let probe = capture(theme, 160, 60, |theme, _| AgentPointers(theme));
        if let Ok(dir) = std::env::var("ORBIT_SHOTS") {
            probe.image.save(format!("{dir}/pointer-{id:?}.png")).unwrap();
        }
        for left in [20, 70, 120] {
            // Inside the arrow, a little below and right of its tip.
            probe.within(left + 5, 28, theme.accent, 1);
        }
        // Up and left of the tip: bare at rest, the disc while it works.
        probe.at(14, 14, grey);
        let washed = probe.image.get_pixel(64 * 2 + 4, 14 * 2 + 4).0;
        assert_ne!(washed[..3], [0x80, 0x80, 0x80], "{id:?}: at work");
    }
}
