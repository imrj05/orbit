//! The scripted performance run — **debug builds only**, armed by
//! `ORBIT_PERF_SCRIPT` and started by `scripts/run-perf.py`.
//!
//! It drives the interactions `docs/performance-baseline.md` reports with the
//! same input every time, while `perf.rs` samples the frames the app produced.
//! Events go through `Window::dispatch_event`, so hit testing, handlers, layout
//! and paint are the real ones; the operating system's event delivery is not
//! part of the measurement.
//!
//! A step that did not do what it says (the divider never moved, the list never
//! scrolled) discards its capture: a smooth recording of nothing is not a
//! baseline. The process then exits with a failure.

use std::f32::consts::TAU;
use std::time::{Duration, Instant};

use anyhow::{ensure, Result};
use gpui::{
    AsyncWindowContext, Keystroke, MouseMoveEvent, MouseUpEvent, PlatformInput, ScrollDelta,
    ScrollEvent,
};

use super::*;
use crate::perf;
use crate::platform::shortcuts;

/// How often input is sent: faster than the display refreshes, like a trackpad.
const INPUT_EVERY: Duration = Duration::from_millis(8);
const SCROLL_FOR: Duration = Duration::from_secs(5);
/// Points per second. Input is sized by elapsed time, so a slow build covers the
/// same distance as a fast one.
const SCROLL_SPEED: f32 = 4000.;
const DRAG_FOR: Duration = Duration::from_secs(4);
const DRAG_REACH: f32 = 100.;
const KEY_EVERY: Duration = Duration::from_millis(120);
const PALETTE_BURSTS: usize = 6;
const SETTLE: Duration = Duration::from_millis(700);
const LOAD_TIMEOUT: Duration = Duration::from_secs(60);

pub(crate) fn start_from_env(app: &Entity<OrbitApp>, window: &mut Window, cx: &mut App) {
    if std::env::var_os("ORBIT_PERF_SCRIPT").is_none() {
        return;
    }
    let app = app.clone();
    window
        .spawn(cx, async move |cx| {
            let code = match run(&app, cx).await {
                Ok(()) => 0,
                Err(error) => {
                    perf::discard();
                    eprintln!("perf script: {error:#}");
                    1
                }
            };
            std::process::exit(code);
        })
        .detach();
}

async fn run(app: &Entity<OrbitApp>, cx: &mut AsyncWindowContext) -> Result<()> {
    // The fixture sends a long chat, then streams a reply. `tick` records the
    // reply by itself, under the label `stream`.
    wait_for(app, cx, "the long chat", |app| {
        app.transcript.scroller().item_count() > 1000
    })
    .await?;
    wait_for(app, cx, "the reply to start", |app| app.is_running()).await?;
    wait_for(app, cx, "the reply to end", |app| !app.is_running()).await?;
    pause(cx, SETTLE).await;

    scroll(app, cx).await?;
    pause(cx, SETTLE).await;
    palette(app, cx).await?;
    pause(cx, SETTLE).await;
    drag(app, cx).await
}

async fn scroll(app: &Entity<OrbitApp>, cx: &mut AsyncWindowContext) -> Result<()> {
    let from = cx.update(|_, cx| app.read(cx).transcript.scroller().first_visible_index())?;
    begin("scroll", cx)?;
    let started = Instant::now();
    let mut last = started;
    while started.elapsed() < SCROLL_FOR {
        let step = last.elapsed().as_secs_f32() * SCROLL_SPEED;
        last = Instant::now();
        send(cx, |app_size| {
            PlatformInput::Scroll(ScrollEvent {
                position: point(app_size.width * 0.6, app_size.height * 0.45),
                delta: ScrollDelta::Pixels(point(px(0.), px(step))),
                ..Default::default()
            })
        })?;
        pause(cx, INPUT_EVERY).await;
    }
    let to = cx.update(|_, cx| app.read(cx).transcript.scroller().first_visible_index())?;
    ensure!(to + 20 < from, "the chat did not scroll (row {from} to {to})");
    end()
}

