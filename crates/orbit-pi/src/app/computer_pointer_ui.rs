//! The agent's pointer (macOS): an arrow that glides to each target, with a
//! ring where a click landed and a short label ("Clicking").
//!
//! [`paint_agent_pointer`] draws it over the live picture
//! (`computer_dock_ui.rs`) and here, over the real window: one transparent
//! GPUI `PopUp` window, app-wide, laid exactly over the window the agent works
//! in. App control posts its clicks straight to the app and never moves the
//! person's own pointer, so without this nothing on the desktop shows where
//! the agent is working.
//!
//! **It only shows, and it must never be in the way.** The window ignores the
//! mouse (every click goes to what is under it), never takes focus, and is
//! left out of captures, so the agent does not see its own pointer. It is
//! drawn only where the target window is the topmost one, also on its way from
//! one target to the next: a window that is covered there, minimized, or on
//! another Space shows none.
//!
//! **Never during full-screen control.** There the real pointer moves, and the
//! helper refuses a click where the topmost window is Orbit's: an overlay
//! there could make it refuse the agent's own click. The window is closed
//! while any session holds full control.
//!
//! The session's state is [`ComputerDock::desktop_pointer`]; the heartbeat
//! reads the window list off the UI thread and passes the result in.

use std::time::Instant;

use gpui::{
    canvas, size, Bounds, Corners, LineJoin, PathBuilder, PathStyle, StrokeOptions,
    WindowBackgroundAppearance, WindowBounds, WindowHandle, WindowKind, WindowOptions,
};

use super::*;
use crate::computer_dock::{ring_alpha, AgentPointer, ComputerDock, DesktopPointer};
use crate::computer_use::preview::Aim;
use crate::motion::transition::Transition;
use crate::theme::tokens::{
    ButtonSize, DynamicSpacing, IconSize, Motion, Radius, TextSize, BORDER_WIDTH,
};

/// The arrow's outline as fractions of its height, from the tip.
const ARROW: [[f32; 2]; 4] = [[0., 0.], [0.3, 1.], [0.5, 0.56], [0.93, 0.38]];

/// Windows above this level (menus, the Dock, the menu bar, other apps'
/// screen-wide overlays) are not what covers a window: many are transparent.
/// 8 is `NSModalPanelWindowLevel`.
const COVERING_LEVELS: std::ops::RangeInclusive<i64> = 0..=8;

/// A round mark at `at`, sized from an arrow `height` tall.
/// Bespoke: drawn on another app's picture; no token names one.
fn disc(at: Point<Pixels>, height: Pixels, fill: Hsla, edge: Hsla) -> gpui::PaintQuad {
    let diameter = height * 1.6;
    let half = diameter / 2.;
    gpui::quad(
        Bounds::new(point(at.x - half, at.y - half), size(diameter, diameter)),
        Corners::all(half),
        fill,
        BORDER_WIDTH * 2.,
        edge,
        gpui::BorderStyle::Solid,
    )
}

/// Draws the ring of an action that just landed at `at`, for a pointer `height`
/// tall. It is drawn first, so the pointer is over it.
pub(super) fn paint_ring(
    at: Point<Pixels>,
    height: Pixels,
    alpha: f32,
    theme: &Theme,
    window: &mut Window,
) {
    let edge = theme.accent.opacity(alpha);
    window.paint_quad(disc(at, height, gpui::transparent_black(), edge));
}

