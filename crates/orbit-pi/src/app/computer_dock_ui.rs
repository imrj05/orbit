//! The Computer dock: the window the agent works in, live, with **Stop**.
//!
//! A right dock of its own (`RightDock::Computer`), sharing the slot, its
//! slide and Review's docked width with the Subagents dock: opening any right
//! dock closes the others. Showing it is the app-wide `computer_dock_open`
//! flag; the session's own state ([`ComputerDock`]: steps, last action, ring,
//! whether it opened itself) rides on the session and parks with it.
//!
//! **Opening.** The dock opens by itself once per session, on the first
//! granted request (`HostEvent::Granted`); after that only the top-bar chip
//! opens or hides it, so coming back to a session never pops a dock the
//! reader hid.
//!
//! **Streaming.** The host streams only while this session is on screen and
//! its dock is visible: the heartbeat calls `set_preview_wanted` when that
//! changes, and parking a session turns it off. The heartbeat takes the slot
//! only when its serial changed, decodes the JPEG off the UI thread, and the
//! frame it replaces is dropped from the GPU on the next paint.
//!
//! **Stop** ends full-screen control and every grant of the session
//! (`stop_full_control`, then `revoke_all`) without asking: in-flight app
//! commands fail `not_granted` and the stream stops. While the session holds
//! full control the header says so instead of naming a window.
//!
//! No app icon in the header: the host has no icon source, and a generic
//! glyph would pretend otherwise.

use super::computer_use_ui::granted_names;
use super::*;
use crate::computer_dock::ComputerDock;
use crate::computer_use::host::{ComputerUseHost, HostEvent};
use crate::computer_use::preview::{PreviewFrame, PreviewState, PreviewStop, PreviewWindow};
use crate::theme::tokens::{ButtonSize, DynamicSpacing, TextSize};
use crate::ui::button::{Button, ButtonVariant, IconButton};
use crate::ui::prelude::*;
use gpui::{canvas, Bounds, Corners, RenderImage};

/// A window tab's label truncates past this width (its tooltip is in full):
/// the Subagents dock's tab width.
const WINDOW_TAB_MAX_W: f32 = super::right_dock_ui::DOCK_TAB_MAX_W;

/// What the dock's body shows, from the host's slot.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum Status {
    #[default]
    Idle,
    Live,
    Stopped(PreviewStop),
}

/// The frame on screen: which window it is and how big.
#[derive(Debug, Clone)]
struct Shown {
    bundle: String,
    window: u64,
    size: [u32; 2],
    title: String,
}

/// The on-screen session's decoded preview. App-level, not per session: a
/// parked session streams nothing, so its frame is dropped when it parks.
#[derive(Default)]
pub(crate) struct PreviewView {
    image: Option<Arc<RenderImage>>,
    shown: Option<Shown>,
    status: Status,
    /// The host serial last taken (R1: `preview()` only when it changed).
    seen: Option<u64>,
    /// The host's serial when this session became the active one: a frame
    /// at or before it was captured before the park and is not shown.
    stale: Option<u64>,
    /// A decode is in flight; the slot is read again once it lands.
    decoding: bool,
    /// Bumped whenever the view resets, so a decode that lands for an
    /// earlier session is dropped.
    generation: u64,
    /// The value last sent with `set_preview_wanted`.
    wanted: bool,
    /// Replaced frames, dropped from the GPU on the next paint.
    retired: Vec<Arc<RenderImage>>,
    /// The window switcher's scroll.
    tabs: ScrollHandle,
    /// The host's switcher windows and pin, cached so a paint (60 fps while
    /// the ring fades) takes no lock: re-read when the slot's serial moves
    /// and on an action, grant, release or pin.
    windows: Vec<PreviewWindow>,
    pinned: Option<(String, u64)>,
    /// The serial `windows` was read at.
    listed: Option<u64>,
}

impl PreviewView {
    /// Forget the frame (keeping it for the GPU drop) and start over.
    fn reset(&mut self) {
        self.retire();
        self.shown = None;
        self.status = Status::Idle;
        self.seen = None;
        self.stale = None;
        self.decoding = false;
        self.generation += 1;
        self.wanted = false;
        self.windows.clear();
        self.pinned = None;
        self.listed = None;
    }

    /// Re-read the switcher's windows and pin from `host`.
    fn list_windows(&mut self, host: &ComputerUseHost) {
        // The serial first: a change after it only causes one more read.
        self.listed = Some(host.preview_serial());
        self.windows = host.preview_windows();
        self.pinned = host.preview_pin();
    }

    fn retire(&mut self) {
        if let Some(old) = self.image.take() {
            self.retired.push(old);
        }
    }
}

/// Whether the main window (rendering the app) is open — the heartbeat runs
/// with no window at all after ⌘W — and whether any of it can be seen.
///
/// GPUI 0.2.2 exposes no visibility read (only `is_window_active`, which
/// would stop the stream while the reader watches the dock with another app
/// in front), so this asks AppKit for the window's occlusion state: a
/// minimized, hidden (⌘H) or fully covered window is not visible.
fn main_window_shown(cx: &mut App) -> (bool, bool) {
    let mut open = false;
    for handle in cx.windows() {
        if handle.downcast::<OrbitApp>().is_none() {
            continue;
        }
        open = true;
        if handle_visible(handle, cx) {
            return (true, true);
        }
    }
    (open, false)
}

/// Whether any of `handle`'s window is on screen. A window that cannot be
/// read right now counts as visible: the stream keeps the state it had.
#[cfg(not(test))]
fn handle_visible(handle: gpui::AnyWindowHandle, cx: &mut App) -> bool {
    handle
        .update(cx, |_, window, _| window_visible(window))
        .unwrap_or(true)
}

/// Test windows are not backed by AppKit (their raw handle panics): an open
/// test window is on screen.
#[cfg(test)]
fn handle_visible(_: gpui::AnyWindowHandle, _: &mut App) -> bool {
    true
}

