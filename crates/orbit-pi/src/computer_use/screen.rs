//! Full-screen control and the clipboard, the host side: the full-control
//! card and its lifetime (start, pause, resume, end), the display-wide tools
//! (`screenshot`, `left_click`, `type`, `key`, `scroll`, `mouse_move`,
//! `computer_batch`, `switch_display`) and the clipboard tools with their
//! one-per-session card.
//!
//! Locks: everything here lives under the host's one `state` lock, which is
//! never held across helper I/O or a card wait. The app-wide screen claim in
//! [`super::Locks`] is taken before the `state` section that records it and
//! released after the one that drops it (R1): a dropped claim's generation
//! goes onto `State::unclaimed_screen`, and [`Shared::settle`] releases it,
//! together with the events (`State::outbox`) the section raised.
//!
//! A pause (the person moved the mouse) refuses new actions with `paused`
//! until Resume; calls already in flight finish. Observing (`screenshot`,
//! `switch_display`) and the `app_*` tools are not paused (R2).

use std::collections::HashMap;
use std::sync::mpsc::{self, Sender};
use std::sync::Arc;

use serde_json::{json, Value};

use super::host::{CallOn, Capability, ComputerUseHost, Guard, HostEvent, Shared, Shot, State};
use super::preview::{self, Acted, ActedKind};
use super::relay::{numbers, str_param, to_points};
use super::wire::{self, Failure};
use super::{ErrorCode, RelayRequest};

/// `type` text limit, in UTF-16 code units (as the helper counts).
const MAX_TYPE_UNITS: usize = 2000;
/// `key` repeat range.
const MAX_KEY_REPEAT: u64 = 50;
/// `scroll` delta bound, either way.
const MAX_SCROLL: f64 = 2000.0;
/// `write_clipboard` text limit, in UTF-16 code units.
const MAX_CLIPBOARD_UNITS: usize = 100_000;
/// `computer_batch` step limit.
const MAX_BATCH_STEPS: usize = 20;
/// Tools a `computer_batch` step may name. `screenshot` only last.
const STEP_TOOLS: &[&str] = &[
    "screenshot",
    "left_click",
    "type",
    "key",
    "scroll",
    "mouse_move",
];

/// What happened to full-screen control, for the cards and the badge.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum FullControlEvent {
    /// The full-control card for relay request `request`. A card withdrawn
    /// (timeout, cancel, the relay gone) is `HostEvent::AccessWithdrawn`.
    Requested {
        request: String,
    },
    /// Full control is on; `tap`: Esc Esc and auto-pause are watching.
    Started {
        tap: bool,
    },
    /// The person moved the mouse: new actions wait for Resume.
    Paused,
    Resumed,
    Ended {
        reason: EndReason,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum EndReason {
    /// The model called `release_full_control`.
    Released,
    /// Stop on the badge or the dock.
    Stopped,
    /// The person pressed Escape twice.
    EscEsc,
    /// Stop for everything, the relay gone, the session ended.
    Revoked,
    /// The helper exited.
    HelperExited,
}

/// Full-screen control as the UI shows it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct FullControlState {
    pub paused: bool,
    pub tap: bool,
    pub display: u64,
}

/// How a card ended, sent to the request thread waiting on it.
enum CardAnswer {
    Allow,
    Deny,
    Cancel,
}

struct Card {
    request: String,
    answer: Sender<CardAnswer>,
}

struct Active {
    /// The screen claim's generation in the app-wide lock map.
    gen: u64,
    paused: bool,
    tap: bool,
    /// The display the tools act on.
    display: u64,
    /// The displays listed at start.
    displays: Vec<u64>,
    /// The same list as the model sees it: `{"display","frame","main"}`.
    listing: Vec<Value>,
    /// Each display's latest screenshot: image pixels → display points.
    shots: HashMap<u64, Shot>,
}

enum Phase {
    /// Reserved by one `request_full_control` while it probes the helper
    /// and claims the screen, so a second one is refused at once. Only the
    /// thread that set it clears it (on failure) or moves it on.
    Claiming,
    /// The card is up; the screen is claimed under `gen`.
    Asking {
        card: Card,
        gen: u64,
    },
    /// Allowed: the watch tap and the display list are being set up.
    /// `paused`: a pause line arrived meanwhile, applied once active.
    Starting {
        gen: u64,
        paused: bool,
    },
    Active(Active),
}

impl Phase {
    fn gen(&self) -> Option<u64> {
        match self {
            Self::Claiming => None,
            Self::Asking { gen, .. } | Self::Starting { gen, .. } => Some(*gen),
            Self::Active(active) => Some(active.gen),
        }
    }
}

/// Full-screen control and the clipboard grant, under the `state` lock.
#[derive(Default)]
pub(super) struct ScreenState {
    phase: Option<Phase>,
    clipboard: bool,
    clipboard_card: Option<Card>,
}

impl ScreenState {
    /// The display the preview streams while full control is on.
    pub(super) fn display(&self) -> Option<u64> {
        match &self.phase {
            Some(Phase::Active(active)) => Some(active.display),
            _ => None,
        }
    }

    fn active(&self) -> Result<&Active, Failure> {
        match &self.phase {
            Some(Phase::Active(active)) => Ok(active),
            _ => Err(inactive()),
        }
    }

    /// The active control of claim `gen` (not a later one).
    fn active_mut(&mut self, gen: u64) -> Result<&mut Active, Failure> {
        match &mut self.phase {
            Some(Phase::Active(active)) if active.gen == gen => Ok(active),
            _ => Err(inactive()),
        }
    }

    /// Full control as the UI shows it, if it is active.
    pub(super) fn state(&self) -> Option<FullControlState> {
        let Some(Phase::Active(active)) = &self.phase else {
            return None;
        };
        Some(FullControlState {
            paused: active.paused,
            tap: active.tap,
            display: active.display,
        })
    }

    /// Whether full control is starting or active (its watch tap and
    /// screen claim ride on the current helper).
    pub(super) fn controlling(&self) -> bool {
        matches!(self.phase, Some(Phase::Starting { .. } | Phase::Active(_)))
    }

    /// Whether the clipboard is granted.
    pub(super) fn clipboard(&self) -> bool {
        self.clipboard
    }

    /// Whether a full-control or clipboard card is open.
    pub(super) fn card_open(&self) -> bool {
        matches!(self.phase, Some(Phase::Asking { .. })) || self.clipboard_card.is_some()
    }

    /// A full-control helper command's guard: still the control of claim
    /// `gen`, and for an action (`act`) not paused.
    pub(super) fn check(&self, gen: u64, act: bool) -> Result<(), Failure> {
        match &self.phase {
            Some(Phase::Active(active)) if active.gen == gen => {
                if act && active.paused {
                    Err(ErrorCode::Paused.into())
                } else {
                    Ok(())
                }
            }
            _ => Err(inactive()),
        }
    }

    /// A clipboard helper command's guard.
    pub(super) fn check_clipboard(&self) -> Result<(), Failure> {
        if self.clipboard {
            Ok(())
        } else {
            Err(Failure::with(ErrorCode::NotGranted, wire::CLIPBOARD_ENDED))
        }
    }
}

fn inactive() -> Failure {
    Failure::with(ErrorCode::NotGranted, wire::FULL_CONTROL_INACTIVE)
}

impl State {
    /// Ends full control (starting or active) for `reason` without
    /// re-targeting the preview: the claim is set aside for release, its
    /// helper commands are cancelled, the watch tap stops and `Ended` is
    /// queued. A card still up is left alone. True when it ended.
    pub(super) fn screen_take(&mut self, reason: EndReason) -> bool {
        if !matches!(
            self.screen.phase,
            Some(Phase::Starting { .. } | Phase::Active(_))
        ) {
            return false;
        }
        if let Some(gen) = self.screen.phase.take().as_ref().and_then(Phase::gen) {
            self.unclaimed_screen.push(gen);
        }
        self.void_where(
            Failure::with(ErrorCode::Cancelled, wire::CONTROL_ENDED_MIDWAY),
            |on| *on == CallOn::Screen,
        );
        // Overtakes the helper's queue; a no-op when no helper runs.
        self.helper_send(json!({"cmd": "watch_stop"}));
        self.outbox
            .push(HostEvent::FullControl(FullControlEvent::Ended { reason }));
        self.preview_screen_ended();
        true
    }

    /// [`Self::screen_take`], then the preview falls back to the window
    /// rules. True when that needs a helper started off the lock
    /// ([`Shared::preview_start_helper`]).
    #[must_use]
    pub(super) fn screen_end(&mut self, reason: EndReason) -> bool {
        self.screen_take(reason) && self.preview_reconcile()
    }

    /// The person moved the mouse: new actions get `paused` until Resume.
    /// While starting it is remembered and applied once active.
    fn screen_pause(&mut self) {
        match &mut self.screen.phase {
            Some(Phase::Active(active)) if !active.paused => {
                active.paused = true;
                self.outbox
                    .push(HostEvent::FullControl(FullControlEvent::Paused));
            }
            Some(Phase::Starting { paused, .. }) => *paused = true,
            _ => {}
        }
    }

    /// Ends the clipboard grant and voids its in-flight commands: a read
    /// is `not_granted`, a write `cancelled` (it may have happened).
    pub(super) fn screen_revoke_clipboard(&mut self) {
        self.screen.clipboard = false;
        self.void_where(
            Failure::with(ErrorCode::NotGranted, wire::CLIPBOARD_ENDED),
            |on| *on == CallOn::Clipboard(false),
        );
        self.void_where(
            Failure::with(ErrorCode::Cancelled, wire::CLIPBOARD_WRITE_ENDED_MIDWAY),
            |on| *on == CallOn::Clipboard(true),
        );
    }