/// Draws the agent's pointer with its tip at `tip`: a soft disc under it while
/// the agent works (`busy`), and the arrow, edged so it reads over any picture.
pub(super) fn paint_agent_pointer(
    tip: Point<Pixels>,
    height: Pixels,
    busy: bool,
    alpha: f32,
    theme: &Theme,
    window: &mut Window,
) {
    if busy {
        let fill = theme.accent.opacity(0.22 * alpha);
        window.paint_quad(disc(tip, height, fill, gpui::transparent_black()));
    }
    let outline = |mut path: PathBuilder| {
        for (ix, [x, y]) in ARROW.into_iter().enumerate() {
            let at = point(tip.x + height * x, tip.y + height * y);
            if ix == 0 {
                path.move_to(at);
            } else {
                path.line_to(at);
            }
        }
        path.close();
        path.build().ok()
    };
    let edge = PathBuilder::default().with_style(PathStyle::Stroke(StrokeOptions {
        line_width: f32::from(height) / 5.,
        line_join: LineJoin::Round,
        ..Default::default()
    }));
    if let Some(edge) = outline(edge) {
        window.paint_path(edge, theme.accent_fg.opacity(alpha));
    }
    if let Some(fill) = outline(PathBuilder::fill()) {
        window.paint_path(fill, theme.accent.opacity(alpha));
    }
}

/// One window of the desktop, front to back.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Listed {
    window: u64,
    pid: i32,
    level: i64,
    alpha: f64,
    /// x, y, width, height in points from the top left of the main display.
    frame: [f64; 4],
}

/// The window the agent works in, as it is on the desktop.
#[derive(Debug, Clone, PartialEq)]
struct Target {
    frame: [f64; 4],
    /// The windows in front of it, as fractions of it (left, top, right,
    /// bottom): the pointer moves between two looks at the desktop, so each
    /// frame checks where it is by then.
    covers: Vec<[f32; 4]>,
}

/// Whether one of `covers` is over `at`.
fn covered(covers: &[[f32; 4]], [x, y]: [f32; 2]) -> bool {
    covers.iter().any(|[left, top, right, bottom]| {
        (*left..*right).contains(&x) && (*top..*bottom).contains(&y)
    })
}

/// The window `aim` is in, while nothing covers the aimed point.
fn uncovered(windows: &[Listed], aim: Aim) -> Option<Target> {
    let mut front: Vec<[f64; 4]> = Vec::new();
    for w in windows {
        if w.alpha <= 0. || !COVERING_LEVELS.contains(&w.level) {
            continue;
        }
        if w.window != aim.window {
            front.push(w.frame);
            continue;
        }
        let [left, top, width, height] = w.frame;
        if w.pid != aim.pid || width <= 0. || height <= 0. {
            return None;
        }
        let covers: Vec<[f32; 4]> = front
            .into_iter()
            .map(|[x, y, wide, tall]| {
                [
                    (x - left) / width,
                    (y - top) / height,
                    (x + wide - left) / width,
                    (y + tall - top) / height,
                ]
                .map(|edge| edge as f32)
            })
            .collect();
        return (!covered(&covers, aim.at)).then_some(Target {
            frame: w.frame,
            covers,
        });
    }
    None
}

/// Every window on screen but `own`, front to back. Reads no titles, so it
/// needs no Screen Recording permission.
#[cfg(not(test))]
fn desktop_windows(own: Option<u64>) -> Vec<Listed> {
    use objc2::rc::Retained;
    use objc2::runtime::AnyObject;
    use objc2_foundation::{NSArray, NSDictionary, NSNumber, NSString};
    type Info = NSDictionary<NSString, AnyObject>;
    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {
        fn CGWindowListCopyWindowInfo(option: u32, relative_to: u32) -> *mut NSArray<Info>;
    }
    /// `kCGWindowListOptionOnScreenOnly | kCGWindowListExcludeDesktopElements`
    const ON_SCREEN: u32 = 1 | 1 << 4;
    // SAFETY: the call takes two plain integers and returns a +1 `CFArray` of
    // `CFDictionary` with string keys (or null), toll-free bridged to the
    // Foundation types named here; `Retained` releases it.
    let Some(list) = (unsafe { Retained::from_raw(CGWindowListCopyWindowInfo(ON_SCREEN, 0)) })
    else {
        return Vec::new();
    };
    let number = |of: &NSDictionary<NSString, AnyObject>, key: &str| -> Option<f64> {
        let value = of.objectForKey(&NSString::from_str(key))?;
        Some(value.downcast_ref::<NSNumber>()?.as_f64())
    };
    list.iter()
        .filter_map(|info| {
            let bounds = info.objectForKey(&NSString::from_str("kCGWindowBounds"))?;
            // SAFETY: `kCGWindowBounds` is a dictionary with string keys
            // (`CGRectCreateDictionaryRepresentation`); its values are
            // checked to be numbers as they are read.
            let bounds: Retained<Info> = unsafe { Retained::cast_unchecked(bounds) };
            let window = number(&info, "kCGWindowNumber")? as u64;
            (Some(window) != own).then_some(Listed {
                window,
                pid: number(&info, "kCGWindowOwnerPID")? as i32,
                level: number(&info, "kCGWindowLayer")? as i64,
                alpha: number(&info, "kCGWindowAlpha").unwrap_or(1.),
                frame: [
                    number(&bounds, "X")?,
                    number(&bounds, "Y")?,
                    number(&bounds, "Width")?,
                    number(&bounds, "Height")?,
                ],
            })
        })
        .collect()
}