/// AppKit's occlusion state for `window`: true while any part is on screen.
#[cfg(not(test))]
fn window_visible(window: &Window) -> bool {
    use objc2_app_kit::{NSView, NSWindowOcclusionState};
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    let Ok(handle) = HasWindowHandle::window_handle(window) else {
        return true;
    };
    let RawWindowHandle::AppKit(handle) = handle.as_raw() else {
        return true;
    };
    // SAFETY: GPUI's AppKit handle points at the window's live content view,
    // which stays alive while `window` is borrowed; `NSView` is its class.
    let view: &NSView = unsafe { handle.ns_view.cast::<NSView>().as_ref() };
    view.window().is_none_or(|native| {
        native
            .occlusionState()
            .contains(NSWindowOcclusionState::Visible)
    })
}

/// A preview JPEG as a GPU-ready image (BGRA, as GPUI's atlas samples it).
/// `None` when it does not decode.
fn decode_frame(jpeg: &[u8]) -> Option<Arc<RenderImage>> {
    let mut rgba = image::load_from_memory_with_format(jpeg, image::ImageFormat::Jpeg)
        .ok()?
        .to_rgba8();
    for pixel in rgba.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
    }
    Some(Arc::new(RenderImage::new(vec![image::Frame::new(rgba)])))
}

/// The largest rectangle of `size`'s aspect that fits `bounds`, centred.
fn fit(bounds: Bounds<Pixels>, size: [u32; 2]) -> Bounds<Pixels> {
    let (bw, bh) = (f32::from(bounds.size.width), f32::from(bounds.size.height));
    let (iw, ih) = (size[0].max(1) as f32, size[1].max(1) as f32);
    let scale = (bw / iw).min(bh / ih).max(0.);
    let (w, h) = (iw * scale, ih * scale);
    Bounds::new(
        point(
            bounds.origin.x + px((bw - w) / 2.),
            bounds.origin.y + px((bh - h) / 2.),
        ),
        gpui::size(px(w), px(h)),
    )
}

/// Why the stream stopped, in words.
fn stop_line(reason: PreviewStop) -> String {
    match reason {
        PreviewStop::WindowGone => tr!("computer_dock.window_gone"),
        PreviewStop::Blocked => tr!("computer_dock.blocked"),
        PreviewStop::Console => tr!("computer_dock.console"),
        PreviewStop::Revoked => tr!("computer_dock.stopped"),
    }
}

/// A window's label in the switcher: its app and title (the app alone when
/// the window has no title yet).
fn window_label(window: &PreviewWindow) -> SharedString {
    if window.title.trim().is_empty() {
        window.app.clone().into()
    } else {
        tr!(
            "computer_dock.window_label",
            app = window.app.as_str(),
            title = window.title.as_str()
        )
        .into()
    }
}

impl OrbitApp {
    /// Parking: the session stops streaming and takes its dock state along.
    pub(super) fn take_computer_dock(&mut self) -> ComputerDock {
        if let Some(host) = &self.computer {
            host.set_preview_wanted(false);
        }
        self.computer_preview.reset();
        std::mem::take(&mut self.computer_dock)
    }

    /// A resumed (or fresh) session's dock state becomes the active one. The
    /// heartbeat asks for its stream if the dock is showing.
    pub(super) fn adopt_computer_dock(&mut self, dock: ComputerDock) {
        self.computer_preview.reset();
        // The slot may still hold the frame from before the park: wait for a
        // fresh one instead of showing it.
        self.computer_preview.stale = self.computer.as_ref().map(|host| host.preview_serial());
        if let Some(host) = &self.computer {
            self.computer_preview.list_windows(host);
        }
        self.computer_dock = dock;
    }

    /// Heartbeat: one action, grant or revocation of the active host.
    pub(super) fn apply_dock_event(&mut self, event: &HostEvent, cx: &mut Context<Self>) {
        match event {
            HostEvent::Granted(_) => {
                let open = self.computer_dock.on_granted();
                if let Some(host) = &self.computer {
                    self.computer_dock.set_apps(granted_names(host));
                }
                if open {
                    self.show_computer_dock(cx);
                }
            }
            HostEvent::Revoked(_) => {
                let apps = self
                    .computer
                    .as_ref()
                    .map(granted_names)
                    .unwrap_or_default();
                self.computer_dock.set_apps(apps);
            }
            HostEvent::Acted(acted) => {
                self.computer_dock.on_acted(acted.clone(), Instant::now());
            }
            // Read the host's state rather than the event: an end may come
            // with no start (Stop while it was starting), and a drained batch
            // may already be stale.
            HostEvent::FullControl(_) => {
                let state = self.computer.as_ref().and_then(ComputerUseHost::full_control);
                if self.computer_dock.set_full_control(state) {
                    self.show_computer_dock(cx);
                }
            }
            _ => return,
        }
        // A new screenshot, grant or release changes the switcher.
        if let Some(host) = &self.computer {
            self.computer_preview.list_windows(host);
        }
    }