    /// Withdraws the full-control or clipboard card of relay request `id`
    /// (a relay cancel). True when one was up.
    pub(super) fn screen_withdraw_card(&mut self, id: &str) -> bool {
        if matches!(&self.screen.phase, Some(Phase::Asking { card, .. }) if card.request == id) {
            if let Some(Phase::Asking { card, gen }) = self.screen.phase.take() {
                let _ = card.answer.send(CardAnswer::Cancel);
                self.unclaimed_screen.push(gen);
            }
            return true;
        }
        if self
            .screen
            .clipboard_card
            .as_ref()
            .is_some_and(|card| card.request == id)
        {
            if let Some(card) = self.screen.clipboard_card.take() {
                let _ = card.answer.send(CardAnswer::Cancel);
            }
            return true;
        }
        false
    }

    /// Withdraws every card (the relay closed, the host is dropped) and
    /// returns their request ids.
    pub(super) fn screen_withdraw_all_cards(&mut self) -> Vec<String> {
        let mut ids = Vec::new();
        if matches!(self.screen.phase, Some(Phase::Asking { .. })) {
            if let Some(Phase::Asking { card, gen }) = self.screen.phase.take() {
                let _ = card.answer.send(CardAnswer::Cancel);
                self.unclaimed_screen.push(gen);
                ids.push(card.request);
            }
        }
        if let Some(card) = self.screen.clipboard_card.take() {
            let _ = card.answer.send(CardAnswer::Cancel);
            ids.push(card.request);
        }
        ids
    }
}

/// A `{"screen_event": …}` line from helper `gen`: `stop` (Esc Esc) ends
/// full control, `pause` (a real mouse movement) pauses it. Lines of a
/// replaced helper are dropped.
pub(super) fn on_screen_event(shared: &Arc<Shared>, gen: u64, event: &str) {
    let spawn = {
        let mut st = shared.lock();
        if st.helper_gen() != Some(gen) {
            return;
        }
        match event {
            "stop" => st.screen_end(EndReason::EscEsc),
            "pause" => {
                st.screen_pause();
                false
            }
            _ => false,
        }
    };
    shared.settle();
    if spawn {
        shared.preview_start_helper();
    }
}

impl ComputerUseHost {
    /// The user's answer to the full-control card for relay request
    /// `request`. Never blocks.
    pub(crate) fn answer_full_control(&self, request: &str, allow: bool) {
        let shared = &self.shared;
        {
            let mut st = shared.lock();
            let asked = matches!(
                &st.screen.phase,
                Some(Phase::Asking { card, .. }) if card.request == request
            );
            if !asked {
                return;
            }
            let Some(Phase::Asking { card, gen }) = st.screen.phase.take() else {
                return;
            };
            if allow {
                st.screen.phase = Some(Phase::Starting { gen, paused: false });
                let _ = card.answer.send(CardAnswer::Allow);
            } else {
                st.unclaimed_screen.push(gen);
                let _ = card.answer.send(CardAnswer::Deny);
            }
        }
        shared.settle();
    }

    /// The user's answer to the clipboard card for relay request `request`.
    /// Allowing grants the clipboard for the rest of the session. Never
    /// blocks.
    pub(crate) fn answer_clipboard(&self, request: &str, allow: bool) {
        let mut st = self.shared.lock();
        let asked = st
            .screen
            .clipboard_card
            .as_ref()
            .is_some_and(|card| card.request == request);
        if !asked {
            return;
        }
        if let Some(card) = st.screen.clipboard_card.take() {
            st.screen.clipboard |= allow;
            let answer = if allow {
                CardAnswer::Allow
            } else {
                CardAnswer::Deny
            };
            let _ = card.answer.send(answer);
        }
    }

    /// Stop on the badge or the dock: ends full control only; app grants and
    /// the clipboard stay. Never blocks.
    pub(crate) fn stop_full_control(&self) {
        let spawn = self.shared.lock().screen_end(EndReason::Stopped);
        self.shared.settle();
        if spawn {
            self.shared.preview_start_helper();
        }
    }

    /// Settings turned the clipboard (or computer use) off: the clipboard
    /// grant ends and its in-flight commands are voided; the next clipboard
    /// tool finds it off. Never blocks.
    pub(crate) fn revoke_clipboard(&self) {
        self.shared.lock().screen_revoke_clipboard();
    }

    /// Settings turned a capability off: an open (or still probing)
    /// full-control card (`screen`) and an open clipboard card
    /// (`clipboard`) are withdrawn. The waiting request is answered
    /// `cancelled`, a claim made for the card is released, and the UI gets
    /// `AccessWithdrawn`. Never blocks.
    pub(crate) fn withdraw_cards(&self, screen: bool, clipboard: bool) {
        {
            let mut st = self.shared.lock();
            let mut withdrawn = Vec::new();
            if screen {
                match st.screen.phase.take() {
                    // The probing request sees its reservation gone and
                    // hands back any claim it made.
                    Some(Phase::Claiming) => {}
                    Some(Phase::Asking { card, gen }) => {
                        let _ = card.answer.send(CardAnswer::Cancel);
                        st.unclaimed_screen.push(gen);
                        withdrawn.push(card.request);
                    }
                    other => st.screen.phase = other,
                }
            }
            if clipboard {
                if let Some(card) = st.screen.clipboard_card.take() {
                    let _ = card.answer.send(CardAnswer::Cancel);
                    withdrawn.push(card.request);
                }
            }
            st.outbox.extend(
                withdrawn
                    .into_iter()
                    .map(|request| HostEvent::AccessWithdrawn { request }),
            );
        }
        self.shared.settle();
    }

    /// Whether this session holds the clipboard grant.
    #[cfg(test)]
    pub(crate) fn clipboard_granted(&self) -> bool {
        self.shared.lock().screen.clipboard()
    }

    /// Resume on the badge: clears a pause, here and in the helper. Never
    /// blocks.
    pub(crate) fn resume_full_control(&self) {
        {
            let mut st = self.shared.lock();
            let Some(Phase::Active(active)) = &mut st.screen.phase else {
                return;
            };
            if !active.paused {
                return;
            }
            active.paused = false;
            // Queued behind any command already sent, so nothing queued
            // before the pause slips through on the cleared halt.
            st.helper_send(json!({"cmd": "watch_resume"}));
            st.outbox
                .push(HostEvent::FullControl(FullControlEvent::Resumed));
        }
        self.shared.settle();
    }

    /// Full control as the badge shows it, if this session holds it.
    pub(crate) fn full_control(&self) -> Option<FullControlState> {
        self.shared.lock().screen.state()
    }
}

/// Whether `tool` is one of this module's.
pub(super) fn is_tool(tool: &str) -> bool {
    matches!(
        tool,
        "request_full_control"
            | "release_full_control"
            | "switch_display"
            | "computer_batch"
            | "read_clipboard"
            | "write_clipboard"
    ) || STEP_TOOLS.contains(&tool)
}

/// Routes one full-control or clipboard tool (`is_tool`).
pub(super) fn route(
    shared: &Arc<Shared>,
    conn: u64,
    request: &RelayRequest,
) -> Result<Value, Failure> {
    match request.tool.as_str() {
        "request_full_control" => request_full_control(shared, conn, request),
        "release_full_control" => {
            let spawn = shared.lock().screen_end(EndReason::Released);
            shared.settle();
            if spawn {
                shared.preview_start_helper();
            }
            Ok(json!({}))
        }
        "switch_display" => switch_display(shared, request),
        "computer_batch" => batch(shared, request),
        "read_clipboard" => clipboard(shared, conn, request, None),
        "write_clipboard" => {
            // Before any card: a refusal the person could not fix by allowing.
            let text = str_param(&request.params, "text")?;
            if text.encode_utf16().count() > MAX_CLIPBOARD_UNITS {
                return Err(Failure::with(
                    ErrorCode::UnsupportedByApp,
                    wire::CLIPBOARD_TOO_LONG,
                ));
            }
            clipboard(shared, conn, request, Some(text))
        }
        _ => step(shared, request),
    }
}

/// One full-control step: what a single call and a batch step both run.
fn step(shared: &Arc<Shared>, request: &RelayRequest) -> Result<Value, Failure> {
    match request.tool.as_str() {
        "screenshot" => screenshot(shared, request),
        "left_click" => left_click(shared, request),
        "type" => type_text(shared, request),
        "key" => key(shared, request),
        "scroll" => scroll(shared, request),
        "mouse_move" => mouse_move(shared, request),
        _ => Err(ErrorCode::Internal.into()),
    }
}

fn granted(active: &Active) -> Value {
    json!({
        "granted": true,
        "display": active.display,
        "shortcut": active.tap,
        "displays": active.listing,
    })
}