/// Tests put the desktop here.
#[cfg(test)]
static DESKTOP: std::sync::Mutex<Vec<Listed>> = std::sync::Mutex::new(Vec::new());

#[cfg(test)]
fn desktop_windows(_: Option<u64>) -> Vec<Listed> {
    DESKTOP.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

/// The pointer's window, if open.
#[derive(Default)]
pub(crate) struct PointerSlot {
    window: Option<WindowHandle<DesktopPointerView>>,
    opening: bool,
    /// The last open failed (logged once); the next heartbeat tries again.
    failed: bool,
    /// A window list is being read.
    looking: bool,
}

impl OrbitApp {
    /// The desktop pointer to show: the session that worked last, on screen or
    /// parked. None while any session holds full-screen control.
    fn desktop_pointer(&self, now: Instant) -> Option<DesktopPointer> {
        if self.full_control_state().is_some() {
            return None;
        }
        std::iter::once(&self.computer_dock)
            .chain(self.lives.values().map(|parked| &parked.computer_dock))
            .chain(
                self.pending_parks
                    .iter()
                    .map(|parked| &parked.computer_dock),
            )
            .filter_map(|dock| dock.desktop_pointer(now))
            .max_by_key(|pointer| pointer.active_at)
    }

    /// Whether any session still holds an app grant (the window is kept, and
    /// empty, between actions) and none holds full control.
    fn keeps_desktop_pointer(&self) -> bool {
        self.full_control_state().is_none()
            && std::iter::once(&self.computer_dock)
                .chain(self.lives.values().map(|parked| &parked.computer_dock))
                .chain(
                    self.pending_parks
                        .iter()
                        .map(|parked| &parked.computer_dock),
                )
                .any(ComputerDock::granted)
    }

    /// Heartbeat: open, move, empty or close the pointer's window.
    pub(crate) fn sync_computer_pointer(&mut self, cx: &mut Context<Self>) {
        let shown = self.desktop_pointer(Instant::now());
        let keep = self.keeps_desktop_pointer();
        let slot = &mut self.computer_pointer;
        let Some(handle) = slot.window else {
            if shown.is_some() && !slot.opening {
                self.open_desktop_pointer(cx);
            }
            return;
        };
        if !keep {
            slot.window = None;
            cx.defer(move |cx| {
                handle
                    .update(cx, |_, window, _| window.remove_window())
                    .ok();
            });
            return;
        }
        let Some(shown) = shown else {
            show_pointer(handle, None, cx);
            return;
        };
        if slot.looking {
            return;
        }
        slot.looking = true;
        let own = own_window(handle, cx);
        let aim = shown.aim;
        let target = cx.background_spawn(async move { uncovered(&desktop_windows(own), aim) });
        cx.spawn(async move |shell, cx| {
            let target = target.await;
            shell
                .update(cx, |app, cx| {
                    app.computer_pointer.looking = false;
                    // It may have ended, or been replaced, while the list was read.
                    let current = app.desktop_pointer(Instant::now());
                    let live = current.is_some_and(|now| now.aim == aim);
                    if app.computer_pointer.window == Some(handle) {
                        show_pointer(handle, target.filter(|_| live).map(|t| (t, shown)), cx);
                    }
                })
                .ok();
        })
        .detach();
    }

    fn open_desktop_pointer(&mut self, cx: &mut Context<Self>) {
        self.computer_pointer.opening = true;
        let logged = self.computer_pointer.failed;
        let options = WindowOptions {
            // Laid over the target window before it first draws anything.
            window_bounds: Some(WindowBounds::Windowed(Bounds {
                origin: point(px(0.), px(0.)),
                size: size(px(1.), px(1.)),
            })),
            titlebar: None,
            focus: false,
            show: true,
            kind: WindowKind::PopUp,
            is_movable: false,
            is_resizable: false,
            is_minimizable: false,
            window_background: WindowBackgroundAppearance::Transparent,
            app_id: Some("dev.orbit.pi".into()),
            ..Default::default()
        };
        let opened = cx.open_window(options, |window, cx| {
            configure_native(window);
            cx.new(|_| DesktopPointerView::default())
        });
        cx.spawn(async move |shell, cx| {
            let handle = match opened.await {
                Ok(handle) => Some(handle),
                Err(err) => {
                    if !logged {
                        eprintln!("Orbit: could not open the agent's pointer: {err}");
                    }
                    None
                }
            };
            shell
                .update(cx, |app, _| {
                    let slot = &mut app.computer_pointer;
                    slot.opening = false;
                    slot.window = handle;
                    slot.failed = handle.is_none();
                })
                .ok();
        })
        .detach();
    }
}

/// Show `shown` over the frame it is in, or nothing. The window is laid out
/// between two updates: AppKit calls back into GPUI with the new size at once,
/// and GPUI drops that call while the app is borrowed, so the pointer would be
/// drawn for the window's old size.
fn show_pointer(
    handle: WindowHandle<DesktopPointerView>,
    shown: Option<(Target, DesktopPointer)>,
    cx: &mut App,
) {
    cx.spawn(async move |cx| {
        if let Some((Target { frame, .. }, _)) = &shown {
            let native = handle.update(cx, |view, window, _| {
                (view.frame != Some(*frame)).then(|| {
                    view.frame = Some(*frame);
                    native_of(window)
                })
            });
            if let Ok(Some(Some(native))) = native {
                lay_over(&native, *frame);
            }
        }
        handle
            .update(cx, |view, _, cx| {
                let shown = shown.map(|(target, pointer)| (target.covers, pointer));
                if view.show(shown, theme::get(cx)) {
                    cx.notify();
                }
            })
            .ok();
    })
    .detach();
}

#[cfg(not(test))]
type Native = objc2::rc::Retained<objc2_app_kit::NSWindow>;
/// Test windows have no AppKit window behind them.
#[cfg(test)]
type Native = ();

#[cfg(not(test))]
fn native_of(window: &Window) -> Option<Native> {
    super::computer_badge_ui::native_window(window)
}

#[cfg(test)]
fn native_of(_: &Window) -> Option<Native> {
    None
}

/// The pointer's own window number, left out of what can cover it.
#[cfg(not(test))]
fn own_window(handle: WindowHandle<DesktopPointerView>, cx: &mut App) -> Option<u64> {
    handle
        .update(cx, |_, window, _| {
            super::computer_badge_ui::native_window(window)
                .and_then(|native| u64::try_from(native.windowNumber()).ok())
        })
        .ok()
        .flatten()
}

#[cfg(test)]
fn own_window(_: WindowHandle<DesktopPointerView>, _: &mut App) -> Option<u64> {
    None
}

/// Clicks go through it, it is never captured, and it follows every Space (the
/// window list says whether the target is on this one).
#[cfg(not(test))]
fn configure_native(window: &Window) {
    use objc2_app_kit::{NSFloatingWindowLevel, NSWindowCollectionBehavior, NSWindowSharingType};
    let Some(native) = super::computer_badge_ui::native_window(window) else {
        return;
    };
    native.setIgnoresMouseEvents(true);
    native.setSharingType(NSWindowSharingType::None);
    native.setHasShadow(false);
    native.setCollectionBehavior(
        NSWindowCollectionBehavior::CanJoinAllSpaces
            | NSWindowCollectionBehavior::Stationary
            | NSWindowCollectionBehavior::IgnoresCycle
            | NSWindowCollectionBehavior::FullScreenAuxiliary,
    );
    // Above windows, below menus.
    native.setLevel(NSFloatingWindowLevel);
}

#[cfg(test)]
fn configure_native(_: &Window) {}

/// Put the window over `frame` (from the top left of the main display; AppKit
/// counts up from its bottom left).
#[cfg(not(test))]
fn lay_over(native: &Native, [x, y, width, height]: [f64; 4]) {
    use objc2::MainThreadMarker;
    use objc2_app_kit::NSScreen;
    let Some(main) = MainThreadMarker::new().and_then(|mtm| NSScreen::screens(mtm).firstObject())
    else {
        return;
    };
    let mut frame = native.frame();
    frame.origin.x = x;
    frame.origin.y = main.frame().size.height - y - height;
    frame.size.width = width;
    frame.size.height = height;
    native.setFrame_display(frame, true);
}

#[cfg(test)]
fn lay_over(_: &Native, _: [f64; 4]) {}

/// The window's root view: the pointer and its label, or nothing.
#[derive(Default)]
pub(crate) struct DesktopPointerView {
    /// Where the window was last laid.
    frame: Option<[f64; 4]>,
    pointer: Option<AgentPointer>,
    label: Option<String>,
    ring: Option<(Instant, [f32; 2])>,
    /// What is over the window, as last seen ([`Target::covers`]).
    covers: Vec<[f32; 4]>,
    /// 0 hidden, 1 shown.
    alpha: Option<Transition>,
}

impl DesktopPointerView {
    /// Take the pointer to show (`None` fades it out where it is). True when
    /// something changed.
    fn show(&mut self, shown: Option<(Vec<[f32; 4]>, DesktopPointer)>, theme: &Theme) -> bool {
        let now = Instant::now();
        let alpha = self.alpha.get_or_insert_with(|| {
            Transition::settled(0., now).easing(Motion::Interaction.easing())
        });
        let hidden = alpha.to() == 0.;
        if hidden != shown.is_none() {
            let to = if shown.is_some() { 1. } else { 0. };
            alpha.retarget(to, Motion::Interaction.duration(theme), now);
        } else if hidden {
            return false;
        }
        let Some((
            covers,
            DesktopPointer {
                aim, label, ring, ..
            },
        )) = shown
        else {
            return true;
        };
        let same = !hidden
            && self.label == label
            && self.ring == ring
            && self.covers == covers
            && self
                .pointer
                .is_some_and(|p| p.window() == aim.window && p.target() == aim.at);
        self.label = label;
        self.ring = ring;
        self.covers = covers;
        match &mut self.pointer {
            Some(pointer) => {
                pointer.go(aim.window, aim.at, now, Motion::Travel.duration(theme));
            }
            None => self.pointer = Some(AgentPointer::at(aim.window, aim.at, now)),
        }
        !same
    }
}

impl Render for DesktopPointerView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = *theme::get(cx);
        let now = Instant::now();
        let root = div().size_full().relative();
        let (Some(pointer), Some(alpha)) = (self.pointer, self.alpha) else {
            return root;
        };
        let opacity = alpha.value_at(now);
        // A ring that has not started yet is one the pointer is on its way to.
        let ring = self
            .ring
            .and_then(|(at, spot)| Some((spot, ring_alpha(at, now, theme.reduce_motion())?)));
        if !alpha.is_done(now) || pointer.moving(now) || ring.is_some() {
            window.request_animation_frame();
        }
        if opacity <= 0. {
            return root;
        }
        let bounds = window.viewport_size();
        let over_window = |[x, y]: [f32; 2]| point(bounds.width * x, bounds.height * y);
        // Both stay off a window that is in front, wherever the glide leads.
        let ring = ring.filter(|(spot, _)| !covered(&self.covers, *spot));
        let at = pointer.position(now);
        let hidden = covered(&self.covers, at);
        let tip = over_window(at);
        let ring = ring.map(|(spot, alpha)| (over_window(spot), alpha * opacity));
        // Bespoke: a little over the system arrow's height, to be told from it.
        let height = IconSize::Medium.px(&theme) * 1.25;
        let busy = self.label.is_some();
        let arrow = canvas(
            |_, _, _| {},
            move |area, _, window, _| {
                if let Some((spot, alpha)) = ring {
                    paint_ring(area.origin + spot, height, alpha, &theme, window);
                }
                if !hidden {
                    let tip = area.origin + tip;
                    paint_agent_pointer(tip, height, busy, opacity, &theme, window);
                }
            },
        )
        .absolute()
        .size_full();
        let label = self.label.clone().filter(|_| !hidden).map(|label| {
            // Beside the arrow, on the side with room for it.
            // Bespoke: about the longest label's width, only to pick a side.
            let room = px(140.);
            let gap = height * 0.8;
            let tag = div().absolute();
            let tag = if tip.x + room > bounds.width && tip.x > room {
                tag.right(bounds.width - tip.x + gap)
            } else {
                tag.left(tip.x + gap)
            };
            let tall = ButtonSize::Default.height(&theme);
            let tag = if tip.y + gap + tall > bounds.height {
                tag.bottom(bounds.height - tip.y + gap)
            } else {
                tag.top(tip.y + gap)
            };
            tag.debug_selector(|| "computer-pointer-label".to_string())
                .h(tall)
                .flex()
                .items_center()
                .px(DynamicSpacing::Base08.px(&theme))
                .rounded(Radius::Medium.px(&theme))
                .bg(theme.accent)
                // The arrow's outline, so the tag shows on an app of any color.
                .border_1()
                .border_color(theme.accent_fg)
                .text_color(theme.accent_fg)
                .font_family(theme::ui_font_family())
                .font_weight(FontWeight::MEDIUM)
                .text_size(TextSize::Small.px(&theme))
                .whitespace_nowrap()
                .opacity(opacity)
                .child(label)
        });
        root.child(arrow).children(label)
    }
}