async fn palette(app: &Entity<OrbitApp>, cx: &mut AsyncWindowContext) -> Result<()> {
    begin("palette", cx)?;
    for _ in 0..PALETTE_BURSTS {
        key(cx, shortcuts::PALETTE)?;
        pause(cx, KEY_EVERY).await;
        for letter in ["f", "i", "l", "e"] {
            key(cx, letter)?;
            pause(cx, KEY_EVERY).await;
        }
        let query = cx.update(|_, cx| {
            let palette = app.read(cx).command_palette.as_ref()?;
            Some(palette.read(cx).query(cx))
        })?;
        ensure!(
            query.as_deref() == Some("file"),
            "the palette holds {query:?} instead of the typed text"
        );
        key(cx, "escape")?;
        pause(cx, KEY_EVERY).await;
    }
    end()
}

async fn drag(app: &Entity<OrbitApp>, cx: &mut AsyncWindowContext) -> Result<()> {
    let (rest, height) = cx.update(|window, cx| {
        (app.read(cx).sidebar_width, window.viewport_size().height)
    })?;
    // The handle rides the gutter just past the sidebar's edge.
    let grip = point(rest + px(1.), height * 0.5);
    let moved = |x: Pixels, pressed_button| {
        PlatformInput::MouseMove(MouseMoveEvent {
            position: point(x, grip.y),
            pressed_button,
            modifiers: Default::default(),
        })
    };
    send(cx, |_| moved(grip.x, None))?;
    pause(cx, SETTLE).await;
    begin("divider", cx)?;
    send(cx, |_| {
        PlatformInput::MouseDown(MouseDownEvent {
            button: MouseButton::Left,
            position: grip,
            modifiers: Default::default(),
            click_count: 1,
            first_mouse: false,
        })
    })?;
    let started = Instant::now();
    let (mut narrowest, mut widest) = (rest, rest);
    while started.elapsed() < DRAG_FOR {
        // Out and back twice, ending where it began.
        let turn = started.elapsed().as_secs_f32() / DRAG_FOR.as_secs_f32();
        let reach = (1. - (turn * TAU * 2.).cos()) / 2. * DRAG_REACH;
        send(cx, |_| moved(grip.x + px(reach), Some(MouseButton::Left)))?;
        pause(cx, INPUT_EVERY).await;
        let width = cx.update(|_, cx| app.read(cx).sidebar_width)?;
        narrowest = narrowest.min(width);
        widest = widest.max(width);
    }
    send(cx, |_| {
        PlatformInput::MouseUp(MouseUpEvent {
            button: MouseButton::Left,
            position: grip,
            modifiers: Default::default(),
            click_count: 1,
        })
    })?;
    ensure!(
        widest - narrowest > px(DRAG_REACH * 0.8),
        "the divider moved {} of {DRAG_REACH} points",
        f32::from(widest - narrowest)
    );
    end()
}

async fn wait_for(
    app: &Entity<OrbitApp>,
    cx: &mut AsyncWindowContext,
    what: &str,
    ready: impl Fn(&OrbitApp) -> bool,
) -> Result<()> {
    let started = Instant::now();
    while !cx.update(|_, cx| ready(app.read(cx)))? {
        ensure!(started.elapsed() < LOAD_TIMEOUT, "gave up waiting for {what}");
        pause(cx, Duration::from_millis(20)).await;
    }
    Ok(())
}

async fn pause(cx: &AsyncWindowContext, time: Duration) {
    cx.background_executor().timer(time).await;
}

fn send(
    cx: &mut AsyncWindowContext,
    event: impl FnOnce(gpui::Size<Pixels>) -> PlatformInput,
) -> Result<()> {
    cx.update(|window, cx| {
        let event = event(window.viewport_size());
        window.dispatch_event(event, cx);
    })
}

fn key(cx: &mut AsyncWindowContext, chord: &str) -> Result<()> {
    cx.update(|window, cx| {
        let keystroke = Keystroke::parse_with_os(chord, cx.platform_info().os)?;
        window.dispatch_keystroke(keystroke, cx);
        Ok(())
    })?
}

fn begin(label: &str, cx: &mut AsyncWindowContext) -> Result<()> {
    ensure!(perf::start(label), "another capture was running before {label}");
    cx.update(|window, _| {
        perf::arm(window);
        window.refresh();
    })
}

fn end() -> Result<()> {
    let summary = perf::finish();
    ensure!(summary.is_some(), "no frames were drawn");
    eprintln!("perf: {}", summary.unwrap().line());
    Ok(())
}