/// Asks for full-screen control: the helper first (the `"screen"`
/// capability, the console, Screen Recording), then the app-wide claim
/// (`in_use` naming the other chat), then the card (5 min). On allow the
/// watch tap starts and the displays are listed; the main one is current.
fn request_full_control(
    shared: &Arc<Shared>,
    conn: u64,
    request: &RelayRequest,
) -> Result<Value, Failure> {
    {
        let mut st = shared.lock();
        match &st.screen.phase {
            Some(Phase::Active(active)) => return Ok(granted(active)),
            Some(_) => {
                return Err(Failure::with(
                    ErrorCode::Cancelled,
                    wire::FULL_CONTROL_ALREADY_ASKING,
                ))
            }
            None => st.screen.phase = Some(Phase::Claiming),
        }
    }
    // Gives the reservation (and a claim made under it) back however this
    // request ends before the card, a panic included.
    let mut reserved = Reservation {
        shared,
        gen: None,
        carded: false,
    };
    shared.helper_call_full(Some(&request.id), None, json!({"cmd": "displays"}))?;
    // Not under `state`: the lock map is a leaf (R1).
    let gen = shared
        .locks
        .claim_screen(shared.session)
        .map_err(|chat| Failure::with(ErrorCode::InUse, wire::screen_in_use(&chat)))?;
    reserved.gen = Some(gen);
    let (tx, rx) = mpsc::channel();
    {
        let mut st = shared.lock();
        // The relay may have gone while the helper answered.
        if !st.relay_is(conn) || !matches!(st.screen.phase, Some(Phase::Claiming)) {
            // `reserved` takes `state` as it drops.
            drop(st);
            return Err(ErrorCode::Cancelled.into());
        }
        reserved.carded = true;
        st.screen.phase = Some(Phase::Asking {
            card: Card {
                request: request.id.clone(),
                answer: tx,
            },
            gen,
        });
        shared.emit(HostEvent::FullControl(FullControlEvent::Requested {
            request: request.id.clone(),
        }));
    }
    let answer = match rx.recv_timeout(shared.card_timeout()) {
        Ok(answer) => answer,
        Err(_) => {
            let mut st = shared.lock();
            if st.screen_withdraw_card(&request.id) {
                drop(st);
                shared.emit(HostEvent::AccessWithdrawn {
                    request: request.id.clone(),
                });
                shared.settle();
                // The withdrawal answered `Cancel`; a timeout is a no.
                CardAnswer::Deny
            } else {
                // Answered in the instant the wait gave up: take the answer.
                drop(st);
                rx.try_recv().unwrap_or(CardAnswer::Deny)
            }
        }
    };
    match answer {
        CardAnswer::Allow => {}
        CardAnswer::Deny => return Ok(json!({"granted": false})),
        CardAnswer::Cancel => return Err(ErrorCode::Cancelled.into()),
    }
    let started = start(shared, request, gen);
    if started.is_err() {
        let mut st = shared.lock();
        if matches!(st.screen.phase, Some(Phase::Starting { gen: g, .. }) if g == gen) {
            st.screen.phase = None;
            st.unclaimed_screen.push(gen);
        }
        // A stop may have overtaken a `watch_start` still queued: make sure.
        st.helper_send(json!({"cmd": "watch_stop"}));
        drop(st);
        shared.settle();
    }
    started
}

/// A `request_full_control`'s reservation before its card is up: dropped
/// without `carded`, it clears `Claiming` and hands back the claim it made.
struct Reservation<'a> {
    shared: &'a Arc<Shared>,
    gen: Option<u64>,
    carded: bool,
}

impl Drop for Reservation<'_> {
    fn drop(&mut self) {
        if self.carded {
            return;
        }
        {
            let mut st = self.shared.lock();
            if matches!(st.screen.phase, Some(Phase::Claiming)) {
                st.screen.phase = None;
            }
            if let Some(gen) = self.gen {
                st.unclaimed_screen.push(gen);
            }
        }
        self.shared.settle();
    }
}

/// The allowed half: the watch tap, the displays, then active.
fn start(shared: &Arc<Shared>, request: &RelayRequest, gen: u64) -> Result<Value, Failure> {
    let id = Some(request.id.as_str());
    let watch = shared.helper_call_full(id, None, json!({"cmd": "watch_start"}))?;
    let tap = watch.get("tap").and_then(Value::as_bool).unwrap_or(false);
    let listed = shared.helper_call_full(id, None, json!({"cmd": "displays"}))?;
    let (displays, main, listing) = parse_displays(&listed).ok_or(ErrorCode::Internal)?;
    let (reply, spawn) = {
        let mut st = shared.lock();
        // Stopped, revoked or Esc Esc'd while the helper set up.
        let paused = match st.screen.phase {
            Some(Phase::Starting { gen: g, paused }) if g == gen => paused,
            _ => return Err(ErrorCode::Cancelled.into()),
        };
        let active = Active {
            gen,
            paused,
            tap,
            display: main,
            displays,
            listing,
            shots: HashMap::new(),
        };
        let reply = granted(&active);
        st.screen.phase = Some(Phase::Active(active));
        st.outbox
            .push(HostEvent::FullControl(FullControlEvent::Started { tap }));
        if paused {
            st.outbox
                .push(HostEvent::FullControl(FullControlEvent::Paused));
        }
        (reply, st.preview_reconcile())
    };
    shared.settle();
    if spawn {
        shared.preview_start_helper();
    }
    Ok(reply)
}

/// `{"displays":[{"display","frame","main"}]}` → the ids, the main one
/// (else the first), and the list rebuilt from those three fields only (the
/// model's copy). `None` when malformed or empty.
fn parse_displays(listed: &Value) -> Option<(Vec<u64>, u64, Vec<Value>)> {
    let mut ids = Vec::new();
    let mut listing = Vec::new();
    let mut main = None;
    for d in listed.get("displays")?.as_array()? {
        let id = d.get("display")?.as_u64()?;
        let frame = numbers::<4>(d.get("frame"))?;
        let is_main = d.get("main").and_then(Value::as_bool) == Some(true);
        if is_main {
            main = Some(id);
        }
        ids.push(id);
        listing.push(json!({"display": id, "frame": frame, "main": is_main}));
    }
    let main = main.or_else(|| ids.first().copied())?;
    // The main display is the one marked, or else the first.
    for entry in &mut listing {
        entry["main"] = Value::from(entry["display"].as_u64() == Some(main));
    }
    Some((ids, main, listing))
}

/// The `display` param, if present.
fn display_param(params: &Value) -> Result<Option<u64>, Failure> {
    match params.get("display") {
        None | Some(Value::Null) => Ok(None),
        Some(d) => d
            .as_u64()
            .map(Some)
            .ok_or_else(|| ErrorCode::Internal.into()),
    }
}

/// Makes `display` (one listed at start) current; the preview follows.
fn switch_display(shared: &Arc<Shared>, request: &RelayRequest) -> Result<Value, Failure> {
    let display = display_param(&request.params)?.ok_or(ErrorCode::Internal)?;
    let spawn = {
        let mut st = shared.lock();
        let gen = st.screen.active()?.gen;
        let active = st.screen.active_mut(gen)?;
        if !active.displays.contains(&display) {
            return Err(ErrorCode::Internal.into());
        }
        active.display = display;
        // Its old shot may be stale (the person may have changed it since):
        // the next action needs a fresh screenshot.
        active.shots.remove(&display);
        st.preview_reconcile()
    };
    if spawn {
        shared.preview_start_helper();
    }
    Ok(json!({"display": display}))
}

/// The whole current display (or `display`, which becomes current), with
/// Orbit's own windows left out. Records the shot that later coordinates
/// are image pixels of. Works while paused: it moves nothing.
fn screenshot(shared: &Arc<Shared>, request: &RelayRequest) -> Result<Value, Failure> {
    let want = display_param(&request.params)?;
    let (gen, display) = {
        let st = shared.lock();
        let active = st.screen.active()?;
        let display = want.unwrap_or(active.display);
        if !active.displays.contains(&display) {
            return Err(ErrorCode::Internal.into());
        }
        (active.gen, display)
    };
    let _acting = preview::acting(
        shared,
        dock_step(ActedKind::Screenshot, display, None),
        None,
    );
    let mut result = shared.helper_call_full(
        Some(&request.id),
        Some(Guard::Screen { gen, act: false }),
        json!({"cmd": "screen_shot", "display": display, "exclude_pid": std::process::id()}),
    )?;
    let frame = numbers::<4>(result.get("frame"));
    let size = numbers::<2>(result.get("size")).filter(|s| s[0] > 0.0 && s[1] > 0.0);
    let (Some(frame), Some(size)) = (frame, size) else {
        return Err(ErrorCode::Internal.into());
    };
    if frame[2] <= 0.0 || frame[3] <= 0.0 {
        return Err(ErrorCode::WindowGone.into());
    }
    // Ended meanwhile: the image is still what the screen showed, so it is
    // returned; only the record and the dock's report are skipped.
    let spawn = {
        let mut st = shared.lock();
        match st.screen.active_mut(gen) {
            Ok(active) => {
                active.shots.insert(display, Shot { frame, size });
                let switched = std::mem::replace(&mut active.display, display) != display;
                st.outbox.push(acted(ActedKind::Screenshot, display, None));
                switched && st.preview_reconcile()
            }
            Err(_) => false,
        }
    };
    shared.settle();
    if spawn {
        shared.preview_start_helper();
    }
    result["display"] = Value::from(display);
    Ok(result)
}

/// The dock's report of a full-control step: no app, the display as the
/// window, the point as a fraction of the shot.
fn acted(action: ActedKind, display: u64, point: Option<[f32; 2]>) -> HostEvent {
    HostEvent::Acted(dock_step(action, display, point))
}

fn dock_step(action: ActedKind, display: u64, point: Option<[f32; 2]>) -> Acted {
    Acted {
        app: String::new(),
        action,
        window: Some(display),
        point,
    }
}

/// The param `key`, unless absent or `null`.
fn present<'a>(params: &'a Value, key: &str) -> Option<&'a Value> {
    params.get(key).filter(|v| !v.is_null())
}

fn finite(value: Option<&Value>) -> Result<f64, Failure> {
    value
        .and_then(Value::as_f64)
        .filter(|n| n.is_finite())
        .ok_or_else(|| ErrorCode::Internal.into())
}

/// Image pixels (x, y) of the current display's last screenshot → the
/// helper's `display`, `frame` and display points. No shot, or a point
/// outside it: `window_gone` (take a new screenshot).
fn locate(display: u64, shot: Option<Shot>, x: f64, y: f64) -> Result<Value, Failure> {
    let shot = shot.ok_or(ErrorCode::WindowGone)?;
    let (px, py) = to_points(shot, x, y).ok_or(ErrorCode::WindowGone)?;
    Ok(json!({"display": display, "frame": shot.frame, "x": px, "y": py}))
}