#[cfg(test)]
mod tests {
    use super::super::computer_badge_ui::tests::{new_app, until};
    use super::*;
    use crate::computer_use::preview::{Acted, ActedKind, Acting};
    use std::time::Duration;

    const AIM: Aim = Aim {
        pid: 42,
        window: 7,
        at: [0.5, 0.5],
    };

    fn listed(window: u64, frame: [f64; 4]) -> Listed {
        Listed {
            window,
            pid: if window == 7 { 42 } else { 9 },
            level: 0,
            alpha: 1.,
            frame,
        }
    }

    #[test]
    fn a_covered_or_missing_window_shows_no_pointer() {
        let target = listed(7, [100., 100., 400., 300.]);
        let over = |frame| listed(8, frame);
        let uncovered = |windows: &[Listed], aim| uncovered(windows, aim).map(|t| t.frame);
        assert_eq!(uncovered(&[target], AIM), Some(target.frame));
        assert_eq!(uncovered(&[], AIM), None, "minimized or on another Space");
        // The aim is at 300, 250.
        let covering = over([250., 200., 200., 200.]);
        assert_eq!(uncovered(&[covering, target], AIM), None);
        assert_eq!(
            uncovered(&[target, covering], AIM),
            Some(target.frame),
            "it is behind"
        );
        let beside = over([320., 200., 200., 200.]);
        assert_eq!(uncovered(&[beside, target], AIM), Some(target.frame));
        // A window that shows nothing, and a screen-wide layer, cover nothing.
        let clear = Listed {
            alpha: 0.,
            ..covering
        };
        let layer = Listed {
            level: 20,
            ..covering
        };
        assert_eq!(uncovered(&[clear, layer, target], AIM), Some(target.frame));
        // Another process now has that window number.
        let reused = Listed { pid: 1, ..target };
        assert_eq!(uncovered(&[reused], AIM), None);
    }

