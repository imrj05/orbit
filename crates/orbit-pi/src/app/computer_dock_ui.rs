//! The live computer-use view: the window the agent works in, in the chat.
//!
//! A band on the composer tray (`composer_tray`) while the session has app
//! control: a live thumbnail of the window, "Step N" and the last action,
//! and **Enlarge**, **Open app** and **Stop**. Enlarge (or a click on the
//! thumbnail) shows the same stream over the whole window with the window
//! switcher; Escape, the close button or a click on the scrim shrinks it
//! back. There is no right dock: the preview never takes the side panels.
//! The session's own state ([`ComputerDock`]: steps, activity, pointer, ring)
//! rides on the session and parks with it.
//!
//! **Streaming.** The host streams only while this session's band (or its
//! enlarged view) was in the last frame and Orbit's window can be seen: the
//! heartbeat calls `set_preview_wanted` when that changes, and parking a
//! session turns it off. The heartbeat takes the slot only when its serial
//! changed, decodes the JPEG off the UI thread, and the frame it replaces
//! is dropped from the GPU on the next paint.
//!
//! **Stop** ends full-screen control and every grant of the session
//! (`stop_full_control`, then `revoke_all`) without asking: in-flight app
//! commands fail `not_granted` and the stream stops. While the session holds
//! full control the band says so instead of naming a window.
//!
//! **Open app** brings the shown window's app forward (`open -b`), so the
//! reader can look at it themselves; it is not an agent action and takes no
//! grant.