    /// Heartbeat: keep the host's stream in step with the dock, and take a
    /// changed slot (decoding a new frame off the UI thread).
    ///
    /// The stream is wanted only while the dock is visible *and* the main
    /// window is open and on screen: the heartbeat runs on the app, so with
    /// the window closed nothing would paint (or release) the frames it
    /// decodes, and a minimized, hidden or covered window shows none of them.
    pub(super) fn tick_computer_dock(&mut self, cx: &mut Context<Self>) {
        let (window_open, window_visible) = main_window_shown(cx);
        let wanted = window_open && window_visible && self.computer_dock_visible(cx);
        let view = &mut self.computer_preview;
        if !window_open {
            // Never painted again, so never in an atlas a window could
            // release them from: dropping the handles is enough.
            view.retired.clear();
        }
        let Some(host) = self.computer.as_ref() else {
            return;
        };
        if wanted != view.wanted {
            host.set_preview_wanted(wanted);
            view.wanted = wanted;
        }
        let serial = host.preview_serial();
        if view.listed != Some(serial) {
            view.list_windows(host);
        }
        // Nothing on screen to show it, or the last frame's predecessor not
        // released by a paint yet: take the slot later (latest frame wins).
        if !view.wanted || view.decoding || !view.retired.is_empty() {
            return;
        }
        if view.seen == Some(serial) {
            return;
        }
        view.seen = Some(serial);
        match host.preview() {
            PreviewState::Live(frame) if view.stale.is_some_and(|stale| frame.serial <= stale) => {
                view.status = Status::Idle;
            }
            PreviewState::Idle => {
                view.retire();
                view.shown = None;
                view.status = Status::Idle;
            }
            PreviewState::Stopped { reason, .. } => {
                view.retire();
                view.shown = None;
                view.status = Status::Stopped(reason);
                self.computer_dock.on_stopped();
            }
            PreviewState::Live(frame) => {
                view.status = Status::Live;
                view.decoding = true;
                let generation = view.generation;
                let PreviewFrame {
                    bundle,
                    window,
                    jpeg,
                    size,
                    title,
                    ..
                } = frame;
                let shown = Shown {
                    bundle,
                    window,
                    size,
                    title,
                };
                let task = cx.background_spawn(async move { decode_frame(&jpeg) });
                cx.spawn(async move |this, cx| {
                    let image = task.await;
                    this.update(cx, |app, cx| {
                        app.on_preview_decoded(generation, shown, image, cx)
                    })
                    .ok();
                })
                .detach();
            }
        }
        cx.notify();
    }

    /// A frame finished decoding. One that does not decode keeps the old
    /// image; one for a view that reset since is dropped.
    fn on_preview_decoded(
        &mut self,
        generation: u64,
        shown: Shown,
        image: Option<Arc<RenderImage>>,
        cx: &mut Context<Self>,
    ) {
        let view = &mut self.computer_preview;
        if view.generation != generation {
            view.retired.extend(image);
            return;
        }
        view.decoding = false;
        if let Some(image) = image {
            view.retire();
            view.image = Some(image);
            view.shown = Some(shown);
            cx.notify();
        }
    }

    /// Release replaced frames' GPU textures (needs the window).
    pub(super) fn drop_retired_previews(&mut self, window: &mut Window) {
        for old in self.computer_preview.retired.drain(..) {
            let _ = window.drop_image(old);
        }
    }

    /// Show the Computer dock in the right-dock slot (one dock at a time).
    pub(super) fn show_computer_dock(&mut self, cx: &mut Context<Self>) {
        if self.sidepane.read(cx).is_open() {
            self.sidepane.update(cx, |pane, cx| pane.close(cx));
        }
        if self.project_panel.read(cx).is_open() {
            self.project_panel.update(cx, |panel, cx| panel.close(cx));
        }
        self.session_details_open = false;
        self.subagent_dock_open = false;
        // The quota popover floats over the dock; do not leave it hanging.
        self.quota_popup_open = false;
        // Set last: closing Review above clears it through the pane observer.
        self.computer_dock_open = true;
        cx.notify();
    }

    /// Hide the Computer dock. Its state stays on the session.
    pub(super) fn close_computer_dock(&mut self, cx: &mut Context<Self>) {
        if self.computer_dock_open {
            self.computer_dock_open = false;
            cx.notify();
        }
    }

    /// The top-bar chip: show the dock, or hide it when it is showing.
    pub(super) fn toggle_computer_dock(&mut self, cx: &mut Context<Self>) {
        if self.computer_dock_visible(cx) {
            self.close_computer_dock(cx);
        } else if self.computer_dock_has_content() {
            self.show_computer_dock(cx);
        }
    }

    /// Stop: every grant of this session ends, now, without a question.
    pub(super) fn stop_computer_use(&mut self, cx: &mut Context<Self>) {
        if let Some(host) = &self.computer {
            // Full control first, so it ends as Stopped (not Revoked).
            host.stop_full_control();
            host.revoke_all();
        }
        self.computer_dock.set_granted(false);
        self.computer_dock.set_full_control(None);
        // The dock stays, saying it stopped, until the reader closes it.
        self.computer_dock.on_stopped();
        cx.notify();
    }

    /// Pin the stream to one window, or follow the agent (`None`).
    fn pin_computer_window(&mut self, target: Option<(String, u64)>, cx: &mut Context<Self>) {
        if let Some(host) = &self.computer {
            host.pin_preview(target);
            self.computer_preview.list_windows(host);
        }
        cx.notify();
    }

    /// The window the dock is showing, by its app's name and title.
    fn computer_dock_subject(&self, windows: &[PreviewWindow]) -> Option<String> {
        let shown = self.computer_preview.shown.as_ref();
        let app = self
            .shown_app(windows)
            .or(self.computer_dock.last_app())?
            .to_owned();
        Some(
            match shown
                .map(|shown| shown.title.trim())
                .filter(|t| !t.is_empty())
            {
                Some(title) => tr!(
                    "computer_dock.window_label",
                    app = app.as_str(),
                    title = title
                ),
                None => app,
            },
        )
    }

