//! Real Metal readback without app startup or user state. GPUI's no-op text
//! system measures synthetic labels but doesn't rasterize glyphs; sample surfaces,
//! edges and geometry, not typography.

use std::sync::Arc;

use gpui::{
    div, px, size, AppContext, Context, Entity, HeadlessAppContext, Hsla, InteractiveElement,
    IntoElement, NoopTextSystem, ParentElement, Render, Rgba, Styled, Window,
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
    theme::{tokens::ButtonSize, MotionPreference, Theme, ThemeId, ThemeMode},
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
            .child(switch("off", false, theme, |_, _| {}))
            .child(switch("on", true, theme, |_, _| {}))
    }
}

fn capture<V: Render + 'static>(
    theme: Theme,
    width: u32,
    height: u32,
    build: impl FnOnce(Theme, &mut gpui::App) -> V,
) -> impl Fn(u32, u32, Hsla) {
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
    move |x: u32, y: u32, color: Hsla| {
        let expected = u32::from(Rgba::from(color)).to_be_bytes();
        for dx in 0..2 {
            for dy in 0..2 {
                let actual = image.get_pixel(x * 2 + dx, y * 2 + dy).0;
                assert!(
                    actual.iter().zip(expected).all(|(a, b)| a.abs_diff(b) <= 1),
                    "{:?} {:?} at ({x}, {y}): expected {expected:?}, got {actual:?}",
                    theme.theme_id, theme.ui.motion
                );
            }
        }
    }
}

fn check_controls(mut theme: Theme) {
    theme.ui.motion = MotionPreference::Reduced;
    let probe = capture(theme, 166, 48, |theme, _| Controls(theme));
    // The 64×32 action has rounded corners and a clear gap before the switches.
    probe(8, 8, theme.background);
    probe(40, 9, theme.action);
    probe(40, 38, theme.action);
    probe(40, 40, theme.background);
    probe(75, 24, theme.background);
    // Each 35×20 track must expose its own fill opposite the knob.
    probe(90, 24, theme.toggle_knob);
    probe(105, 24, theme.text_disabled);
    probe(133, 24, theme.success);
    probe(148, 24, theme.toggle_knob);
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
        // 28px sidebar items, clear corners, 4px gaps, and a flush pane seam.
        probe(8, 8, theme.surface);
        probe(80, 10, theme.session_wash());
        probe(80, 34, theme.session_wash());
        probe(80, 37, theme.surface);
        probe(80, 54, theme.hover_wash());
        probe(80, 86, theme.surface);
        probe(159, 22, theme.surface);
        probe(160, 22, theme.background);
        // The sent bubble is right-aligned, rounded and has no outline.
        let bubble = theme
            .background
            .blend(theme.inspector_fill(theme.surface_elevated));
        probe(200, 30, theme.background);
        probe(463, 16, theme.background);
        probe(420, 16, bubble);
        probe(460, 34, bubble);
        probe(464, 34, theme.background);
        // The composer spans the column and keeps its quiet hairline.
        let edge = match theme.mode {
            ThemeMode::Dark => theme.border_strong,
            ThemeMode::Light => theme.hairline(),
        };
        let face = theme
            .background
            .blend(theme.inspector_fill(theme.surface_secondary));
        // On glass the outer border carries the blur marker; the hairline
        // is an inset child. An opaque composer paints its border directly.
        let inset = u32::from(theme.floating_glass_sigma().is_some());
        probe(176 + inset, 100, face.blend(edge));
        probe(320, 82 + inset, face);
        probe(320, 100, face);
        probe(320, 122, face);
        probe(463 - inset, 100, face.blend(edge));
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
        probe(4, 4, scrim);
        probe(515, 295, scrim);
        probe(
            260,
            120,
            scrim.blend(theme.inspector_fill(theme.surface_elevated)),
        );
        let alpha = match theme.mode {
            ThemeMode::Dark => 0.20,
            ThemeMode::Light => 0.10,
        };
        let destructive = theme.surface_elevated.blend(theme.error.opacity(alpha));
        probe(280, 190, destructive);
        probe(390, 190, destructive);
    }
}