use super::computer_pointer_ui::{paint_agent_pointer, paint_ring};
use super::computer_use_ui::granted_names;
use super::*;
use crate::computer_dock::ComputerDock;
use crate::computer_use::host::{ComputerUseHost, HostEvent};
use crate::computer_use::preview::{PreviewFrame, PreviewState, PreviewStop, PreviewWindow};
use crate::theme::tokens::{ButtonSize, DynamicSpacing, IconSize, TextSize};
use crate::theme::Tone;
use crate::ui::button::{Button, ButtonVariant, IconButton};
use crate::ui::chip::Badge;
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
    /// Parking: the session stops streaming, leaves the enlarged view, and
    /// takes its view state along.
    pub(super) fn take_computer_dock(&mut self) -> ComputerDock {
        if let Some(host) = &self.computer {
            host.set_preview_wanted(false);
        }
        self.computer_preview.reset();
        // The enlarged view belongs to the session on screen.
        self.computer_enlarged = false;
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
    /// `glide` is how long the agent's pointer takes to its next target.
    pub(super) fn apply_dock_event(&mut self, event: &HostEvent, glide: Duration) {
        match event {
            // Neither changes the switcher.
            HostEvent::Acting(acting) => {
                self.computer_dock.on_acting(acting.clone(), Instant::now(), glide);
                return;
            }
            HostEvent::ActingEnded(serial) => {
                self.computer_dock.on_acting_ended(*serial, Instant::now());
                return;
            }
            HostEvent::Granted(_) => {
                self.computer_dock.on_granted();
                if let Some(host) = &self.computer {
                    self.computer_dock.set_apps(granted_names(host));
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
                self.computer_dock.on_acted(acted.clone(), Instant::now(), glide);
            }
            // Read the host's state rather than the event: an end may come
            // with no start (Stop while it was starting), and a drained batch
            // may already be stale.
            HostEvent::FullControl(_) => {
                let state = self.computer.as_ref().and_then(ComputerUseHost::full_control);
                self.computer_dock.set_full_control(state);
            }
            _ => return,
        }
        // A new screenshot, grant or release changes the switcher.
        if let Some(host) = &self.computer {
            self.computer_preview.list_windows(host);
        }
    }

    /// Heartbeat: keep the host's stream in step with the live view, and
    /// take a changed slot (decoding a new frame off the UI thread).
    ///
    /// The stream is wanted only while the band or the enlarged view was in
    /// the last frame *and* the main window is open and on screen: the
    /// heartbeat runs on the app, so with the window closed nothing would
    /// paint (or release) the frames it decodes, and a minimized, hidden or
    /// covered window shows none of them.
    pub(super) fn tick_computer_dock(&mut self, cx: &mut Context<Self>) {
        if self.computer_dock.settle_activity(Instant::now()) {
            cx.notify();
        }
        let (window_open, window_visible) = main_window_shown(cx);
        let wanted = window_open && window_visible && self.computer_view_shown(cx);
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

    /// Whether the live view is on screen this frame: the band was built
    /// in the last render (`composer_tray`), or the view is enlarged.
    pub(super) fn computer_view_shown(&self, cx: &App) -> bool {
        self.computer_band_shown.get() || self.computer_enlarged_visible(cx)
    }

    /// Whether the enlarged live view covers the window this frame. Never
    /// over an open approval card: the card holds the keyboard, and a choice
    /// must not be made on a request the user cannot see.
    pub(super) fn computer_enlarged_visible(&self, _cx: &App) -> bool {
        self.computer_enlarged
            && self.computer_access.is_none()
            && self.computer_dock_has_content()
            && !self.settings_open
    }

    /// Enlarge: the live view over the whole window. Refused while an
    /// approval card waits for an answer.
    pub(super) fn enlarge_computer_view(&mut self, cx: &mut Context<Self>) {
        if self.computer_dock_has_content() && self.computer_access.is_none() {
            self.computer_enlarged = true;
            cx.notify();
        }
    }

    /// Back to the band. True when it was enlarged (Escape stops there).
    pub(super) fn shrink_computer_view(&mut self, cx: &mut Context<Self>) -> bool {
        let was = std::mem::take(&mut self.computer_enlarged);
        if was {
            cx.notify();
        }
        was
    }

    /// Close a band that only says the stream stopped.
    fn dismiss_computer_band(&mut self, cx: &mut Context<Self>) {
        self.computer_dock.dismiss();
        self.computer_enlarged = false;
        cx.notify();
    }

    /// The bundle of the app the view shows: the shown frame's, else the
    /// first window the switcher lists. `None` in full control with no
    /// window yet.
    fn computer_view_bundle(&self) -> Option<String> {
        let view = &self.computer_preview;
        view.shown
            .as_ref()
            .map(|shown| shown.bundle.clone())
            .or_else(|| view.windows.first().map(|w| w.bundle.clone()))
            .filter(|bundle| !bundle.is_empty())
    }

    /// Open app: bring the shown app forward for the reader. Off the UI
    /// thread; a failure (the app quit) says so in a toast.
    fn open_computer_app(&mut self, cx: &mut Context<Self>) {
        let Some(bundle) = self.computer_view_bundle() else {
            return;
        };
        let task = cx.background_spawn(async move {
            std::process::Command::new("/usr/bin/open")
                .arg("-b")
                .arg(&bundle)
                .status()
                .map(|status| status.success())
                .unwrap_or(false)
        });
        cx.spawn(async move |this, cx| {
            if !task.await {
                this.update(cx, |app, cx| {
                    app.push_toast(
                        crate::toast::ToastKind::Error,
                        tr!("computer_dock.open_failed"),
                        None,
                    );
                    cx.notify();
                })
                .ok();
            }
        })
        .detach();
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

    /// "Follow the agent" first, then every granted window with a
    /// screenshot; the one in force holds the pressed wash.
    fn computer_window_switcher(
        &self,
        theme: Theme,
        windows: &[PreviewWindow],
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let size = ButtonSize::Medium;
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

    /// The app the shown frame belongs to, by the granted window's name.
    fn shown_app<'a>(&self, windows: &'a [PreviewWindow]) -> Option<&'a str> {
        let shown = self.computer_preview.shown.as_ref()?;
        windows
            .iter()
            .find(|w| w.bundle == shown.bundle && w.window == shown.window)
            .map(|w| w.app.as_str())
    }

    /// The live frame, scaled to fit with its aspect kept, and the agent's
    /// pointer over it, `pointer` tall, with the ring where its last action
    /// landed; `None` with no frame to show. One renderer for the band's
    /// thumbnail and the enlarged view.
    fn computer_frame(&self, theme: Theme, radius: Pixels, pointer: IconSize) -> Option<AnyElement> {
        let view = &self.computer_preview;
        let (image, size) = match (view.status, &view.image, &view.shown) {
            (Status::Live, Some(image), Some(shown)) => (image.clone(), shown.size),
            _ => return None,
        };
        // The pointer and its ring show only over the window they are in.
        let window_id = view.shown.as_ref().map(|shown| shown.window);
        let dock = &self.computer_dock;
        let agent = dock.pointer().filter(|p| Some(p.window()) == window_id);
        let ring = window_id.and_then(|window| dock.ring_in(window));
        let busy = dock.activity().is_some();
        let pointer = pointer.px(&theme);
        Some(
            canvas(
                move |_, _, _| {},
                move |bounds, _, window, _| {
                    let rect = fit(bounds, size);
                    let _ = window.paint_image(rect, rect, Corners::all(radius), image, 0, false);
                    let Some(agent) = agent else {
                        return;
                    };
                    let now = Instant::now();
                    let ring = ring.and_then(|(at, spot)| {
                        let alpha =
                            crate::computer_dock::ring_alpha(at, now, theme.reduce_motion())?;
                        Some((spot, alpha))
                    });
                    // Repaint until it has arrived and its ring is gone.
                    if agent.moving(now) || ring.is_some() {
                        window.request_animation_frame();
                    }
                    let on_picture = |[x, y]: [f32; 2]| {
                        point(
                            rect.origin.x + rect.size.width * x,
                            rect.origin.y + rect.size.height * y,
                        )
                    };
                    if let Some((spot, alpha)) = ring {
                        paint_ring(on_picture(spot), pointer, alpha, &theme, window);
                    }
                    let tip = on_picture(agent.position(now));
                    paint_agent_pointer(tip, pointer, busy, 1., &theme, window);
                },
            )
            .size_full()
            .into_any_element(),
        )
    }

    /// The activity badge: what the agent is doing right now, with the app's
    /// spinner. `None` between actions.
    fn computer_activity_badge(&self, id: &'static str, theme: Theme) -> Option<AnyElement> {
        let activity = self.computer_dock.activity()?;
        Some(
            Badge::new(activity, Tone::Accent)
                .leading(crate::ui::feedback::spinner(
                    id,
                    IconSize::Indicator.px(&theme),
                    theme.accent_text,
                    theme,
                ))
                .element(&theme)
                .debug_selector(move || id.to_string())
                .into_any_element(),
        )
    }

    /// What the view is about: full-screen control, the shown window
    /// ("Zed — README.md"), or the granted apps ("Controlling Zed").
    fn computer_view_title(&self) -> String {
        match self.computer_dock.full_control() {
            Some(state) if state.paused => tr!("computer_dock.full_screen_paused"),
            Some(_) => tr!("computer_dock.full_screen"),
            None => self
                .computer_dock_subject(&self.computer_preview.windows)
                .or_else(|| {
                    self.computer_dock
                        .controlling()
                        .map(|apps| tr!("sidebar.controlling", apps = apps.as_str()))
                })
                .unwrap_or_else(|| tr!("computer_dock.title")),
        }
    }

    /// The second line: why the stream stopped, "Step N · <last action>",
    /// or that it waits for the agent's first action.
    fn computer_view_detail(&self) -> String {
        let dock = &self.computer_dock;
        match self.computer_preview.status {
            Status::Stopped(reason) => stop_line(reason),
            _ if dock.stopped() && !dock.granted() && dock.full_control().is_none() => {
                tr!("computer_dock.stopped")
            }
            _ if dock.steps() > 0 => match dock.summary() {
                Some(action) => tr!(
                    "computer_dock.band_detail",
                    count = dock.steps(),
                    action = action.as_str()
                ),
                None => tr!("computer_dock.step", count = dock.steps()),
            },
            _ => tr!("computer_dock.waiting"),
        }
    }

    /// Whether Stop has anything to end.
    fn computer_stoppable(&self) -> bool {
        self.computer_dock.granted() || self.computer_dock.full_control().is_some()
    }

    /// The band's and the enlarged view's trailing actions: Open app, then
    /// Stop while there is control to end (or Close on a stopped band).
    fn computer_view_actions(&self, theme: Theme, cx: &Context<Self>) -> gpui::Div {
        let app = cx.entity();
        let mut actions = div()
            .flex_none()
            .flex()
            .items_center()
            .gap(DynamicSpacing::Base04.px(&theme));
        if self.computer_view_bundle().is_some() && self.computer_dock.full_control().is_none() {
            let open = app.clone();
            let name = self
                .shown_app(&self.computer_preview.windows)
                .map(str::to_owned)
                .or_else(|| self.computer_dock.last_app().map(str::to_owned));
            let tip = match name {
                Some(name) => tr!("computer_dock.open_app", app = name.as_str()),
                None => tr!("computer_dock.open_app_generic"),
            };
            actions = actions.child(
                IconButton::new("computer-view-open", "icons/arrow-up-right.svg")
                    .tip(tip)
                    .on_click(&theme, move |_, _, cx| {
                        open.update(cx, |app, cx| app.open_computer_app(cx));
                    })
                    .debug_selector(|| "computer-view-open".to_string()),
            );
        }
        if self.computer_stoppable() {
            let stop = app.clone();
            actions = actions.child(
                Button::new("computer-dock-stop", ButtonVariant::QuietDestructive)
                    .size(ButtonSize::Default)
                    .icon("icons/stop-square.svg")
                    .label(tr!("computer_dock.stop"))
                    .tip(tr!("computer_dock.stop_tip"))
                    .on_click(&theme, move |_, _, cx| {
                        stop.update(cx, |app, cx| app.stop_computer_use(cx));
                    })
                    .debug_selector(|| "computer-dock-stop".to_string()),
            );
        }
        actions
    }

    /// The live band on the composer tray: thumbnail (a click enlarges it),
    /// what the agent controls and its last action, then Enlarge, Open app
    /// and Stop. `None` while the session has no app control to show.
    pub(super) fn computer_live_band(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let shown = self.computer_dock_has_content() && !self.settings_open;
        self.computer_band_shown.set(shown);
        if !shown {
            return None;
        }
        let theme = *theme::get(cx);
        let radius = crate::theme::tokens::Radius::Medium.px(&theme);
        // Bespoke: the thumbnail is a 16:10 preview sized to read a window's
        // layout at a glance without taking the transcript's room; no token
        // names a picture's box.
        let thumb_h = px(72.);
        let thumb_w = px(116.);
        let enlarge = cx.entity();
        let thumb = div()
            .id("computer-live-thumb")
            .debug_selector(|| "computer-live-thumb".to_string())
            .flex_none()
            .w(thumb_w)
            .h(thumb_h)
            .rounded(radius)
            .overflow_hidden()
            .bg(theme.surface_secondary)
            .cursor_pointer()
            .flex()
            .items_center()
            .justify_center()
            .tip(tr!("computer_dock.enlarge"))
            .on_click(move |_, _, cx| {
                enlarge.update(cx, |app, cx| app.enlarge_computer_view(cx));
            })
            .child(self.computer_frame(theme, radius, IconSize::Indicator).unwrap_or_else(|| {
                icon(
                    "icons/monitor.svg",
                    IconSize::Medium.px(&theme),
                    theme.text_muted,
                )
                .into_any_element()
            }));
        let stopped_only = !self.computer_stoppable();
        let grow = cx.entity();
        let mut actions = self.computer_view_actions(theme, cx).child(
            IconButton::new("computer-view-enlarge", "icons/arrow-expand.svg")
                .tip(tr!("computer_dock.enlarge"))
                .on_click(&theme, move |_, _, cx| {
                    grow.update(cx, |app, cx| app.enlarge_computer_view(cx));
                })
                .debug_selector(|| "computer-view-enlarge".to_string()),
        );
        if stopped_only {
            let dismiss = cx.entity();
            actions = actions.child(
                IconButton::new("computer-view-dismiss", "icons/x.svg")
                    .tip(tr!("common.close"))
                    .on_click(&theme, move |_, _, cx| {
                        dismiss.update(cx, |app, cx| app.dismiss_computer_band(cx));
                    })
                    .debug_selector(|| "computer-view-dismiss".to_string()),
            );
        }
        Some(
            div()
                .id("computer-live-band")
                .debug_selector(|| "computer-live-band".to_string())
                .w_full()
                .px(DynamicSpacing::Base12.px(&theme))
                .py(DynamicSpacing::Base08.px(&theme))
                .flex()
                .items_center()
                .gap(DynamicSpacing::Base12.px(&theme))
                .child(thumb)
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(DynamicSpacing::Base02.px(&theme))
                        .child(
                            // The badge's height, so the row does not grow
                            // and shrink as actions come and go.
                            div()
                                .h(ButtonSize::Compact.height(&theme))
                                .flex()
                                .items_center()
                                .gap(DynamicSpacing::Base08.px(&theme))
                                .child(
                                    div()
                                        .debug_selector(|| "computer-live-title".to_string())
                                        .min_w_0()
                                        .truncate()
                                        .text_size(TextSize::Small.px(&theme))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(theme.text_primary)
                                        .child(self.computer_view_title()),
                                )
                                .children(self.computer_activity_badge("computer-live-activity", theme)),
                        )
                        .child(
                            div()
                                .debug_selector(|| "computer-dock-state".to_string())
                                .truncate()
                                .text_size(TextSize::Small.px(&theme))
                                .text_color(theme.text_muted)
                                .child(self.computer_view_detail()),
                        ),
                )
                .child(actions)
                .into_any_element(),
        )
    }

    /// The enlarged live view: one card over the window's media scrim with
    /// the title, the window switcher, the live frame and the band's
    /// actions; Shrink (or Escape) goes back to the band. `None` unless
    /// enlarged.
    pub(super) fn render_computer_enlarged(&self, cx: &Context<Self>) -> Option<AnyElement> {
        if !self.computer_enlarged_visible(cx) {
            return None;
        }
        let theme = *theme::get(cx);
        let windows = &self.computer_preview.windows;
        let shrink = cx.entity();
        let header = div()
            .debug_selector(|| "computer-enlarged-header".to_string())
            .flex_none()
            .w_full()
            .h(px(super::session::SESSION_DETAILS_HEADER_H))
            .flex()
            .items_center()
            .gap(DynamicSpacing::Base08.px(&theme))
            .pl(DynamicSpacing::Base16.px(&theme))
            .pr(DynamicSpacing::Base08.px(&theme))
            .border_b_1()
            .border_color(theme.hairline())
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_baseline()
                    .gap(DynamicSpacing::Base08.px(&theme))
                    .child(
                        div()
                            .flex_none()
                            .max_w(relative(0.6))
                            .truncate()
                            .text_size(TextSize::Small.px(&theme))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme.text_primary)
                            .child(self.computer_view_title()),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_size(TextSize::Small.px(&theme))
                            .text_color(theme.text_muted)
                            .child(self.computer_view_detail()),
                    ),
            )
            .children(self.computer_activity_badge("computer-enlarged-activity", theme))
            .child(self.computer_view_actions(theme, cx))
            .child(
                IconButton::new("computer-view-shrink", "icons/arrow-shrink.svg")
                    .tip(tr!("computer_dock.shrink"))
                    .on_click(&theme, move |_, _, cx| {
                        shrink.update(cx, |app, cx| {
                            app.shrink_computer_view(cx);
                        });
                    })
                    .debug_selector(|| "computer-view-shrink".to_string()),
            );
        let radius = crate::theme::tokens::Radius::Medium.px(&theme);
        let body = match self.computer_frame(theme, radius, IconSize::Medium) {
            Some(frame) => div()
                .debug_selector(|| "computer-dock-frame".to_string())
                .flex_1()
                .min_h_0()
                .w_full()
                .p(DynamicSpacing::Base12.px(&theme))
                .child(frame),
            None => div()
                .flex_1()
                .min_h_0()
                .w_full()
                .flex()
                .items_center()
                .justify_center()
                .p(DynamicSpacing::Base16.px(&theme))
                .child(
                    div()
                        .text_size(TextSize::Small.px(&theme))
                        .text_color(theme.text_muted)
                        .text_align(TextAlign::Center)
                        .child(self.computer_view_detail()),
                ),
        };
        let card = crate::ui::dialog::modal_card(&theme, tr!("computer_dock.title"))
            .debug_selector(|| "computer-enlarged".to_string())
            .size_full()
            .child(header)
            .children((!windows.is_empty()).then(|| self.computer_window_switcher(theme, windows, cx)))
            .child(body);
        Some(
            div()
                .id("computer-enlarged-layer")
                .absolute()
                .inset_0()
                .occlude()
                // The tint and the card fade apart, as in `modal_scrim`.
                .child(crate::motion::enter(
                    div().absolute().inset_0().bg(theme.scrim_media()),
                    "computer-enlarged-scrim-in",
                    &theme,
                    crate::theme::tokens::Motion::Interaction,
                    None,
                ))
                .p(DynamicSpacing::Base32.px(&theme))
                .flex()
                .child(crate::motion::enter(
                    card,
                    "computer-enlarged-in",
                    &theme,
                    crate::theme::tokens::Motion::Layout,
                    None,
                ))
                .into_any_element(),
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
                    // What a render does: the tray builds the band (or not).
                    let _ = app.computer_live_band(cx);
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
    fn the_band_names_what_the_agent_is_doing(cx: &mut gpui::TestAppContext) {
        let app = new_app(cx);
        let (_dir, mut guard) = granted_host("");
        cx.update(|cx| app.update(cx, |app, _| app.computer = guard.host.take()));
        guard._client.send(serde_json::json!({
            "id": "c", "tool": "app_click", "params": {"app": "TextEdit", "x": 800, "y": 600}
        }));
        until(cx, &app, "the badge", |app, cx| {
            app.computer_dock.activity().as_deref() == Some("Clicking")
                && app
                    .computer_activity_badge("computer-live-activity", *theme::get(cx))
                    .is_some()
        });
        assert!(guard._client.recv().unwrap().get("result").is_some());
        until(cx, &app, "the badge goes when it is over", |app, _| {
            app.computer_dock.activity().is_none()
        });
        cx.update(|cx| {
            let dock = &app.read(cx).computer_dock;
            assert_eq!(dock.pointer().map(|p| p.target()), Some([0.5, 0.5]), "it stays there");
        });
    }

    #[gpui::test]
    fn a_grant_shows_the_band_and_never_takes_the_right_dock(cx: &mut gpui::TestAppContext) {
        let app = new_app(cx);
        let (_dir, mut guard) = granted_host("");
        cx.update(|cx| {
            app.update(cx, |app, cx| {
                app.sidepane.update(cx, |pane, cx| pane.show_review(cx));
                app.computer = guard.host.take();
            });
        });
        until(cx, &app, "the band shows", |app, _| {
            app.computer_band_shown.get()
        });
        cx.update(|cx| {
            app.update(cx, |app, cx| {
                assert!(app.sidepane.read(cx).is_open(), "Review keeps the slot");
                assert!(!app.computer_enlarged_visible(cx), "not enlarged by itself");
                app.enlarge_computer_view(cx);
                assert!(app.computer_enlarged_visible(cx));
                assert!(app.computer_view_shown(cx));
                assert!(app.shrink_computer_view(cx), "Escape stops at the view");
                assert!(!app.shrink_computer_view(cx), "and only once");
                assert!(app.sidepane.read(cx).is_open(), "Review never moved");

                // An approval card never sits under the enlarged view, where
                // it would take keys for a request the user cannot see.
                app.enlarge_computer_view(cx);
                app.apply_computer_events(
                    vec![crate::computer_use::host::HostEvent::ClipboardRequested {
                        request: "r1".into(),
                    }],
                    cx,
                );
                assert!(app.computer_access.is_some(), "the card opened");
                assert!(!app.computer_enlarged_visible(cx), "a card shrinks the view");
                app.enlarge_computer_view(cx);
                assert!(
                    !app.computer_enlarged_visible(cx),
                    "and the view stays in its band while the card waits"
                );
            });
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
        until(cx, &app, "the band shows", |app, _| {
            app.computer_band_shown.get()
        });
        (app, session)
    }

    #[gpui::test]
    fn the_view_state_parks_with_the_session(cx: &mut gpui::TestAppContext) {
        let (dir, mut guard) = granted_host("");
        let (app, session) = app_on_session(cx, dir.path(), &mut guard);
        cx.update(|cx| {
            app.update(cx, |app, cx| {
                app.enlarge_computer_view(cx);
                app.park_active_session();
                assert!(
                    !app.computer_dock_has_content(),
                    "the state left with the session"
                );
                app.switch_to_session(session.clone(), true, cx);
                assert!(app.computer_dock_has_content(), "and came back with it");
                assert!(
                    !app.computer_enlarged_visible(cx),
                    "switching sessions shrinks the enlarged view"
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
            !app.computer_preview.wanted && !main_window_shown(cx).0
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
            assert!(app.computer_frame(Theme::for_id(ThemeId::Orbit), px(4.), IconSize::Indicator).is_none());
            assert_eq!(
                app.computer_view_detail(),
                "Step 1 · Looked at TextEdit",
                "the band keeps the session's step while it waits"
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
                        pressed: false,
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
                    remote: None,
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
            remote: None,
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
        until(cx, &app, "the band shows", |app, _| {
            app.computer_band_shown.get()
        });
        cx.update(|cx| {
            app.update(cx, |app, cx| {
                assert_eq!(app.computer.as_ref().unwrap().granted().len(), 1);
                app.stop_computer_use(cx);
                assert!(app.computer.as_ref().unwrap().granted().is_empty());
                assert!(!app.computer_dock.granted());
                assert!(app.computer_dock_has_content(), "the band stays to say so");
            });
        });
        until(cx, &app, "the stop is shown", |app, _| {
            app.computer_view_detail() == "Stopped"
        });
        cx.update(|cx| {
            app.update(cx, |app, cx| {
                app.dismiss_computer_band(cx);
                assert!(!app.computer_dock_has_content(), "Close removes the band");
            });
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
            app.computer_view_detail() == "The window closed"
        });
        let cx = cx.add_empty_window();
        let viewport = gpui::size(px(1400.), px(900.));
        let _ = cx.draw(gpui::point(px(0.), px(0.)), viewport, |_, _| app.clone().into_element());
        assert!(cx.debug_bounds("composer-tray").is_some(), "on the tray");
        assert!(cx.debug_bounds("computer-live-band").is_some(), "the band");
        assert!(cx.debug_bounds("computer-live-thumb").is_some());
        assert!(cx.debug_bounds("computer-dock-stop").is_some(), "Stop");
        assert!(cx.debug_bounds("computer-view-enlarge").is_some());
        assert!(
            cx.debug_bounds("computer-dock-state").is_some(),
            "the reason line"
        );
        assert!(cx.debug_bounds("computer-enlarged").is_none());
        // Nothing of it in the side panels or the top bar.
        assert!(cx.debug_bounds("side-pane").is_none());
        assert!(cx.debug_bounds("header-computer").is_none(), "no top-bar chip");

        cx.update(|_, cx| app.update(cx, |app, cx| app.enlarge_computer_view(cx)));
        let _ = cx.draw(gpui::point(px(0.), px(0.)), viewport, |_, _| app.clone().into_element());
        assert!(cx.debug_bounds("computer-enlarged").is_some(), "enlarged");
        assert!(cx.debug_bounds("computer-enlarged-header").is_some());
        assert!(cx.debug_bounds("computer-view-shrink").is_some());
        // The only window is gone, so it left the switcher, and a switcher
        // with no window to pin is not shown.
        assert!(
            cx.debug_bounds("computer-dock-windows").is_none(),
            "no switcher"
        );
        assert!(cx.debug_bounds("computer-dock-frame").is_none(), "no frame");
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