/// Where a pointer step lands, as a fraction of the shot.
fn fraction(shot: Option<Shot>, x: f64, y: f64) -> Option<[f32; 2]> {
    let [sw, sh] = shot?.size;
    Some([
        (x / sw).clamp(0.0, 1.0) as f32,
        (y / sh).clamp(0.0, 1.0) as f32,
    ])
}

/// One full-control action: active and not paused, `build` the helper
/// command from the current display and its shot, the call (voided if full
/// control ends meanwhile), then re-checked. A `paused` reply pauses here
/// too. `kind` and `point` (image pixels) are the dock's step.
fn act(
    shared: &Arc<Shared>,
    request: &RelayRequest,
    build: impl FnOnce(u64, Option<Shot>) -> Result<Value, Failure>,
    (kind, point): (ActedKind, Option<(f64, f64)>),
) -> Result<Value, Failure> {
    let (gen, display, shot) = {
        let st = shared.lock();
        let active = st.screen.active()?;
        if active.paused {
            return Err(ErrorCode::Paused.into());
        }
        (
            active.gen,
            active.display,
            active.shots.get(&active.display).copied(),
        )
    };
    let mut cmd = build(display, shot)?;
    let point = point.and_then(|(x, y)| fraction(shot, x, y));
    let _acting = preview::acting(shared, dock_step(kind.clone(), display, point), None);
    // One chat per app: the apps other chats hold are never to the helper,
    // in front, under the pointer or holding key focus. Read from the lock
    // map outside `state` (R1). Orbit's own pid rides along: Orbit in front
    // (the card just brought it there) is not a reason to refuse a click.
    // The action stays registered until the helper answers, so another
    // chat claiming an app meanwhile waits for it before acting there
    // (`Locks::wait_for_screen_actions`): `held` never goes stale mid-call.
    let action = shared.locks.begin_screen_action(shared.session);
    cmd["held"] = json!(action.held);
    cmd["exclude_pid"] = json!(std::process::id());
    let result = shared.helper_call_full(
        Some(&request.id),
        Some(Guard::Screen { gen, act: true }),
        cmd,
    );
    drop(action);
    {
        let mut st = shared.lock();
        match &result {
            Err(f) if f.code == ErrorCode::Paused => st.screen_pause(),
            Err(_) => {}
            // The helper did it: the model is told so even if control ended
            // meanwhile; only the dock's report is skipped then.
            Ok(_) if st.screen.active_mut(gen).is_err() => {}
            Ok(_) => st.outbox.push(acted(kind, display, point)),
        }
    }
    shared.settle();
    result
}

/// A click at image pixels (x, y): left or right, single or double, with
/// optional modifiers. The helper decides what each app's level allows.
fn left_click(shared: &Arc<Shared>, request: &RelayRequest) -> Result<Value, Failure> {
    let params = &request.params;
    let button = match present(params, "button") {
        None => "left",
        Some(b) => b
            .as_str()
            .filter(|b| matches!(*b, "left" | "right"))
            .ok_or(ErrorCode::Internal)?,
    };
    let count = match present(params, "count") {
        None => 1,
        Some(c) => c
            .as_u64()
            .filter(|c| matches!(c, 1 | 2))
            .ok_or(ErrorCode::Internal)?,
    };
    let modifiers: Vec<String> = match present(params, "modifiers") {
        None => Vec::new(),
        Some(m) => serde_json::from_value(m.clone()).map_err(|_| ErrorCode::Internal)?,
    };
    let (x, y) = (finite(params.get("x"))?, finite(params.get("y"))?);
    let kind = if button == "right" {
        ActedKind::RightClick
    } else if count == 2 {
        ActedKind::DoubleClick
    } else {
        ActedKind::Click
    };
    act(
        shared,
        request,
        |display, shot| {
            let mut cmd = locate(display, shot, x, y)?;
            cmd["cmd"] = json!("screen_click");
            cmd["button"] = json!(button);
            cmd["count"] = json!(count);
            cmd["modifiers"] = json!(modifiers);
            Ok(cmd)
        },
        (kind, Some((x, y))),
    )
}

/// Types `text` into whatever has keyboard focus.
fn type_text(shared: &Arc<Shared>, request: &RelayRequest) -> Result<Value, Failure> {
    let text = str_param(&request.params, "text")?;
    if text.is_empty() || text.encode_utf16().count() > MAX_TYPE_UNITS {
        return Err(ErrorCode::Internal.into());
    }
    act(
        shared,
        request,
        |_, _| Ok(json!({"cmd": "screen_type", "text": text})),
        (ActedKind::Type(text.to_owned()), None),
    )
}

/// Key combos such as `"cmd+shift+s return"`, `repeat` times (1–50).
fn key(shared: &Arc<Shared>, request: &RelayRequest) -> Result<Value, Failure> {
    let keys = str_param(&request.params, "keys")?;
    let repeat = match present(&request.params, "repeat") {
        None => 1,
        Some(r) => r
            .as_u64()
            .filter(|r| (1..=MAX_KEY_REPEAT).contains(r))
            .ok_or(ErrorCode::Internal)?,
    };
    if keys.trim().is_empty() {
        return Err(ErrorCode::Internal.into());
    }
    act(
        shared,
        request,
        |_, _| Ok(json!({"cmd": "screen_key", "keys": keys, "repeat": repeat})),
        (ActedKind::Key(keys.to_owned()), None),
    )
}

/// Scrolls at image pixels (x, y); positive `dy` down, positive `dx` right.
fn scroll(shared: &Arc<Shared>, request: &RelayRequest) -> Result<Value, Failure> {
    let params = &request.params;
    let (x, y) = (finite(params.get("x"))?, finite(params.get("y"))?);
    let (dx, dy) = (finite(params.get("dx"))?, finite(params.get("dy"))?);
    if dx.abs() > MAX_SCROLL || dy.abs() > MAX_SCROLL {
        return Err(ErrorCode::Internal.into());
    }
    act(
        shared,
        request,
        |display, shot| {
            let mut cmd = locate(display, shot, x, y)?;
            cmd["cmd"] = json!("screen_scroll");
            cmd["dx"] = json!(dx);
            cmd["dy"] = json!(dy);
            Ok(cmd)
        },
        (ActedKind::Scroll, Some((x, y))),
    )
}

/// Moves the pointer to image pixels (x, y).
fn mouse_move(shared: &Arc<Shared>, request: &RelayRequest) -> Result<Value, Failure> {
    let params = &request.params;
    let (x, y) = (finite(params.get("x"))?, finite(params.get("y"))?);
    act(
        shared,
        request,
        |display, shot| {
            let mut cmd = locate(display, shot, x, y)?;
            cmd["cmd"] = json!("screen_move");
            Ok(cmd)
        },
        (ActedKind::Move, Some((x, y))),
    )
}

/// Forgets a batch id's registration however the batch ends.
struct Batching<'a> {
    shared: &'a Shared,
    id: &'a str,
}

impl Drop for Batching<'_> {
    fn drop(&mut self) {
        self.shared.lock().batches.remove(self.id);
    }
}

/// Runs up to 20 full-control steps in order, stopping at the first error,
/// at a cancel, or when full control was paused or ended before the next
/// step. A failed step is never retried and nothing is replayed. The last
/// step's screenshot comes back as `last_image`, not inside its result.
fn batch(shared: &Arc<Shared>, request: &RelayRequest) -> Result<Value, Failure> {
    // First, so the entry the relay reader registered goes however this ends.
    let _batching = Batching {
        shared,
        id: &request.id,
    };
    let raw = request
        .params
        .get("steps")
        .and_then(Value::as_array)
        .ok_or(ErrorCode::Internal)?;
    if raw.is_empty() || raw.len() > MAX_BATCH_STEPS {
        return Err(ErrorCode::Internal.into());
    }
    let last = raw.len() - 1;
    let mut steps = Vec::with_capacity(raw.len());
    for (i, step) in raw.iter().enumerate() {
        let tool = str_param(step, "tool")?;
        if !STEP_TOOLS.contains(&tool) || (tool == "screenshot" && i != last) {
            return Err(ErrorCode::Internal.into());
        }
        let params = match present(step, "params") {
            None => json!({}),
            Some(p) if p.is_object() => p.clone(),
            Some(_) => return Err(ErrorCode::Internal.into()),
        };
        steps.push((tool.to_owned(), params));
    }

    let mut done: Vec<Value> = Vec::new();
    let mut stopped_at = None;
    let mut last_image = None;
    for (i, (tool, params)) in steps.into_iter().enumerate() {
        // Before each step: a cancel, a pause or an end stops the rest.
        let before = {
            let st = shared.lock();
            if st.batch_cancelled(&request.id) {
                Err(ErrorCode::Cancelled.into())
            } else {
                st.screen.active().and_then(|active| {
                    if active.paused && tool != "screenshot" {
                        Err(ErrorCode::Paused.into())
                    } else {
                        Ok(())
                    }
                })
            }
        };
        // The batch's own id, so a relay cancel reaches the step's command.
        let outcome = before.and_then(|()| {
            step(
                shared,
                &RelayRequest {
                    id: request.id.clone(),
                    tool: tool.clone(),
                    params,
                },
            )
        });
        match outcome {
            Ok(mut result) => {
                if i == last {
                    last_image = result.as_object_mut().and_then(|r| r.remove("jpeg"));
                }
                done.push(json!({"tool": tool, "ok": true, "result": result}));
            }
            Err(failure) => {
                let mut entry = json!({"tool": tool, "ok": false, "error": failure.code});
                if let Some(message) = failure.message {
                    entry["message"] = Value::from(message);
                }
                done.push(entry);
                stopped_at = Some(i);
                break;
            }
        }
    }
    let mut reply = json!({"steps": done});
    if let Some(i) = stopped_at {
        reply["stopped_at"] = Value::from(i);
    }
    if let Some(image) = last_image {
        reply["last_image"] = image;
    }
    Ok(reply)
}