    fn computer_dock_header(
        &self,
        theme: Theme,
        windows: &[PreviewWindow],
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let stop = cx.entity();
        let close = cx.entity();
        let subject = match self.computer_dock.full_control() {
            Some(state) if state.paused => Some(tr!("computer_dock.full_screen_paused")),
            Some(_) => Some(tr!("computer_dock.full_screen")),
            None => self.computer_dock_subject(windows),
        };
        let stoppable =
            self.computer_dock.granted() || self.computer_dock.full_control().is_some();
        div()
            .debug_selector(|| "right-dock-computer-header".to_string())
            .h(px(super::session::SESSION_DETAILS_HEADER_H))
            .flex_none()
            .flex()
            .items_center()
            .gap(DynamicSpacing::Base06.px(&theme))
            .pl(DynamicSpacing::Base12.px(&theme))
            .pr(DynamicSpacing::Base06.px(&theme))
            .border_b_1()
            .border_color(theme.hairline())
            .child(
                div()
                    .flex_none()
                    .text_size(TextSize::Small.px(&theme))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme.text_primary)
                    .child(tr!("computer_dock.title")),
            )
            .child(
                div()
                    .debug_selector(|| "right-dock-computer-subject".to_string())
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(TextSize::Small.px(&theme))
                    .text_color(theme.text_muted)
                    .children(subject),
            )
            .children(stoppable.then(|| {
                Button::new("computer-dock-stop", ButtonVariant::Danger)
                    .size(ButtonSize::Default)
                    .icon("icons/stop.svg")
                    .label(tr!("computer_dock.stop"))
                    .tip(tr!("computer_dock.stop_tip"))
                    .on_click(&theme, move |_, _, cx| {
                        stop.update(cx, |app, cx| app.stop_computer_use(cx));
                    })
                    .debug_selector(|| "computer-dock-stop".to_string())
            }))
            .child(
                IconButton::new("right-dock-computer-close", "icons/x.svg")
                    .tip(tr!("common.close"))
                    .faded(&theme, |button| {
                        button.on_click(move |_, _, cx| {
                            close.update(cx, |app, cx| app.close_computer_dock(cx));
                        })
                    }),
            )
    }

    /// "Follow the agent" first, then every granted window with a
    /// screenshot; the one in force holds the pressed wash.
    fn computer_window_switcher(
        &self,
        theme: Theme,
        windows: &[PreviewWindow],
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let size = ButtonSize::Default;
        let pinned = self.computer_preview.pinned.as_ref();
        let app = cx.entity();
        let follow = app.clone();
        let mut strip = crate::ui::tab::tab_strip(
            "computer-dock-windows-row",
            &self.computer_preview.tabs,
            size,
            &theme,
        )
        .flex_1()
        .min_w_0()
        .child(
            crate::ui::tab::Tab::new("computer-dock-follow", tr!("computer_dock.follow"))
                .size(size)
                .max_w(px(WINDOW_TAB_MAX_W))
                .active(pinned.is_none())
                .render(&theme)
                .debug_selector(|| "computer-dock-follow".to_string())
                .on_click(move |_, _, cx| {
                    follow.update(cx, |app, cx| app.pin_computer_window(None, cx));
                }),
        );
        for (ix, window) in windows.iter().enumerate() {
            let key = (window.bundle.clone(), window.window);
            let label = window_label(window);
            let select = app.clone();
            let target = key.clone();
            strip = strip.child(
                crate::ui::tab::Tab::new(
                    ElementId::NamedInteger("computer-dock-window".into(), ix as u64),
                    label.clone(),
                )
                .size(size)
                .max_w(px(WINDOW_TAB_MAX_W))
                .active(pinned == Some(&key))
                .render(&theme)
                .debug_selector(move || format!("computer-dock-window-{ix}"))
                .tip(label)
                .on_click(move |_, _, cx| {
                    let target = Some(target.clone());
                    select.update(cx, |app, cx| app.pin_computer_window(target, cx));
                }),
            );
        }
        // The Subagents dock's tab row metrics: one inset on every side.
        let inset = DynamicSpacing::Base04.px(&theme).round();
        div()
            .debug_selector(|| "computer-dock-windows".to_string())
            .flex_none()
            .w_full()
            .h(size.height(&theme) + inset * 2. + crate::theme::tokens::BORDER_WIDTH)
            .flex()
            .items_center()
            .px(DynamicSpacing::Base08.px(&theme))
            .border_b_1()
            .border_color(theme.hairline())
            .child(strip)
    }

    /// The line the body shows instead of a frame: why the stream stopped,
    /// or that it waits for the agent. `None` while a frame shows.
    pub(super) fn computer_dock_state_line(&self) -> Option<String> {
        let view = &self.computer_preview;
        if view.status == Status::Live && view.image.is_some() && view.shown.is_some() {
            return None;
        }
        Some(match view.status {
            Status::Stopped(reason) => stop_line(reason),
            // Stop pressed before any frame: say so, not "waiting".
            _ if self.computer_dock.stopped() && !self.computer_dock.granted() => {
                tr!("computer_dock.stopped")
            }
            _ => tr!("computer_dock.waiting"),
        })
    }

    /// The app the shown frame belongs to, by the granted window's name.
    fn shown_app<'a>(&self, windows: &'a [PreviewWindow]) -> Option<&'a str> {
        let shown = self.computer_preview.shown.as_ref()?;
        windows
            .iter()
            .find(|w| w.bundle == shown.bundle && w.window == shown.window)
            .map(|w| w.app.as_str())
    }

    /// The frame, scaled to fit with its aspect kept, and the ring where the
    /// last pointed action landed; or one centred line saying why there is
    /// no frame.
    fn computer_dock_body(&self, theme: Theme, window: &Window) -> AnyElement {
        let view = &self.computer_preview;
        let frame = match (view.status, &view.image, &view.shown) {
            (Status::Live, Some(image), Some(shown)) => Some((image.clone(), shown.size)),
            _ => None,
        };
        let Some((image, size)) = frame else {
            let line = self.computer_dock_state_line().unwrap_or_default();
            return div()
                .flex_1()
                .min_h_0()
                .w_full()
                .flex()
                .items_center()
                .justify_center()
                .p(DynamicSpacing::Base16.px(&theme))
                .child(
                    div()
                        .debug_selector(|| "computer-dock-state".to_string())
                        .text_size(TextSize::Small.px(&theme))
                        .text_color(theme.text_muted)
                        .text_align(TextAlign::Center)
                        .child(line),
                )
                .into_any_element();
        };
        // The ring marks the last action only over the window it acted in.
        let same_window = view
            .shown
            .as_ref()
            .is_some_and(|shown| Some(shown.window) == self.computer_dock.last_window());
        let ring = self
            .computer_dock
            .ring_alpha(Instant::now(), theme.reduce_motion())
            .zip(self.computer_dock.ring_point())
            .filter(|_| same_window);
        if ring.is_some() {
            // Repaint until the ring is gone (it fades, or ends at 600 ms).
            window.request_animation_frame();
        }
        let ring_size = ButtonSize::Medium.height(&theme);
        // Bespoke: the action ring's stroke is twice the hairline so it reads
        // over any picture; no token names a mark drawn on content.
        let ring_stroke = crate::theme::tokens::BORDER_WIDTH * 2.;
        let ring_ink = theme.accent;
        let radius = crate::theme::tokens::Radius::Medium.px(&theme);
        div()
            .debug_selector(|| "computer-dock-frame".to_string())
            .flex_1()
            .min_h_0()
            .w_full()
            .p(DynamicSpacing::Base12.px(&theme))
            .child(
                canvas(
                    move |_, _, _| {},
                    move |bounds, _, window, _| {
                        let rect = fit(bounds, size);
                        let _ = window.paint_image(rect, Corners::all(radius), image, 0, false);
                        if let Some((alpha, [x, y])) = ring {
                            let center = point(
                                rect.origin.x + rect.size.width * x,
                                rect.origin.y + rect.size.height * y,
                            );
                            let half = ring_size / 2.;
                            let ring_bounds = Bounds::new(
                                point(center.x - half, center.y - half),
                                gpui::size(ring_size, ring_size),
                            );
                            window.paint_quad(gpui::quad(
                                ring_bounds,
                                Corners::all(half),
                                gpui::transparent_black(),
                                ring_stroke,
                                ring_ink.opacity(alpha),
                                gpui::BorderStyle::Solid,
                            ));
                        }
                    },
                )
                .size_full(),
            )
            .into_any_element()
    }

    /// "Step N" and the last action in words.
    fn computer_dock_footer(&self, theme: Theme) -> Option<impl IntoElement> {
        let steps = self.computer_dock.steps();
        if steps == 0 {
            return None;
        }
        Some(
            div()
                .debug_selector(|| "computer-dock-footer".to_string())
                .flex_none()
                .w_full()
                .h(ButtonSize::Default.height(&theme))
                .px(DynamicSpacing::Base12.px(&theme))
                .flex()
                .items_center()
                .gap(DynamicSpacing::Base06.px(&theme))
                .border_t_1()
                .border_color(theme.hairline())
                .child(
                    div()
                        .flex_none()
                        .font(crate::ui::style::text::num_font())
                        .text_size(TextSize::XSmall.px(&theme))
                        .text_color(theme.text_muted)
                        .child(tr!("computer_dock.step", count = steps)),
                )
                .child(
                    div()
                        .min_w_0()
                        .flex_1()
                        .truncate()
                        .text_size(TextSize::Small.px(&theme))
                        .text_color(theme.text_secondary)
                        .children(self.computer_dock.summary()),
                ),
        )
    }

    /// The Computer dock: the shared dock frame, its header with Stop, the
    /// window switcher, the live frame and the step footer.
    pub(super) fn render_computer_dock(
        &self,
        theme: Theme,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let width = self.sidepane.read(cx).docked_width();
        let windows = &self.computer_preview.windows;
        let body = div()
            .flex_1()
            .min_h_0()
            .w_full()
            .flex()
            .flex_col()
            .child(self.computer_dock_header(theme, windows, cx))
            .children(
                (!windows.is_empty()).then(|| self.computer_window_switcher(theme, windows, cx)),
            )
            .child(self.computer_dock_body(theme, window))
            .children(self.computer_dock_footer(theme))
            .into_any_element();
        crate::sidepane::dock_shell("right-dock-computer", width, theme, body).into_any_element()
    }

    /// The top bar's Computer chip: shown while this session has app control
    /// to show; it toggles the dock and stays lifted while the dock shows.
    pub(super) fn render_computer_control(
        &self,
        theme: Theme,
        cx: &Context<Self>,
    ) -> Option<impl IntoElement + use<>> {
        if !self.computer_dock_has_content() {
            return None;
        }
        let open = self.computer_dock_visible(cx);
        Some(
            header_icon_button(
                "header-computer",
                &theme,
                open,
                icon(
                    "icons/monitor.svg",
                    ButtonSize::Medium.icon_size().px(&theme),
                    if open {
                        theme.text_primary
                    } else {
                        theme.text_secondary
                    },
                ),
            )
            .debug_selector(|| "header-computer".into())
            .tip(if open {
                tr!("computer_dock.hide")
            } else {
                tr!("computer_dock.show")
            })
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _: &MouseUpEvent, _, cx| {
                    this.menu_dismissed_at.clear();
                    this.toggle_computer_dock(cx);
                }),
            ),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::computer_use::host::tests::{
        fixture_with, shot_session, Client, Fixture, FAKE_HELPER,
    };
    use crate::theme::{Theme, ThemeId};

    /// Polls `step` on the app (≤ 5 s, ticking the heartbeat's computer-use
    /// half first) until it answers true.
    fn until(
        cx: &mut gpui::TestAppContext,
        app: &Entity<OrbitApp>,
        what: &str,
        step: impl Fn(&mut OrbitApp, &mut Context<OrbitApp>) -> bool,
    ) {
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let done = cx.update(|cx| {
                app.update(cx, |app, cx| {
                    app.tick_computer_use(cx);
                    step(app, cx)
                })
            });
            if done {
                return;
            }
            assert!(Instant::now() < deadline, "never happened: {what}");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// The app as the root of an open (test) main window, as it runs.
    fn windowed_app(
        cx: &mut gpui::TestAppContext,
    ) -> (Entity<OrbitApp>, gpui::WindowHandle<OrbitApp>) {
        cx.update(|cx| cx.set_global(Theme::for_id(ThemeId::Orbit)));
        let window = cx.add_window(|_, cx| OrbitApp::new(cx));
        let app = window.root(cx).expect("the window's app");
        cx.update(|cx| {
            app.update(cx, |app, _| {
                app.client = None;
                app.computer = None;
            });
        });
        (app, window)
    }

    fn new_app(cx: &mut gpui::TestAppContext) -> Entity<OrbitApp> {
        windowed_app(cx).0
    }

    /// A host on the fake helper, `helper` spliced in before its catch-all,
    /// with TextEdit granted and window 7 screenshotted. The fixture's
    /// tempdir (and the helper's log) stays with the returned guard.
    fn granted_host(helper: &str) -> (tempfile::TempDir, ComputerUseHostGuard) {
        const CATCH_ALL: &str = r#"    *) printf '{"id":%s,"error":"internal"}\n' "$id" ;;"#;
        assert!(FAKE_HELPER.contains(CATCH_ALL));
        let script = FAKE_HELPER.replacen(CATCH_ALL, &format!("{helper}{CATCH_ALL}"), 1);
        let fx = fixture_with(&script);
        let client = shot_session(&fx);
        let Fixture { _dir, host } = fx;
        (
            _dir,
            ComputerUseHostGuard {
                host: Some(host),
                _client: client,
            },
        )
    }

    /// The host until it is handed to the app, and the relay connection the
    /// "pi" holds (dropping it would revoke every grant).
    struct ComputerUseHostGuard {
        host: Option<crate::computer_use::host::ComputerUseHost>,
        _client: Client,
    }

    fn log(dir: &tempfile::TempDir) -> Vec<String> {
        std::fs::read_to_string(dir.path().join("helper.log"))
            .unwrap_or_default()
            .lines()
            .map(str::to_owned)
            .collect()
    }

    fn logged(dir: &tempfile::TempDir, cmd: &str) -> usize {
        let needle = format!(r#""cmd":"{cmd}""#);
        log(dir).iter().filter(|l| l.contains(&needle)).count()
    }

    /// Waits for a helper log line count (the helper writes asynchronously).
    fn until_logged(dir: &tempfile::TempDir, cmd: &str, n: usize) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while logged(dir, cmd) != n {
            assert!(
                Instant::now() < deadline,
                "{cmd} ×{n} never logged: {:?}",
                log(dir)
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    #[gpui::test]
    fn a_first_grant_opens_the_dock_and_closes_review(cx: &mut gpui::TestAppContext) {
        let app = new_app(cx);
        let (_dir, mut guard) = granted_host("");
        cx.update(|cx| {
            app.update(cx, |app, cx| {
                app.sidepane.update(cx, |pane, cx| pane.show_review(cx));
                app.computer = guard.host.take();
            });
        });
        until(cx, &app, "the dock opens", |app, cx| {
            app.computer_dock_visible(cx)
        });
        cx.update(|cx| {
            app.update(cx, |app, cx| {
                assert!(!app.sidepane.read(cx).is_open(), "Review gives up the slot");
                assert!(!app.subagent_dock_visible(cx));
                // Hidden by the reader: a later grant does not reopen it.
                app.close_computer_dock(cx);
                app.apply_computer_events(vec![HostEvent::Granted(Vec::new())], cx);
                assert!(!app.computer_dock_visible(cx), "it opens itself once");
                app.toggle_computer_dock(cx);
                assert!(app.computer_dock_visible(cx), "the chip opens it");
                // Opening Review takes the slot back.
                app.open_review(cx);
            });
        });
        cx.run_until_parked();
        cx.update(|cx| {
            let app = app.read(cx);
            assert!(!app.computer_dock_visible(cx));
            assert!(!app.computer_dock_open);
        });
    }

    /// A parked session with a fake pi whose host has TextEdit granted.
    fn session(dir: &Path) -> SessionInfo {
        SessionInfo {
            path: dir.join("session.jsonl"),
            id: "computer-dock".into(),
            cwd: dir.to_path_buf(),
            title: "App control".into(),
            first_message: "open TextEdit".into(),
            modified: SystemTime::now(),
        }
    }

    fn fake_pi(dir: &Path) -> PiClient {
        use std::os::unix::fs::PermissionsExt as _;
        let bin = dir.join("fake-pi");
        std::fs::write(&bin, "#!/bin/sh\nexec cat >/dev/null\n").expect("write fake pi");
        std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).expect("chmod");
        PiClient::spawn_with_bin(bin.to_str().expect("utf-8"), dir, None).expect("spawn fake pi")
    }

    /// The app on a fake pi with `host` paired and the dock opened by the
    /// first grant.
    fn app_on_session(
        cx: &mut gpui::TestAppContext,
        dir: &Path,
        guard: &mut ComputerUseHostGuard,
    ) -> (Entity<OrbitApp>, SessionInfo) {
        let app = new_app(cx);
        let session = session(dir);
        cx.update(|cx| {
            app.update(cx, |app, _| {
                app.adopt_client(fake_pi(dir));
                app.current_session_path = Some(session.path.clone());
                app.busy = true;
                app.execution.start();
                app.computer = guard.host.take();
            });
        });
        until(cx, &app, "the dock opens", |app, cx| {
            app.computer_dock_visible(cx)
        });
        (app, session)
    }

    #[gpui::test]
    fn a_hidden_dock_stays_hidden_when_the_session_returns(cx: &mut gpui::TestAppContext) {
        let (dir, mut guard) = granted_host("");
        let (app, session) = app_on_session(cx, dir.path(), &mut guard);
        cx.update(|cx| {
            app.update(cx, |app, cx| {
                app.close_computer_dock(cx);
                app.park_active_session();
                assert!(
                    !app.computer_dock_has_content(),
                    "the state left with the session"
                );
                app.switch_to_session(session.clone(), true, cx);
                assert!(app.computer_dock_has_content(), "and came back with it");
                assert!(
                    !app.computer_dock_visible(cx),
                    "coming back must not pop the hidden dock open"
                );
                assert_eq!(
                    app.computer_dock.steps(),
                    1,
                    "the screenshot still counts as the session's step"
                );
            });
        });
    }

    #[gpui::test]
    fn parking_stops_the_stream_and_resume_restarts_it(cx: &mut gpui::TestAppContext) {
        let (dir, mut guard) = granted_host("");
        let (app, session) = app_on_session(cx, dir.path(), &mut guard);
        // The visible dock asks for the stream: the followed window 7.
        until(cx, &app, "wanted", |app, _| app.computer_preview.wanted);
        until_logged(&dir, "preview_start", 1);
        cx.update(|cx| {
            app.update(cx, |app, _| app.park_active_session());
        });
        until_logged(&dir, "preview_stop", 1);
        cx.update(|cx| {
            app.update(cx, |app, cx| {
                // Ticking while parked streams nothing.
                app.tick_computer_use(cx);
                app.switch_to_session(session.clone(), true, cx);
            });
        });
        until(cx, &app, "wanted again", |app, _| {
            app.computer_preview.wanted
        });
        until_logged(&dir, "preview_start", 2);
        assert_eq!(logged(&dir, "preview_stop"), 1);
    }

    #[gpui::test]
    fn no_window_no_stream_and_no_frames_kept(cx: &mut gpui::TestAppContext) {
        let (app, window) = windowed_app(cx);
        let (dir, mut guard) = granted_host("");
        cx.update(|cx| {
            app.update(cx, |app, _| app.computer = guard.host.take());
        });
        until(cx, &app, "wanted", |app, _| app.computer_preview.wanted);
        until_logged(&dir, "preview_start", 1);
        cx.update(|cx| {
            app.update(cx, |app, _| {
                let frame = image::Frame::new(image::RgbaImage::new(1, 1));
                app.computer_preview
                    .retired
                    .push(Arc::new(RenderImage::new(vec![frame])));
            });
        });
        // ⌘W: the shell (and its heartbeat) outlive the window.
        window
            .update(cx, |_, window, _| window.remove_window())
            .expect("the window");
        cx.run_until_parked();
        until(cx, &app, "unwanted", |app, cx| {
            app.computer_dock_open && !app.computer_preview.wanted && !main_window_shown(cx).0
        });
        cx.update(|cx| {
            let app = app.read(cx);
            assert!(app.computer_preview.retired.is_empty(), "nothing is kept");
            assert!(!app.computer_preview.decoding, "and nothing decodes");
        });
        until_logged(&dir, "preview_stop", 1);
    }

    #[gpui::test]
    fn a_resumed_session_waits_for_a_fresh_frame(cx: &mut gpui::TestAppContext) {
        // One frame, on the first start only: nothing new after the resume.
        let once = r#"    *'"cmd":"preview_start"'*)
      w=$(printf '%s\n' "$line" | sed -n 's/.*"window":\([0-9][0-9]*\).*/\1/p')
      sent="$(dirname "$0")/sent"
      if [ ! -f "$sent" ]; then : > "$sent"; printf '{"preview":{"window":%s,"jpeg":"ZjAx","size":[960,600],"title":"T"}}\n' "$w"; fi ;;
"#;
        let (dir, mut guard) = granted_host(once);
        let (app, session) = app_on_session(cx, dir.path(), &mut guard);
        until(cx, &app, "a live frame", |app, _| {
            app.computer_preview.status == Status::Live
        });
        cx.update(|cx| {
            app.update(cx, |app, cx| {
                app.park_active_session();
                app.switch_to_session(session.clone(), true, cx);
            });
        });
        until(cx, &app, "wanted again", |app, _| {
            app.computer_preview.wanted
        });
        until_logged(&dir, "preview_start", 2);
        until(cx, &app, "the slot is read again", |app, _| {
            app.computer_preview.seen.is_some()
        });
        cx.update(|cx| {
            let app = app.read(cx);
            assert_eq!(
                app.computer_preview.status,
                Status::Idle,
                "the old frame stays hidden"
            );
            assert_eq!(
                app.computer_dock_state_line().as_deref(),
                Some("Waiting for the agent's first action")
            );
        });
    }

    #[gpui::test]
    fn the_row_mark_follows_grants(cx: &mut gpui::TestAppContext) {
        let (dir, mut guard) = granted_host("");
        let (app, session) = app_on_session(cx, dir.path(), &mut guard);
        let path = session.path.clone();
        cx.update(|cx| {
            app.update(cx, |app, _| {
                assert_eq!(app.controlling(&path).as_deref(), Some("TextEdit"));
                assert_eq!(
                    app.sidebar_computer_marks()
                        .get(&path)
                        .map(|mark| mark.text())
                        .as_deref(),
                    Some("Controlling TextEdit")
                );
                app.computer.as_ref().expect("host").revoke_all();
            });
        });
        until(cx, &app, "the mark goes with the grant", |app, _| {
            app.controlling(&path).is_none()
        });
        cx.update(|cx| {
            app.update(cx, |app, _| {
                assert!(app.sidebar_computer_marks().is_empty());
                // A parked session whose card waits says so on its row.
                app.park_active_session();
                let parked = app.lives.get_mut(&path).expect("parked");
                parked.computer_access =
                    Some(super::super::computer_use_ui::PendingComputerAccess {
                        request: "r1".into(),
                        kind: Default::default(),
                        apps: Vec::new(),
                        highlight: 0,
                        armed_at: Instant::now(),
                    });
                assert_eq!(
                    app.sidebar_computer_marks()
                        .get(&path)
                        .map(|mark| mark.text())
                        .as_deref(),
                    Some("Waiting for your approval")
                );
            });
        });
    }

    #[gpui::test]
    fn the_row_menu_stop_revokes_a_parked_session(cx: &mut gpui::TestAppContext) {
        let (dir, mut parked_guard) = granted_host("");
        let (live_dir, mut live_guard) = granted_host("");
        let (app, session) = app_on_session(cx, dir.path(), &mut parked_guard);
        let live = live_dir.path().join("live.jsonl");
        cx.update(|cx| {
            app.update(cx, |app, _| {
                app.park_active_session();
                app.current_session_path = Some(live.clone());
                app.computer = live_guard.host.take();
            });
        });
        until(cx, &app, "the live session controls TextEdit", |app, _| {
            app.controlling(&live).is_some()
        });
        cx.update(|cx| {
            app.update(cx, |app, cx| {
                assert_eq!(app.controlling(&session.path).as_deref(), Some("TextEdit"));
                let menu = SessionMenu {
                    path: session.path.clone(),
                    title: session.title.clone(),
                    deletable: false,
                    at: None,
                    reorderable: false,
                    can_move_up: false,
                    can_move_down: false,
                    controlling: app.controlling(&session.path).is_some(),
                    cursor: Default::default(),
                };
                assert!(super::super::sidebar::session_menu_items(&menu)
                    .contains(&(super::super::sidebar::RowMenuItem::StopComputer, true)));
                app.session_menu = Some(menu);
                app.on_menu_stop_computer(cx);
                assert!(app.session_menu.is_none(), "the menu closes");
                let parked = app.lives.get(&session.path).expect("still parked");
                assert!(parked
                    .computer
                    .as_ref()
                    .expect("its host")
                    .granted()
                    .is_empty());
                assert_eq!(app.controlling(&session.path), None);
                assert_eq!(
                    app.computer.as_ref().expect("live host").granted().len(),
                    1,
                    "the live session keeps its grant"
                );
                assert_eq!(app.controlling(&live).as_deref(), Some("TextEdit"));
            });
        });
        // A menu without a grant behind it offers no Stop.
        let menu = SessionMenu {
            path: session.path.clone(),
            title: session.title.clone(),
            deletable: false,
            at: None,
            reorderable: false,
            can_move_up: false,
            can_move_down: false,
            controlling: false,
            cursor: Default::default(),
        };
        assert!(!super::super::sidebar::session_menu_items(&menu)
            .iter()
            .any(|(item, _)| *item == super::super::sidebar::RowMenuItem::StopComputer));
        drop((dir, live_dir));
    }

    #[gpui::test]
    fn stop_revokes_the_sessions_grants(cx: &mut gpui::TestAppContext) {
        let app = new_app(cx);
        let (dir, mut guard) = granted_host("");
        cx.update(|cx| {
            app.update(cx, |app, _| app.computer = guard.host.take());
        });
        until(cx, &app, "the dock opens", |app, cx| {
            app.computer_dock_visible(cx)
        });
        cx.update(|cx| {
            app.update(cx, |app, cx| {
                assert_eq!(app.computer.as_ref().unwrap().granted().len(), 1);
                app.stop_computer_use(cx);
                assert!(app.computer.as_ref().unwrap().granted().is_empty());
                assert!(!app.computer_dock.granted());
                assert!(app.computer_dock_visible(cx), "the dock stays to say so");
            });
        });
        until(cx, &app, "the stop is shown", |app, _| {
            app.computer_dock_state_line().as_deref() == Some("Stopped")
        });
        drop(dir);
    }

    #[gpui::test]
    fn a_stopped_stream_shows_its_reason(cx: &mut gpui::TestAppContext) {
        let gone = r#"    *'"cmd":"preview_start"'*)
      w=$(printf '%s\n' "$line" | sed -n 's/.*"window":\([0-9][0-9]*\).*/\1/p')
      printf '{"preview_stopped":{"window":%s,"reason":"window_gone"}}\n' "$w" ;;
"#;
        let app = new_app(cx);
        let (_dir, mut guard) = granted_host(gone);
        cx.update(|cx| {
            app.update(cx, |app, _| app.computer = guard.host.take());
        });
        until(cx, &app, "the window is gone", |app, _| {
            app.computer_dock_state_line().as_deref() == Some("The window closed")
        });
        let cx = cx.add_empty_window();
        let viewport = gpui::size(px(1400.), px(900.));
        let _ = cx.draw(gpui::point(px(0.), px(0.)), viewport, |_, _| app.clone());
        assert!(cx.debug_bounds("right-dock-computer").is_some(), "the dock");
        assert!(cx.debug_bounds("right-dock-computer-header").is_some());
        assert!(cx.debug_bounds("computer-dock-stop").is_some(), "Stop");
        // The only window is gone, so it left the switcher, and a switcher
        // with no window to pin is not shown.
        assert!(
            cx.debug_bounds("computer-dock-windows").is_none(),
            "no switcher"
        );
        assert!(
            cx.debug_bounds("computer-dock-state").is_some(),
            "the reason line"
        );
        assert!(cx.debug_bounds("computer-dock-frame").is_none(), "no frame");
        assert!(cx.debug_bounds("computer-dock-footer").is_some(), "Step 1");
        assert!(
            cx.debug_bounds("header-computer").is_some(),
            "the top-bar chip"
        );
        assert!(cx.debug_bounds("side-pane").is_none());
    }

    #[test]
    fn a_frame_fits_its_bounds_with_its_aspect_kept() {
        let bounds = Bounds::new(point(px(10.), px(20.)), gpui::size(px(400.), px(400.)));
        let rect = fit(bounds, [800, 400]);
        assert_eq!(rect.size, gpui::size(px(400.), px(200.)));
        assert_eq!(rect.origin, point(px(10.), px(120.)), "centred vertically");
    }

    #[test]
    fn a_frame_that_does_not_decode_is_none() {
        assert!(decode_frame(b"f01").is_none());
    }
}