    #[test]
    fn a_window_in_front_hides_what_passes_under_it() {
        let target = listed(7, [100., 100., 400., 300.]);
        // Over the left half; the aim is right of it.
        let beside = listed(8, [0., 0., 290., 900.]);
        let seen = uncovered(&[beside, target], AIM).expect("the aim is clear");
        assert_eq!(seen.frame, target.frame);
        let start = Instant::now();
        let glide = Duration::from_millis(200);
        let mut pointer = AgentPointer::at(7, [0.1, 0.5], start);
        pointer.go(7, AIM.at, start, glide);
        assert!(
            covered(&seen.covers, pointer.position(start)),
            "still under it"
        );
        assert!(
            !covered(&seen.covers, pointer.position(start + glide)),
            "out"
        );
        assert!(uncovered(&[target, beside], AIM).unwrap().covers.is_empty());
    }

    fn view(app: &OrbitApp, cx: &App) -> Option<(bool, Option<String>)> {
        let view = app.computer_pointer.window?.read(cx).ok()?;
        Some((view.alpha.is_some_and(|a| a.to() == 1.), view.label.clone()))
    }

    #[gpui::test]
    fn the_pointer_follows_the_agent_and_goes_with_its_control(cx: &mut gpui::TestAppContext) {
        let app = new_app(cx);
        let desktop = |windows| *DESKTOP.lock().unwrap() = windows;
        desktop(vec![listed(7, [100., 100., 400., 300.])]);
        let click = |app: &mut OrbitApp, serial| {
            let step = Acted {
                app: "TextEdit".into(),
                action: ActedKind::Click,
                window: Some(7),
                point: Some(AIM.at),
            };
            let acting = Acting {
                serial,
                step,
                aim: Some(AIM),
            };
            app.computer_dock
                .on_acting(acting, Instant::now(), Duration::ZERO);
        };
        cx.update(|cx| {
            app.update(cx, |app, _| {
                app.computer_dock.set_apps(vec!["TextEdit".into()]);
                click(app, 1);
            })
        });
        until(cx, &app, "the pointer shows", |app, cx| {
            view(app, cx) == Some((true, Some("Clicking".into())))
        });
        desktop(vec![
            listed(8, [0., 0., 900., 900.]),
            listed(7, [100., 100., 400., 300.]),
        ]);
        until(cx, &app, "covered: hidden", |app, cx| {
            view(app, cx).is_some_and(|(shown, _)| !shown)
        });
        desktop(vec![listed(7, [100., 100., 400., 300.])]);
        until(cx, &app, "uncovered: back", |app, cx| {
            view(app, cx).is_some_and(|(shown, _)| shown)
        });
        // Full-screen control moves the real pointer: this one leaves.
        let full = crate::computer_use::screen::FullControlState {
            paused: false,
            tap: true,
            display: 1,
        };
        cx.update(|cx| app.update(cx, |app, _| app.computer_dock.set_full_control(Some(full))));
        until(cx, &app, "closed under full control", |app, _| {
            app.computer_pointer.window.is_none()
        });
        cx.update(|cx| {
            app.update(cx, |app, _| {
                app.computer_dock.set_full_control(None);
                click(app, 2);
            })
        });
        until(cx, &app, "back after full control", |app, cx| {
            view(app, cx).is_some_and(|(shown, _)| shown)
        });
        cx.update(|cx| app.update(cx, |app, _| app.computer_dock.set_apps(Vec::new())));
        until(cx, &app, "gone with the last grant", |app, _| {
            app.computer_pointer.window.is_none()
        });
    }
}