/// `read_clipboard` (`text` is `None`) or `write_clipboard`: the session's
/// clipboard grant (the first call raises the card), then the helper.
fn clipboard(
    shared: &Arc<Shared>,
    conn: u64,
    request: &RelayRequest,
    text: Option<&str>,
) -> Result<Value, Failure> {
    ensure_clipboard(shared, conn, request)?;
    let cmd = match text {
        Some(text) => json!({"cmd": "clipboard_write", "text": text}),
        None => json!({"cmd": "clipboard_read"}),
    };
    // The grant is checked where the call is queued (`not_granted` with
    // `CLIPBOARD_ENDED` when it ended before); a revoke after that voids the
    // call. Once the helper has answered, its result stands.
    let guard = Guard::Clipboard {
        write: text.is_some(),
    };
    let result = shared.helper_call_full(Some(&request.id), Some(guard), cmd)?;
    match text {
        Some(_) => Ok(json!({})),
        None => {
            let text = result
                .get("text")
                .and_then(Value::as_str)
                .ok_or(ErrorCode::Internal)?;
            Ok(json!({"text": text}))
        }
    }
}

/// The clipboard grant, asking with the card (5 min) when there is none.
/// No card while Settings has the clipboard off: `blocked`.
fn ensure_clipboard(
    shared: &Arc<Shared>,
    conn: u64,
    request: &RelayRequest,
) -> Result<(), Failure> {
    if shared.lock().screen.clipboard {
        return Ok(());
    }
    // Off the lock: it reads the policy file.
    match shared.capability("clipboard") {
        Capability::On => {}
        Capability::Off => return Err(Failure::with(ErrorCode::Blocked, wire::CLIPBOARD_OFF)),
        Capability::MasterOff => {
            return Err(Failure::with(ErrorCode::Blocked, wire::COMPUTER_USE_OFF))
        }
    }
    let (tx, rx) = mpsc::channel();
    {
        let mut st = shared.lock();
        if st.screen.clipboard {
            return Ok(());
        }
        if !st.relay_is(conn) {
            return Err(ErrorCode::Cancelled.into());
        }
        if st.screen.clipboard_card.is_some() {
            return Err(ErrorCode::Internal.into());
        }
        st.screen.clipboard_card = Some(Card {
            request: request.id.clone(),
            answer: tx,
        });
        shared.emit(HostEvent::ClipboardRequested {
            request: request.id.clone(),
        });
    }
    let answer = match rx.recv_timeout(shared.card_timeout()) {
        Ok(answer) => answer,
        Err(_) => {
            let mut st = shared.lock();
            if st.screen_withdraw_card(&request.id) {
                drop(st);
                shared.emit(HostEvent::AccessWithdrawn {
                    request: request.id.clone(),
                });
                CardAnswer::Deny
            } else {
                drop(st);
                rx.try_recv().unwrap_or(CardAnswer::Deny)
            }
        }
    };
    match answer {
        CardAnswer::Allow => Ok(()),
        CardAnswer::Deny => Err(Failure::with(ErrorCode::NotGranted, wire::CLIPBOARD_DENIED)),
        CardAnswer::Cancel => Err(ErrorCode::Cancelled.into()),
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::computer_use::host::tests::{
        ask, fixture_sharing, fixture_with, wait_for, Client, Fixture, FAKE_HELPER,
    };
    use crate::computer_use::Locks;
    use std::time::{Duration, Instant};

    const CATCH_ALL: &str = r#"    *) printf '{"id":%s,"error":"internal"}\n' "$id" ;;"#;
    /// Full control and the clipboard, for the fake helper. `key` "slowpause"
    /// reports a mouse movement while it runs, then succeeds; `type`
    /// "escesc" reports Esc Esc and is halted `cancelled`; `type`
    /// "protected" is refused with a detail.
    const SCREEN_CASES: &str = r#"    *'"cmd":"displays"'*) DISPLAYS ;;
    *'"cmd":"watch_start"'*) WATCH printf '{"id":%s,"result":{"tap":true}}\n' "$id" ;;
    *'"cmd":"clipboard_write"'*'"text":"slow"'*) sleep 1; printf '{"id":%s,"result":{}}\n' "$id" ;;
    *'"cmd":"screen_type"'*'"text":"orbitfront"'*) printf '{"id":%s,"error":"blocked","detail":"orbit_in_front"}\n' "$id" ;;
    *'"cmd":"screen_key"'*'"keys":"held"'*) printf '{"id":%s,"error":"blocked","detail":"held_by_other_chat"}\n' "$id" ;;
    *'"cmd":"watch_stop"'*|*'"cmd":"watch_resume"'*|*'"cmd":"preview_start"'*|*'"cmd":"preview_stop"'*|*'"cmd":"clipboard_write"'*) printf '{"id":%s,"result":{}}\n' "$id" ;;
    *'"cmd":"screen_shot"'*) printf '{"id":%s,"result":{"jpeg":"SSSS","size":[1600,1000],"frame":[0,0,1440,900]}}\n' "$id" ;;
    *'"cmd":"screen_key"'*'"keys":"slowpause"'*) printf '{"screen_event":"pause"}\n'; sleep 0.3; printf '{"id":%s,"result":{"sent":%s}}\n' "$id" "$line" ;;
    *'"cmd":"screen_key"'*'"keys":"hang"'*) sleep 30 </dev/null >/dev/null ;;
    *'"cmd":"screen_key"'*'"keys":"slow"'*) sleep 1; printf '{"id":%s,"result":{"sent":%s}}\n' "$id" "$line" ;;
    *'"cmd":"screen_key"'*'"keys":"die"'*) exit 0 ;;
    *'"cmd":"screen_type"'*'"text":"escesc"'*) printf '{"screen_event":"stop"}\n'; printf '{"id":%s,"error":"cancelled"}\n' "$id" ;;
    *'"cmd":"screen_type"'*'"text":"protected"'*) printf '{"id":%s,"error":"blocked","detail":"pointer_over_protected"}\n' "$id" ;;
    *'"cmd":"screen_'*) printf '{"id":%s,"result":{"sent":%s}}\n' "$id" "$line" ;;
    *'"cmd":"clipboard_read"'*) printf '{"id":%s,"result":{"text":"hello"}}\n' "$id" ;;
"#;
    pub(crate) const TWO_DISPLAYS: &str = r#"printf '{"id":%s,"result":{"displays":[{"display":1,"frame":[0,0,1440,900],"main":true},{"display":2,"frame":[1440,0,1920,1080],"main":false}]}}\n' "$id""#;

    fn screen_helper(displays: &str) -> String {
        screen_helper_with(displays, "")
    }

    /// `watch` runs before `watch_start` answers (shell ending in `;`).
    pub(crate) fn screen_helper_with(displays: &str, watch: &str) -> String {
        assert!(FAKE_HELPER.contains(CATCH_ALL));
        let cases = SCREEN_CASES
            .replace("DISPLAYS", displays)
            .replace("WATCH", watch);
        FAKE_HELPER.replacen(CATCH_ALL, &format!("{cases}{CATCH_ALL}"), 1)
    }

    fn session(locks: Locks) -> (Fixture, Client) {
        let fx = fixture_sharing(&screen_helper(TWO_DISPLAYS), locks);
        fx.host.bind_peer(std::process::id());
        let c = Client::connect(&fx.host);
        (fx, c)
    }

    fn requested(e: &HostEvent) -> Option<String> {
        match e {
            HostEvent::FullControl(FullControlEvent::Requested { request }) => {
                Some(request.clone())
            }
            _ => None,
        }
    }

    /// Asks for full control, answers the card, returns the reply.
    fn full(fx: &Fixture, c: &mut Client, id: &str, allow: bool) -> Value {
        c.send(json!({"id": id, "tool": "request_full_control", "params": {}}));
        let seen = wait_for(&fx.host, |e| requested(e).is_some());
        let request = seen.iter().find_map(requested).unwrap();
        assert_eq!(request, id);
        assert_eq!(fx.host.full_control(), None, "nothing before the answer");
        fx.host.answer_full_control(&request, allow);
        c.recv().expect("a reply")
    }

    fn ended(fx: &Fixture, reason: EndReason) {
        wait_for(&fx.host, |e| {
            *e == HostEvent::FullControl(FullControlEvent::Ended { reason })
        });
    }

    fn sent(fx: &Fixture, cmd: &str) -> Vec<Value> {
        fx.log()
            .iter()
            .filter_map(|l| serde_json::from_str::<Value>(l).ok())
            .filter(|v| v["cmd"] == cmd)
            .collect()
    }

    /// Polls (≤ 2 s) until `cond` holds.
    fn until(what: &str, cond: impl Fn() -> bool) {
        let deadline = Instant::now() + Duration::from_secs(2);
        while !cond() {
            assert!(Instant::now() < deadline, "never happened: {what}");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn full_control_needs_the_card_and_the_screen_capability() {
        // The "screen" capability off: the helper refuses, no card.
        let blocked = fixture_with(&screen_helper(
            r#"printf '{"id":%s,"error":"blocked"}\n' "$id""#,
        ));
        blocked.host.bind_peer(std::process::id());
        let mut c = Client::connect(&blocked.host);
        let out = c.call("f", "request_full_control", json!({}));
        assert_eq!(out, json!({"id": "f", "error": "blocked"}));
        assert!(!blocked.host.drain().iter().any(|e| requested(e).is_some()));

        let locks = Locks::default();
        let (fx, mut c) = session(locks.clone());
        fx.host.set_label("Fix the README");
        let out = c.call("c0", "left_click", json!({"x": 1, "y": 1}));
        assert_eq!(out["error"], "not_granted");
        assert_eq!(out["message"], wire::FULL_CONTROL_INACTIVE);
        assert_eq!(
            full(&fx, &mut c, "f1", false),
            json!({"id": "f1", "result": {"granted": false}})
        );
        assert_eq!(fx.host.full_control(), None);
        assert!(sent(&fx, "watch_start").is_empty(), "a no starts nothing");
        // The reply lists the displays, so the model learns their ids.
        let listed = json!([
            {"display": 1, "frame": [0.0, 0.0, 1440.0, 900.0], "main": true},
            {"display": 2, "frame": [1440.0, 0.0, 1920.0, 1080.0], "main": false},
        ]);
        let granted = json!({"id": "f2", "result": {"granted": true, "display": 1, "shortcut": true, "displays": listed}});
        assert_eq!(full(&fx, &mut c, "f2", true), granted);
        wait_for(&fx.host, |e| {
            *e == HostEvent::FullControl(FullControlEvent::Started { tap: true })
        });
        assert_eq!(
            fx.host.full_control(),
            Some(FullControlState {
                paused: false,
                tap: true,
                display: 1
            })
        );
        // Asking again while it is held: no second card.
        let again = c.call("f3", "request_full_control", json!({}));
        assert_eq!(again["result"], granted["result"], "displays included");
        assert!(!fx.host.drain().iter().any(|e| requested(e).is_some()));

        // Another chat is refused at once, by this chat's title.
        let (other, mut oc) = session(locks);
        let out = oc.call("g", "request_full_control", json!({}));
        assert_eq!(out["error"], "in_use");
        assert_eq!(out["message"], wire::screen_in_use("Fix the README"));
        assert!(!other.host.drain().iter().any(|e| requested(e).is_some()));
        // Once released, it can ask.
        assert_eq!(
            c.call("r", "release_full_control", json!({})),
            json!({"id": "r", "result": {}})
        );
        ended(&fx, EndReason::Released);
        let out = full(&other, &mut oc, "g2", true);
        assert_eq!(out["result"]["granted"], true, "{out}");
    }

    #[test]
    fn screen_coordinates_convert_through_the_display_shot() {
        let (fx, mut c) = session(Locks::default());
        full(&fx, &mut c, "f", true);
        let early = c.call("c0", "left_click", json!({"x": 800, "y": 500}));
        assert_eq!(early, json!({"id": "c0", "error": "window_gone"}));
        let shot = c.call("s", "screenshot", json!({}));
        assert_eq!(
            shot,
            json!({"id": "s", "result": {
                "jpeg": "SSSS", "size": [1600, 1000], "frame": [0, 0, 1440, 900], "display": 1
            }})
        );
        let click = c.call("c1", "left_click", json!({"x": 800, "y": 500}));
        assert_eq!(click["result"]["sent"]["cmd"], "screen_click", "{click}");
        let sent = &click["result"]["sent"];
        assert_eq!(sent["display"], 1);
        assert_eq!(sent["x"].as_f64(), Some(720.0));
        assert_eq!(sent["y"].as_f64(), Some(450.0));
        assert_eq!(sent["button"], "left");
        assert_eq!(sent["count"], 1);
        let frame: Vec<f64> = serde_json::from_value(sent["frame"].clone()).unwrap();
        assert_eq!(frame, vec![0.0, 0.0, 1440.0, 900.0]);
        let moved = c.call("m", "mouse_move", json!({"x": 0, "y": 999}));
        assert_eq!(moved["result"]["sent"]["y"].as_f64(), Some(899.1));
        let out = c.call("c2", "left_click", json!({"x": 1600, "y": 1}));
        assert_eq!(out, json!({"id": "c2", "error": "window_gone"}));
        let scroll = c.call("sc", "scroll", json!({"x": 1, "y": 1, "dx": 0, "dy": 2001}));
        assert_eq!(scroll["error"], "internal", "scroll is bounded");
        // Another display: listed ones only; it has no shot yet.
        let bad = c.call("d0", "switch_display", json!({"display": 9}));
        assert_eq!(bad["error"], "internal");
        let ok = c.call("d1", "switch_display", json!({"display": 2}));
        assert_eq!(ok, json!({"id": "d1", "result": {"display": 2}}));
        assert_eq!(fx.host.full_control().unwrap().display, 2);
        let out = c.call("c3", "left_click", json!({"x": 1, "y": 1}));
        assert_eq!(out["error"], "window_gone", "display 2 has no shot");
        let kinds: Vec<_> = fx
            .host
            .drain()
            .into_iter()
            .filter_map(|e| match e {
                HostEvent::Acted(a) => Some((a.action, a.window, a.point)),
                _ => None,
            })
            .collect();
        assert_eq!(
            kinds,
            vec![
                (ActedKind::Screenshot, Some(1), None),
                (ActedKind::Click, Some(1), Some([0.5, 0.5])),
                (ActedKind::Move, Some(1), Some([0.0, 0.999])),
            ]
        );
    }

    #[test]
    fn screenshot_excludes_orbit() {
        let (fx, mut c) = session(Locks::default());
        full(&fx, &mut c, "f", true);
        c.call("s", "screenshot", json!({}));
        let shots = sent(&fx, "screen_shot");
        assert_eq!(shots.len(), 1);
        assert_eq!(shots[0]["exclude_pid"], std::process::id());
        assert_eq!(shots[0]["display"], 1);
        // A screenshot of another display makes it current.
        let out = c.call("s2", "screenshot", json!({"display": 2}));
        assert_eq!(out["result"]["display"], 2);
        assert_eq!(fx.host.full_control().unwrap().display, 2);
        // The dock streams the current display, Orbit left out.
        fx.host.set_preview_wanted(true);
        until("a display stream", || {
            sent(&fx, "preview_start")
                .iter()
                .any(|v| v["display"] == 2 && v["exclude_pid"] == std::process::id())
        });
    }

    #[test]
    fn a_pause_stops_the_batch_and_later_calls_until_resume() {
        let (fx, mut c) = session(Locks::default());
        full(&fx, &mut c, "f", true);
        c.call("s", "screenshot", json!({}));
        let out = c.call(
            "b",
            "computer_batch",
            json!({"steps": [
                {"tool": "key", "params": {"keys": "slowpause"}},
                {"tool": "left_click", "params": {"x": 10, "y": 10}},
                {"tool": "type", "params": {"text": "never"}},
            ]}),
        );
        let result = &out["result"];
        assert_eq!(result["stopped_at"], 1, "{out}");
        assert_eq!(
            result["steps"][0]["ok"], true,
            "the step in flight finishes"
        );
        assert_eq!(result["steps"][1]["error"], "paused");
        assert_eq!(result["steps"].as_array().unwrap().len(), 2);
        assert!(
            sent(&fx, "screen_click").is_empty(),
            "nothing after the pause"
        );
        assert!(sent(&fx, "screen_type").is_empty());
        wait_for(&fx.host, |e| {
            *e == HostEvent::FullControl(FullControlEvent::Paused)
        });
        assert!(fx.host.full_control().unwrap().paused);
        let later = c.call("c", "left_click", json!({"x": 10, "y": 10}));
        assert_eq!(later, json!({"id": "c", "error": "paused"}));
        // Looking still works; the app tools are not paused.
        assert!(c
            .call("s2", "screenshot", json!({}))
            .get("result")
            .is_some());
        fx.host.resume_full_control();
        wait_for(&fx.host, |e| {
            *e == HostEvent::FullControl(FullControlEvent::Resumed)
        });
        until("watch_resume", || sent(&fx, "watch_resume").len() == 1);
        let after = c.call("c2", "left_click", json!({"x": 10, "y": 10}));
        assert!(after.get("result").is_some(), "{after}");
        assert_eq!(sent(&fx, "screen_click").len(), 1, "nothing was replayed");
    }

    #[test]
    fn esc_esc_ends_full_control_but_keeps_app_grants() {
        let locks = Locks::default();
        let (fx, mut c) = session(locks.clone());
        ask(&fx, &mut c, json!({"apps": ["TextEdit"]}), true);
        full(&fx, &mut c, "f", true);
        let out = c.call("t", "type", json!({"text": "escesc"}));
        // The helper's own `cancelled`, or the host's (the stop line came
        // first and voided the call): either way, cancelled.
        assert_eq!(out["error"], "cancelled", "{out}");
        ended(&fx, EndReason::EscEsc);
        assert_eq!(fx.host.full_control(), None);
        until("watch_stop", || !sent(&fx, "watch_stop").is_empty());
        assert_eq!(fx.host.granted().len(), 1, "app grants stay");
        let later = c.call("c", "key", json!({"keys": "a"}));
        assert_eq!(later["error"], "not_granted");
        assert_eq!(later["message"], wire::FULL_CONTROL_INACTIVE);
        // The screen is free for another chat.
        assert!(locks
            .claim_screen(crate::computer_use::SessionId::next())
            .is_ok());
    }

    #[test]
    fn helper_details_reach_the_model() {
        let (fx, mut c) = session(Locks::default());
        full(&fx, &mut c, "f", true);
        for (id, tool, params, text) in [
            (
                "t",
                "type",
                json!({"text": "protected"}),
                wire::POINTER_OVER_PROTECTED,
            ),
            (
                "o",
                "type",
                json!({"text": "orbitfront"}),
                wire::ORBIT_IN_FRONT,
            ),
            (
                "h",
                "key",
                json!({"keys": "held"}),
                wire::HELD_BY_OTHER_CHAT,
            ),
        ] {
            let out = c.call(id, tool, params);
            assert_eq!(out, json!({"id": id, "error": "blocked", "message": text}));
        }
    }

    #[test]
    fn screen_commands_carry_other_chats_apps_and_orbits_pid() {
        let locks = Locks::default();
        let (fx, mut c) = session(locks.clone());
        let (other, mut oc) = session(locks);
        ask(&fx, &mut c, json!({"apps": ["Notes"]}), true);
        ask(&other, &mut oc, json!({"apps": ["TextEdit"]}), true);
        full(&fx, &mut c, "f", true);
        c.call("s", "screenshot", json!({}));
        let click = c.call("c", "left_click", json!({"x": 1, "y": 1}));
        let sent = &click["result"]["sent"];
        assert_eq!(
            sent["held"],
            json!(["com.apple.TextEdit"]),
            "only the other chat's"
        );
        assert_eq!(sent["exclude_pid"], std::process::id());
        let typed = c.call("t", "type", json!({"text": "hi"}));
        assert_eq!(
            typed["result"]["sent"]["held"],
            json!(["com.apple.TextEdit"])
        );
        // Released there: no longer held.
        oc.call("r", "app_release", json!({"app": "TextEdit"}));
        let key = c.call("k", "key", json!({"keys": "a"}));
        assert_eq!(key["result"]["sent"]["held"], json!([]));
    }

    #[test]
    fn a_failed_probe_gives_the_reservation_back() {
        let blocked = fixture_with(&screen_helper(
            r#"printf '{"id":%s,"error":"blocked"}\n' "$id""#,
        ));
        blocked.host.bind_peer(std::process::id());
        let mut c = Client::connect(&blocked.host);
        for id in ["a", "b"] {
            let out = c.call(id, "request_full_control", json!({}));
            assert_eq!(
                out,
                json!({"id": id, "error": "blocked"}),
                "not already-asking"
            );
        }
    }

    #[test]
    fn clipboard_off_with_computer_use_off_says_so() {
        let (fx, mut c) = session(Locks::default());
        fx.host.set_computer_use_enabled(false);
        let out = c.call("r", "read_clipboard", json!({}));
        assert_eq!(
            out,
            json!({"id": "r", "error": "blocked", "message": wire::COMPUTER_USE_OFF})
        );
    }

    #[test]
    fn withdrawing_cards_answers_cancelled_and_frees_the_screen() {
        let locks = Locks::default();
        let (fx, mut c) = session(locks.clone());
        // An open full-control card.
        c.send(json!({"id": "f", "tool": "request_full_control", "params": {}}));
        wait_for(&fx.host, |e| requested(e).is_some());
        fx.host.withdraw_cards(false, true);
        assert!(!screen_free(&locks), "the clipboard switch leaves it");
        fx.host.withdraw_cards(true, false);
        assert_eq!(c.recv().unwrap(), json!({"id": "f", "error": "cancelled"}));
        wait_for(
            &fx.host,
            |e| matches!(e, HostEvent::AccessWithdrawn { request } if request == "f"),
        );
        assert!(screen_free(&locks));
        // An open clipboard card.
        c.send(json!({"id": "r", "tool": "read_clipboard", "params": {}}));
        wait_for(&fx.host, |e| clip_requested(e).is_some());
        fx.host.withdraw_cards(true, true);
        assert_eq!(c.recv().unwrap(), json!({"id": "r", "error": "cancelled"}));
        wait_for(
            &fx.host,
            |e| matches!(e, HostEvent::AccessWithdrawn { request } if request == "r"),
        );
        assert!(!fx.host.clipboard_granted());
        // A request still probing the helper: its reservation goes, and so
        // does the claim it makes after.
        let slow = format!("sleep 0.3; {TWO_DISPLAYS}");
        let fx = fixture_sharing(&screen_helper(&slow), locks.clone());
        fx.host.bind_peer(std::process::id());
        let mut c = Client::connect(&fx.host);
        c.send(json!({"id": "p", "tool": "request_full_control", "params": {}}));
        crate::computer_use::host::tests::wait_inflight(&fx.host, "p");
        fx.host.withdraw_cards(true, false);
        assert_eq!(c.recv().unwrap(), json!({"id": "p", "error": "cancelled"}));
        assert!(
            !fx.host.drain().iter().any(|e| requested(e).is_some()),
            "no card"
        );
        assert!(screen_free(&locks));
    }

    #[test]
    fn a_clipboard_write_cut_off_by_a_revoke_may_have_happened() {
        let (fx, mut c) = session(Locks::default());
        clip(&fx, &mut c, "r", "read_clipboard", json!({}), true);
        assert!(fx.host.clipboard_granted());
        c.send(json!({"id": "w", "tool": "write_clipboard", "params": {"text": "slow"}}));
        crate::computer_use::host::tests::wait_inflight(&fx.host, "w");
        fx.host.revoke_clipboard();
        assert_eq!(
            c.recv().unwrap(),
            json!({"id": "w", "error": "cancelled", "message": wire::CLIPBOARD_WRITE_ENDED_MIDWAY})
        );
        assert!(!fx.host.clipboard_granted());
        // A later write never reaches the helper without a new card.
        c.send(json!({"id": "w2", "tool": "write_clipboard", "params": {"text": "x"}}));
        wait_for(&fx.host, |e| clip_requested(e).is_some());
    }

    fn clip_requested(e: &HostEvent) -> Option<String> {
        match e {
            HostEvent::ClipboardRequested { request } => Some(request.clone()),
            _ => None,
        }
    }

    fn clip(
        fx: &Fixture,
        c: &mut Client,
        id: &str,
        tool: &str,
        params: Value,
        allow: bool,
    ) -> Value {
        c.send(json!({"id": id, "tool": tool, "params": params}));
        let seen = wait_for(&fx.host, |e| clip_requested(e).is_some());
        let request = seen.iter().find_map(clip_requested).unwrap();
        fx.host.answer_clipboard(&request, allow);
        c.recv().expect("a reply")
    }

    #[test]
    fn snapshot_lists_apps_full_control_and_clipboard() {
        use crate::computer_use::host::GrantSnapshot;
        use crate::computer_use::Level;
        let (fx, mut c) = session(Locks::default());
        assert_eq!(fx.host.snapshot(), GrantSnapshot::default());
        ask(&fx, &mut c, json!({"apps": ["TextEdit"]}), true);
        full(&fx, &mut c, "f", true);
        clip(&fx, &mut c, "r", "read_clipboard", json!({}), true);
        let snap = fx.host.snapshot();
        let apps: Vec<(&str, Level)> = snap
            .apps
            .iter()
            .map(|a| (a.bundle.as_str(), a.level))
            .collect();
        assert_eq!(apps, vec![("com.apple.TextEdit", Level::Full)]);
        assert!(snap.full_control.is_some());
        assert_eq!(snap.full_control, fx.host.full_control());
        assert!(snap.clipboard && !snap.waiting);
        // A card open: waiting, until it is answered.
        c.send(json!({"id": "a2", "tool": "request_access", "params": {"apps": ["Calculator"]}}));
        let seen = wait_for(&fx.host, |e| matches!(e, HostEvent::AccessRequested { .. }));
        assert!(fx.host.snapshot().waiting);
        let request = seen
            .iter()
            .find_map(|e| match e {
                HostEvent::AccessRequested { request, .. } => Some(request.clone()),
                _ => None,
            })
            .unwrap();
        fx.host.answer_access(&request, false);
        c.recv().expect("the denial");
        assert!(!fx.host.snapshot().waiting);
    }

    #[test]
    fn clipboard_asks_once_per_session() {
        let (fx, mut c) = session(Locks::default());
        let no = clip(&fx, &mut c, "r0", "read_clipboard", json!({}), false);
        assert_eq!(
            no,
            json!({"id": "r0", "error": "not_granted", "message": wire::CLIPBOARD_DENIED})
        );
        assert!(
            sent(&fx, "clipboard_read").is_empty(),
            "nothing read on a no"
        );
        let yes = clip(&fx, &mut c, "r1", "read_clipboard", json!({}), true);
        assert_eq!(yes, json!({"id": "r1", "result": {"text": "hello"}}));
        let wrote = c.call("w", "write_clipboard", json!({"text": "bye"}));
        assert_eq!(wrote, json!({"id": "w", "result": {}}));
        assert_eq!(sent(&fx, "clipboard_write")[0]["text"], "bye");
        assert!(
            !fx.host.drain().iter().any(|e| clip_requested(e).is_some()),
            "asked once"
        );
        let big = "x".repeat(MAX_CLIPBOARD_UNITS + 1);
        let out = c.call("w2", "write_clipboard", json!({"text": big}));
        assert_eq!(
            out,
            json!({"id": "w2", "error": "unsupported_by_app", "message": wire::CLIPBOARD_TOO_LONG})
        );
        // The limit itself goes through to the helper.
        let most = "x".repeat(MAX_CLIPBOARD_UNITS);
        let out = c.call("w3", "write_clipboard", json!({"text": most}));
        assert_eq!(out, json!({"id": "w3", "result": {}}));
        assert_eq!(sent(&fx, "clipboard_write").len(), 2);
    }

    #[test]
    fn clipboard_off_in_settings_is_blocked_without_a_card() {
        let (fx, mut c) = session(Locks::default());
        fx.host.set_capabilities(vec![]);
        let out = c.call("r", "read_clipboard", json!({}));
        assert_eq!(
            out,
            json!({"id": "r", "error": "blocked", "message": wire::CLIPBOARD_OFF})
        );
        // Too long is refused before anything else, card or policy.
        let big = "x".repeat(MAX_CLIPBOARD_UNITS + 1);
        let out = c.call("w", "write_clipboard", json!({"text": big}));
        assert_eq!(out["message"], wire::CLIPBOARD_TOO_LONG);
        assert!(!fx.host.drain().iter().any(|e| clip_requested(e).is_some()));
        assert!(sent(&fx, "clipboard_read").is_empty());
    }

    fn screen_free(locks: &Locks) -> bool {
        let probe = crate::computer_use::SessionId::next();
        let free = locks.claim_screen(probe);
        if free.is_ok() {
            locks.release_all(probe);
        }
        free.is_ok()
    }

    #[test]
    fn a_helper_watchdog_restart_ends_full_control() {
        let locks = Locks::default();
        let (fx, mut c) = session(locks.clone());
        full(&fx, &mut c, "f", true);
        fx.host.set_helper_timeout(Duration::from_millis(300));
        for i in 0..3 {
            let id = format!("k{i}");
            let out = c.call(&id, "key", json!({"keys": "hang"}));
            assert_eq!(out, json!({"id": id, "error": "timeout"}));
        }
        ended(&fx, EndReason::HelperExited);
        assert_eq!(fx.host.full_control(), None);
        assert!(screen_free(&locks));
    }

    #[test]
    fn a_second_request_while_one_waits_is_refused() {
        let slow = format!("sleep 0.3; {TWO_DISPLAYS}");
        let fx = fixture_sharing(&screen_helper(&slow), Locks::default());
        fx.host.bind_peer(std::process::id());
        let mut c = Client::connect(&fx.host);
        let refused = json!({"error": "cancelled", "message": wire::FULL_CONTROL_ALREADY_ASKING});
        // The first is still probing the helper (reserved, no claim yet).
        c.send(json!({"id": "a", "tool": "request_full_control", "params": {}}));
        crate::computer_use::host::tests::wait_inflight(&fx.host, "a");
        let mut b = c.call("b", "request_full_control", json!({}));
        b.as_object_mut().unwrap().remove("id");
        assert_eq!(b, refused);
        // The first's card is up: still refused, still one card.
        let seen = wait_for(&fx.host, |e| requested(e).is_some());
        let mut b = c.call("b2", "request_full_control", json!({}));
        b.as_object_mut().unwrap().remove("id");
        assert_eq!(b, refused);
        let cards: Vec<_> = seen.iter().filter_map(requested).collect();
        assert_eq!(cards, vec!["a".to_owned()]);
        fx.host.answer_full_control("a", true);
        assert_eq!(c.recv().unwrap()["result"]["granted"], true);
    }

    #[test]
    fn switching_displays_needs_a_fresh_screenshot() {
        let (fx, mut c) = session(Locks::default());
        full(&fx, &mut c, "f", true);
        c.call("s", "screenshot", json!({}));
        assert!(c
            .call("c0", "left_click", json!({"x": 1, "y": 1}))
            .get("result")
            .is_some());
        c.call("d2", "switch_display", json!({"display": 2}));
        c.call("d1", "switch_display", json!({"display": 1}));
        let out = c.call("c1", "left_click", json!({"x": 1, "y": 1}));
        assert_eq!(out, json!({"id": "c1", "error": "window_gone"}));
        c.call("s2", "screenshot", json!({}));
        assert!(c
            .call("c2", "left_click", json!({"x": 1, "y": 1}))
            .get("result")
            .is_some());
    }

    #[test]
    fn a_pause_while_starting_is_applied_once_started() {
        let fx = fixture_sharing(
            &screen_helper_with(TWO_DISPLAYS, r#"printf '{"screen_event":"pause"}\n';"#),
            Locks::default(),
        );
        fx.host.bind_peer(std::process::id());
        let mut c = Client::connect(&fx.host);
        full(&fx, &mut c, "f", true);
        let seen = wait_for(&fx.host, |e| {
            *e == HostEvent::FullControl(FullControlEvent::Paused)
        });
        let order: Vec<_> = seen
            .iter()
            .filter(|e| matches!(e, HostEvent::FullControl(_)))
            .collect();
        assert_eq!(
            order,
            vec![
                &HostEvent::FullControl(FullControlEvent::Started { tap: true }),
                &HostEvent::FullControl(FullControlEvent::Paused),
            ]
        );
        assert!(fx.host.full_control().unwrap().paused);
        let out = c.call("k", "key", json!({"keys": "a"}));
        assert_eq!(out, json!({"id": "k", "error": "paused"}));
    }

    #[test]
    fn every_way_out_releases_the_screen_claim() {
        // The helper exits.
        let locks = Locks::default();
        let (fx, mut c) = session(locks.clone());
        full(&fx, &mut c, "f", true);
        assert!(!screen_free(&locks));
        let out = c.call("k", "key", json!({"keys": "die"}));
        assert_eq!(out["error"], "internal");
        ended(&fx, EndReason::HelperExited);
        assert!(screen_free(&locks), "helper exit");

        // The relay closes.
        let locks = Locks::default();
        let (fx, mut c) = session(locks.clone());
        full(&fx, &mut c, "f", true);
        drop(c);
        ended(&fx, EndReason::Revoked);
        assert!(screen_free(&locks), "relay close");

        // The card times out.
        let locks = Locks::default();
        let (fx, mut c) = session(locks.clone());
        fx.host.set_card_timeout(Duration::from_millis(200));
        let out = c.call("f", "request_full_control", json!({}));
        assert_eq!(out, json!({"id": "f", "result": {"granted": false}}));
        wait_for(
            &fx.host,
            |e| matches!(e, HostEvent::AccessWithdrawn { request } if request == "f"),
        );
        assert!(screen_free(&locks), "card timeout");

        // The relay cancels the card.
        let locks = Locks::default();
        let (fx, mut c) = session(locks.clone());
        c.send(json!({"id": "f", "tool": "request_full_control", "params": {}}));
        wait_for(&fx.host, |e| requested(e).is_some());
        assert!(!screen_free(&locks), "claimed while the card is up");
        c.send(json!({"cancel": "f"}));
        assert_eq!(c.recv().unwrap(), json!({"id": "f", "error": "cancelled"}));
        wait_for(
            &fx.host,
            |e| matches!(e, HostEvent::AccessWithdrawn { request } if request == "f"),
        );
        assert!(screen_free(&locks), "relay cancel");
    }

    #[test]
    fn stop_cancels_an_action_in_flight() {
        let (fx, mut c) = session(Locks::default());
        full(&fx, &mut c, "f", true);
        c.send(json!({"id": "k", "tool": "key", "params": {"keys": "slow"}}));
        crate::computer_use::host::tests::wait_inflight(&fx.host, "k");
        fx.host.stop_full_control();
        assert_eq!(
            c.recv().unwrap(),
            json!({"id": "k", "error": "cancelled", "message": wire::CONTROL_ENDED_MIDWAY})
        );
        ended(&fx, EndReason::Stopped);
    }

    #[test]
    fn stop_while_starting_ends_it() {
        let locks = Locks::default();
        let fx = fixture_sharing(
            &screen_helper_with(TWO_DISPLAYS, "sleep 0.5;"),
            locks.clone(),
        );
        fx.host.bind_peer(std::process::id());
        let mut c = Client::connect(&fx.host);
        c.send(json!({"id": "f", "tool": "request_full_control", "params": {}}));
        wait_for(&fx.host, |e| requested(e).is_some());
        fx.host.answer_full_control("f", true);
        crate::computer_use::host::tests::wait_inflight(&fx.host, "f");
        until("watch_start sent", || !sent(&fx, "watch_start").is_empty());
        fx.host.stop_full_control();
        assert_eq!(c.recv().unwrap(), json!({"id": "f", "error": "cancelled"}));
        ended(&fx, EndReason::Stopped);
        assert_eq!(fx.host.full_control(), None);
        assert!(screen_free(&locks));
        assert!(!fx
            .host
            .drain()
            .iter()
            .any(|e| matches!(e, HostEvent::FullControl(FullControlEvent::Started { .. }))));
    }

    #[test]
    fn revoke_all_frees_the_screen_for_another_chat() {
        let locks = Locks::default();
        let (a, mut ac) = session(locks.clone());
        let (b, mut bc) = session(locks);
        full(&a, &mut ac, "f", true);
        assert_eq!(
            bc.call("g", "request_full_control", json!({}))["error"],
            "in_use"
        );
        a.host.revoke_all();
        let out = full(&b, &mut bc, "g2", true);
        assert_eq!(out["result"]["granted"], true, "{out}");
    }

    #[test]
    fn stop_full_control_keeps_app_grants_and_revoke_all_ends_everything() {
        let locks = Locks::default();
        let (fx, mut c) = session(locks.clone());
        ask(&fx, &mut c, json!({"apps": ["TextEdit"]}), true);
        full(&fx, &mut c, "f", true);
        clip(&fx, &mut c, "r", "read_clipboard", json!({}), true);
        fx.host.stop_full_control();
        ended(&fx, EndReason::Stopped);
        assert_eq!(fx.host.full_control(), None);
        assert_eq!(fx.host.granted().len(), 1, "app grants stay");
        let read = c.call("r2", "read_clipboard", json!({}));
        assert_eq!(read["result"]["text"], "hello", "the clipboard stays");
        assert!(locks
            .claim_screen(crate::computer_use::SessionId::next())
            .is_ok());

        // Revoking everything ends full control, the clipboard and the apps.
        let (fx, mut c) = session(Locks::default());
        ask(&fx, &mut c, json!({"apps": ["TextEdit"]}), true);
        full(&fx, &mut c, "f", true);
        clip(&fx, &mut c, "r", "read_clipboard", json!({}), true);
        fx.host.revoke_all();
        ended(&fx, EndReason::Revoked);
        assert_eq!(fx.host.full_control(), None);
        assert!(fx.host.granted().is_empty());
        c.send(json!({"id": "r3", "tool": "read_clipboard", "params": {}}));
        wait_for(&fx.host, |e| clip_requested(e).is_some());
    }
}
