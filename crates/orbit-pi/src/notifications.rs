//! Notification channels for background agent events: a system banner, the
//! alert sound, and an in-app toast.
//!
//! Three independent channels, all persisted to
//! `~/.orbit-pi/notifications.json` alongside the other UI prefs:
//! **desktop** — a system banner, **sound** — the system alert sound, and
//! **toasts** — the in-app card that stands in for the banner while the
//! window is frontmost. Banner and sound are suppressed while the window is
//! frontmost (the transcript is the notification then, and a banner over a
//! window you are reading is noise); the toast channel is what those events
//! surface through instead.
//!
//! On macOS banners go through
//! `UNUserNotificationCenter` when Orbit runs from its `.app` bundle — the
//! only API that attributes the banner to Orbit itself. A bare `cargo run`
//! binary cannot use that API (it raises without a bundle), so it falls back
//! to `osascript`'s `display notification`, whose banner macOS attributes to
//! Script Editor; Settings says so rather than pretending otherwise. A
//! bundled banner carries the session path in its identifier, and the
//! notification delegate routes a click back to that session.
//!
//! On Windows and Linux banners are GPUI's own system notifications (WinRT
//! toasts and `org.freedesktop.Notifications`), see [`system`]. macOS keeps
//! its own path because the notification center has a single delegate, and
//! installing GPUI's would replace the one here.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use gpui::App;
use serde_json::Value;

/// Prefix marking a banner identifier as carrying a session path, so a
/// clicked banner knows which session to open.
const SESSION_PREFIX: &str = "orbit-session:";

/// A session path parked by the notification delegate. The ObjC callback has
/// no `App` handle, so it writes here and the heartbeat (`OrbitApp::tick`)
/// drains it on the UI thread.
static CLICKED_SESSION: Mutex<Option<String>> = Mutex::new(None);

/// Install the click handler that routes a clicked banner back to its
/// session. Called once during startup, before the first window opens.
///
/// macOS parks the click for the heartbeat ([`take_clicked_session`]), and
/// has none without a bundle: osascript banners have no click callback.
/// Elsewhere `on_click` runs directly, with the session the banner was about.
pub fn init(on_click: impl FnMut(Option<PathBuf>, &mut App) + 'static, cx: &mut App) {
    #[cfg(target_os = "macos")]
    if !cfg!(test) {
        notification_delegate::install();
        return;
    }
    #[cfg(any(target_os = "linux", target_os = "freebsd"))]
    linux::find_players_in_background();
    system::init(on_click, cx);
}

/// The session a clicked banner pointed at, if one is waiting to be routed.
pub fn take_clicked_session() -> Option<String> {
    CLICKED_SESSION.lock().ok().and_then(|mut slot| slot.take())
}

/// System sound played by the sound channel. A stock macOS alert — no asset
/// to ship, and the user can tune it with the system volume.
#[cfg(target_os = "macos")]
const SOUND_NAME: &str = "Glass";

/// Longest notification body kept, in characters. Smart-reply cutoffs and
/// Notification Center both truncate anyway; a preview is what gets read.
pub(crate) const BODY_PREVIEW_CHARS: usize = 180;

/// Longest title / subtitle kept, in characters.
const LINE_PREVIEW_CHARS: usize = 64;

/// The three notification channels, persisted between runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Prefs {
    /// Show a system banner for background events.
    pub desktop: bool,
    /// Play the alert sound for background events.
    pub sound: bool,
    /// Show an in-app toast for background events while the window is up.
    pub toasts: bool,
}

impl Default for Prefs {
    fn default() -> Self {
        Self {
            desktop: true,
            sound: true,
            toasts: true,
        }
    }
}

impl Prefs {
    fn persist_path() -> PathBuf {
        crate::platform::home_dir()
            .join(".orbit-pi")
            .join("notifications.json")
    }

    pub fn load() -> Self {
        let Ok(raw) = std::fs::read_to_string(Self::persist_path()) else {
            return Self::default();
        };
        serde_json::from_str::<Value>(&raw)
            .map(|value| Self::from_value(&value))
            .unwrap_or_default()
    }

    /// Read prefs from JSON, falling back to defaults per field so a partial
    /// or malformed file never silences a channel by accident.
    fn from_value(value: &Value) -> Self {
        let mut prefs = Self::default();
        if let Some(desktop) = value.get("desktop").and_then(Value::as_bool) {
            prefs.desktop = desktop;
        }
        if let Some(sound) = value.get("sound").and_then(Value::as_bool) {
            prefs.sound = sound;
        }
        if let Some(toasts) = value.get("toasts").and_then(Value::as_bool) {
            prefs.toasts = toasts;
        }
        prefs
    }

    pub fn persist(self) {
        let path = Self::persist_path();
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let _ = std::fs::write(
            path,
            serde_json::json!({
                "desktop": self.desktop,
                "sound": self.sound,
                "toasts": self.toasts,
            })
            .to_string(),
        );
    }
}

/// How macOS currently treats Orbit's banners. `Unbundled` is the honest
/// state of a `cargo run` binary: there is no app identity to attribute a
/// notification to, so the osascript fallback speaks as Script Editor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DesktopAuth {
    Unknown,
    /// Only macOS can observe the system's notification authorization, so
    /// these two are never constructed elsewhere.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    Granted,
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    Denied,
    /// The process is not a `.app` bundle, so banners go out through the
    /// osascript fallback and macOS attributes them to Script Editor. Only
    /// macOS reaches this state; other platforms report [`Unknown`].
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    Unbundled,
    /// No notification service answers on the session bus (Linux), so there
    /// is nothing to show a banner.
    #[cfg_attr(not(any(target_os = "linux", target_os = "freebsd")), allow(dead_code))]
    NoService,
}

/// Collapse whitespace and truncate on a word boundary. Notification bodies
/// arrive as model output: multi-line markdown would otherwise render as a
/// wall of text in a banner — or toast — that shows a few lines.
pub(crate) fn preview(text: &str, max_chars: usize) -> String {
    // Split first, then drop non-whitespace control characters: filtering
    // before the split would glue words together across the removed spaces.
    let collapsed = text
        .split_whitespace()
        .map(|word| word.chars().filter(|c| !c.is_control()).collect::<String>())
        .collect::<Vec<_>>()
        .join(" ");
    if collapsed.chars().count() <= max_chars {
        return collapsed;
    }
    // `nth(max_chars)` is the byte offset just past the last kept character.
    let cut = collapsed
        .char_indices()
        .nth(max_chars)
        .map(|(ix, _)| ix)
        .unwrap_or(collapsed.len());
    let end = collapsed[..cut]
        .rfind(' ')
        .filter(|space| *space >= cut / 2)
        .unwrap_or(cut);
    format!("{}…", collapsed[..end].trim_end())
}

/// Post a system banner. Never blocks: every platform hands the work to the
/// system or to a thread of its own.
pub fn notify(session: Option<&Path>, title: &str, subtitle: &str, body: &str, cx: &App) {
    let title = preview(title, LINE_PREVIEW_CHARS);
    let subtitle = preview(subtitle, LINE_PREVIEW_CHARS);
    let body = preview(body, BODY_PREVIEW_CHARS);
    // Tests take the GPUI path on every platform: its test platform records
    // the banner instead of raising a real one on the developer's desktop.
    #[cfg(target_os = "macos")]
    if !cfg!(test) {
        if is_bundled() {
            post_banner(session, &title, &subtitle, &body);
        } else {
            post_osascript(&title, &subtitle, &body);
        }
        return;
    }
    system::show(session, &title, &subtitle, &body, cx);
}

/// Banner identifier. A session banner encodes the session file path so a
/// click can route back to it; one without a session falls back to a
/// per-process sequence that merely keeps identifiers unique.
fn banner_identifier(session: Option<&Path>) -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(0);
    match session {
        Some(path) => format!("{SESSION_PREFIX}{}", path.to_string_lossy()),
        None => format!("orbit-{}", NEXT.fetch_add(1, Ordering::Relaxed)),
    }
}

/// The session a banner identifier names, if it names one.
fn session_in(identifier: &str) -> Option<&str> {
    identifier.strip_prefix(SESSION_PREFIX)
}

// ── Windows and Linux ───────────────────────────────────────────────────

/// Banners through GPUI's system notifications.
///
/// GPUI gives no answer about delivery: a failed banner is logged there, off
/// the UI thread.
mod system {
    use super::*;
    use gpui::SystemNotification;

    pub(super) fn init(
        mut on_click: impl FnMut(Option<PathBuf>, &mut App) + 'static,
        cx: &mut App,
    ) {
        // Windows drops banners from a process without an identity. The
        // installer's shortcuts carry the same id, which keeps a pinned Orbit
        // and its window one taskbar button.
        cx.set_app_identity(crate::bug_report::APP_ID, "Orbit Pi");
        cx.on_system_notification_response(move |response, cx| {
            on_click(session_in(&response.tag).map(PathBuf::from), cx);
        });
    }

    pub(super) fn show(session: Option<&Path>, title: &str, subtitle: &str, body: &str, cx: &App) {
        let body = body_text(subtitle, body);
        let body = if cfg!(any(target_os = "linux", target_os = "freebsd")) {
            escape_markup(&body)
        } else {
            body
        };
        cx.show_system_notification(SystemNotification {
            tag: banner_identifier(session).into(),
            title: title.to_string().into(),
            body: body.into(),
            actions: Vec::new(),
        });
    }

    /// These banners have no subtitle, so it becomes the body's first line.
    fn body_text(subtitle: &str, body: &str) -> String {
        [subtitle, body]
            .into_iter()
            .filter(|line| !line.is_empty())
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// The freedesktop body is a small HTML-like markup, so agent text such as
    /// `Vec<String>` would lose its tag or fail to parse.
    fn escape_markup(text: &str) -> String {
        text.replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;")
    }

    #[test]
    fn the_subtitle_leads_the_body() {
        assert_eq!(body_text("Turn finished", "Done."), "Turn finished\nDone.");
        assert_eq!(body_text("", "Done."), "Done.");
        assert_eq!(body_text("5-hour limit", ""), "5-hour limit");
    }

    #[test]
    fn agent_text_is_not_markup() {
        assert_eq!(
            escape_markup("Vec<String> && &lt;"),
            "Vec&lt;String&gt; &amp;&amp; &amp;lt;"
        );
    }
}

#[cfg(windows)]
pub fn play_sound() {
    use windows_sys::Win32::Media::Audio::{PlaySoundW, SND_ALIAS, SND_NODEFAULT, SND_SYNC};

    // Opening the audio device can take a moment, so not on the UI thread.
    std::thread::spawn(|| {
        // The user's own choice for this system event, in Sound settings.
        let alias: Vec<u16> = "SystemAsterisk\0".encode_utf16().collect();
        // SAFETY: `alias` is NUL-terminated and outlives this synchronous
        // call; an alias needs no module handle.
        unsafe {
            PlaySoundW(
                alias.as_ptr(),
                std::ptr::null_mut(),
                SND_ALIAS | SND_SYNC | SND_NODEFAULT,
            );
        }
    });
}

#[cfg(any(target_os = "linux", target_os = "freebsd"))]
pub fn play_sound() {
    linux::play();
}

/// Whether the alert sound can be heard. Linux needs a working player from
/// the desktop; until the search at startup finishes the answer is yes.
pub fn sound_available() -> bool {
    #[cfg(any(target_os = "linux", target_os = "freebsd"))]
    return linux::sound_available();
    #[cfg(not(any(target_os = "linux", target_os = "freebsd")))]
    true
}

/// The alert sound on Linux. There is no system call for one, so Orbit runs
/// whichever common player the desktop has. Finding and choosing one is
/// compiled for tests everywhere.
#[cfg(any(target_os = "linux", target_os = "freebsd", test))]
mod linux {
    use std::path::{Path, PathBuf};

    /// The freedesktop sound theme's message sound, by name and as a file.
    const SOUND_ID: &str = "message-new-instant";
    const SOUND_FILE: &str = "/usr/share/sounds/freedesktop/stereo/message-new-instant.oga";

    #[derive(Debug, PartialEq, Eq)]
    pub(super) struct Player {
        program: PathBuf,
        args: Vec<&'static str>,
    }

    /// The players on `dirs` that could make the sound, best first.
    /// `canberra-gtk-play` follows the user's sound theme; the PipeWire and
    /// PulseAudio players need the file.
    pub(super) fn find_players(dirs: &[PathBuf], sound_file: &Path) -> Vec<Player> {
        [
            ("canberra-gtk-play", vec!["-i", SOUND_ID], true),
            ("pw-play", vec![SOUND_FILE], sound_file.is_file()),
            ("paplay", vec![SOUND_FILE], sound_file.is_file()),
        ]
        .into_iter()
        .filter(|(_, _, usable)| *usable)
        .filter_map(|(name, args, _)| {
            let program = dirs
                .iter()
                .map(|dir| dir.join(name))
                .find(|path| path.is_file())?;
            Some(Player { program, args })
        })
        .collect()
    }

    /// Run the players in turn until one succeeds; whether any did. An
    /// installed player can still fail: `pw-play` has no PipeWire to talk to
    /// on a PulseAudio desktop.
    pub(super) fn play_first_working(
        players: &[Player],
        mut run: impl FnMut(&Player) -> Result<(), String>,
    ) -> bool {
        players.iter().any(|player| match run(player) {
            Ok(()) => true,
            Err(error) => {
                eprintln!(
                    "Orbit: {} could not play the alert sound: {error}",
                    player.program.display()
                );
                false
            }
        })
    }

    #[cfg(any(target_os = "linux", target_os = "freebsd"))]
    pub(super) use live::*;

    #[cfg(any(target_os = "linux", target_os = "freebsd"))]
    mod live {
        use super::*;
        use std::process::{Command, Stdio};
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::sync::OnceLock;

        static PLAYERS: OnceLock<Vec<Player>> = OnceLock::new();
        /// The last alert could not be played by any of them.
        static FAILED: AtomicBool = AtomicBool::new(false);

        fn players() -> &'static [Player] {
            PLAYERS.get_or_init(|| {
                let path = std::env::var_os("PATH").unwrap_or_default();
                let dirs: Vec<PathBuf> = std::env::split_paths(&path).collect();
                find_players(&dirs, Path::new(SOUND_FILE))
            })
        }

        pub(in super::super) fn find_players_in_background() {
            std::thread::spawn(players);
        }

        pub(in super::super) fn sound_available() -> bool {
            PLAYERS.get().is_none_or(|players| !players.is_empty())
                && !FAILED.load(Ordering::Relaxed)
        }

        /// Play on a thread of its own, which also reaps the players.
        pub(in super::super) fn play() {
            std::thread::spawn(|| {
                let played = play_first_working(players(), run);
                FAILED.store(!played, Ordering::Relaxed);
            });
        }

        fn run(player: &Player) -> Result<(), String> {
            let output = Command::new(&player.program)
                .args(&player.args)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::piped())
                .output()
                .map_err(|error| error.to_string())?;
            if output.status.success() {
                return Ok(());
            }
            let said = String::from_utf8_lossy(&output.stderr);
            Err(format!("{} {}", output.status, said.trim()))
        }
    }

    #[cfg(test)]
    fn names(players: &[Player]) -> Vec<String> {
        players
            .iter()
            .map(|player| player.program.file_name().unwrap().to_string_lossy().into())
            .collect()
    }

    #[test]
    fn a_player_is_used_only_when_it_can_make_the_sound() {
        let dir = tempfile::tempdir().expect("temp dir");
        let dirs = [dir.path().to_path_buf()];
        let sound = dir.path().join("sound.oga");
        assert!(find_players(&dirs, &sound).is_empty());

        for name in ["paplay", "pw-play", "canberra-gtk-play"] {
            std::fs::write(dir.path().join(name), "").unwrap();
        }
        assert_eq!(
            names(&find_players(&dirs, &sound)),
            ["canberra-gtk-play"],
            "the others have no file to play"
        );

        std::fs::write(&sound, "").unwrap();
        assert_eq!(
            names(&find_players(&dirs, &sound)),
            ["canberra-gtk-play", "pw-play", "paplay"]
        );
    }

    #[test]
    fn a_failed_player_hands_over_to_the_next() {
        let players = ["pw-play", "paplay", "unreached"].map(|name| Player {
            program: name.into(),
            args: Vec::new(),
        });
        let mut tried = Vec::new();
        let played = play_first_working(&players, |player| {
            tried.push(player.program.clone());
            if player.program == Path::new("paplay") {
                Ok(())
            } else {
                Err("Host is down".into())
            }
        });
        assert!(played);
        assert_eq!(tried, [PathBuf::from("pw-play"), PathBuf::from("paplay")]);

        assert!(!play_first_working(&players, |_| Err("no".into())));
        assert!(!play_first_working(&[], |_| Ok(())));
    }
}

// ── macOS ───────────────────────────────────────────────────────────────

/// Whether the process runs from a `.app` bundle. The UserNotifications
/// framework raises without a bundle identifier, so this gate is what keeps
/// `cargo run` from crashing.
#[cfg(target_os = "macos")]
fn is_bundled() -> bool {
    objc2_foundation::NSBundle::mainBundle()
        .bundleIdentifier()
        .is_some()
}

/// Post through `UNUserNotificationCenter` — the banner carries Orbit's own
/// name and icon. No sound is attached: the sound channel plays separately,
/// so the two switches never double up.
#[cfg(target_os = "macos")]
fn post_banner(session: Option<&Path>, title: &str, subtitle: &str, body: &str) {
    use objc2_foundation::NSString;
    use objc2_user_notifications::{
        UNMutableNotificationContent, UNNotificationRequest, UNUserNotificationCenter,
    };

    let content = UNMutableNotificationContent::new();
    content.setTitle(&NSString::from_str(title));
    if !subtitle.is_empty() {
        content.setSubtitle(&NSString::from_str(subtitle));
    }
    content.setBody(&NSString::from_str(body));
    let request = UNNotificationRequest::requestWithIdentifier_content_trigger(
        &NSString::from_str(&banner_identifier(session)),
        &content,
        None,
    );
    UNUserNotificationCenter::currentNotificationCenter()
        .addNotificationRequest_withCompletionHandler(&request, None);
}

/// Fallback for unbundled dev builds: AppleScript Standard Additions.
/// `osascript` only receives `argv` when running a script *file*, so the
/// strings are escaped into the statement instead.
#[cfg(target_os = "macos")]
fn post_osascript(title: &str, subtitle: &str, body: &str) {
    use std::process::{Command, Stdio};

    let script = format!(
        "display notification \"{}\" with title \"{}\" subtitle \"{}\"",
        applescript_literal(body),
        applescript_literal(title),
        applescript_literal(subtitle),
    );
    let _ = Command::new("/usr/bin/osascript")
        .args(["-e", &script])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
}

/// Escape a string for an AppleScript double-quoted literal. `preview`
/// already removed control characters, so backslashes and quotes are the
/// whole grammar that matters.
#[cfg(target_os = "macos")]
fn applescript_literal(text: &str) -> String {
    text.replace('\\', "\\\\").replace('"', "\\\"")
}

#[cfg(target_os = "macos")]
pub fn play_sound() {
    use objc2_app_kit::NSSound;
    use objc2_foundation::NSString;

    if let Some(sound) = NSSound::soundNamed(&NSString::from_str(SOUND_NAME)) {
        sound.play();
    }
}

/// Record the session a click announced. Only paths Orbit itself wrote are
/// routed; anything else (another app's banner, a stale one) is ignored.
#[cfg(target_os = "macos")]
fn record_click(identifier: &str) {
    let Some(path) = session_in(identifier) else {
        return;
    };
    if let Ok(mut slot) = CLICKED_SESSION.lock() {
        *slot = Some(path.to_string());
    }
}

#[cfg(target_os = "macos")]
mod notification_delegate {
    use std::sync::OnceLock;

    use objc2::rc::Retained;
    use objc2::runtime::{NSObject, NSObjectProtocol, ProtocolObject};
    use objc2::{define_class, msg_send, AllocAnyThread};
    use objc2_user_notifications::{
        UNNotificationResponse, UNUserNotificationCenter, UNUserNotificationCenterDelegate,
    };

    use super::record_click;

    define_class!(
        // SAFETY: `NSObject` has no subclassing requirements, the class holds
        // no ivars, and it implements only the delegate protocol, whose
        // methods the notification center calls on the main thread.
        #[unsafe(super(NSObject))]
        #[name = "OrbitNotificationDelegate"]
        struct NotificationDelegate;

        unsafe impl NSObjectProtocol for NotificationDelegate {}

        unsafe impl UNUserNotificationCenterDelegate for NotificationDelegate {
            #[unsafe(
                method(userNotificationCenter:didReceiveNotificationResponse:withCompletionHandler:)
            )]
            fn did_receive(
                &self,
                _center: &UNUserNotificationCenter,
                response: &UNNotificationResponse,
                completion: &block2::DynBlock<dyn Fn()>,
            ) {
                record_click(&response.notification().request().identifier().to_string());
                completion.call(());
            }
        }
    );

    impl NotificationDelegate {
        fn new() -> Retained<Self> {
            let this = Self::alloc().set_ivars(());
            // SAFETY: `NSObject`'s `init` has no requirements; the object was
            // just allocated with this class and its (empty) ivars.
            unsafe { msg_send![super(this), init] }
        }
    }

    /// Install the delegate that turns a banner click into a session to
    /// reopen. `UNUserNotificationCenter` keeps its delegate weak, so the
    /// app owns one for the process lifetime.
    pub(super) fn install() {
        if !super::is_bundled() {
            return;
        }
        static DELEGATE: OnceLock<Retained<NotificationDelegate>> = OnceLock::new();
        let delegate = DELEGATE.get_or_init(NotificationDelegate::new);
        let protocol = ProtocolObject::from_ref(&**delegate);
        UNUserNotificationCenter::currentNotificationCenter().setDelegate(Some(protocol));
    }
}

/// Ask macOS for permission to post banners. The system prompt appears only
/// while the decision is `NotDetermined`; the answer is read back later
/// through [`permission`]. A no-op without a bundle — the osascript fallback
/// answers to Script Editor's own permission.
#[cfg(target_os = "macos")]
pub fn request_permission() {
    use block2::RcBlock;
    use objc2::runtime::Bool;
    use objc2_foundation::NSError;
    use objc2_user_notifications::{UNAuthorizationOptions, UNUserNotificationCenter};

    if !is_bundled() {
        return;
    }
    let handler = RcBlock::new(|_granted: Bool, _error: *mut NSError| {});
    UNUserNotificationCenter::currentNotificationCenter()
        .requestAuthorizationWithOptions_completionHandler(UNAuthorizationOptions::Alert, &handler);
}

/// Read the current banner authorization. Blocks briefly on the framework's
/// completion handler, so call it from a background executor thread, never
/// from the UI thread.
#[cfg(target_os = "macos")]
pub fn permission() -> DesktopAuth {
    use std::ptr::NonNull;
    use std::sync::mpsc;
    use std::time::Duration;

    use block2::RcBlock;
    use objc2_user_notifications::{
        UNAuthorizationStatus, UNNotificationSettings, UNUserNotificationCenter,
    };

    if !is_bundled() {
        return DesktopAuth::Unbundled;
    }
    let (tx, rx) = mpsc::channel();
    let handler = RcBlock::new(move |settings: NonNull<UNNotificationSettings>| {
        // SAFETY: the system passes a valid settings object that is alive for
        // the duration of the completion handler.
        let status = unsafe { settings.as_ref() }.authorizationStatus();
        let _ = tx.send(status);
    });
    UNUserNotificationCenter::currentNotificationCenter()
        .getNotificationSettingsWithCompletionHandler(&handler);
    match rx.recv_timeout(Duration::from_secs(2)) {
        Ok(status)
            if status == UNAuthorizationStatus::Authorized
                || status == UNAuthorizationStatus::Provisional
                || status == UNAuthorizationStatus::Ephemeral =>
        {
            DesktopAuth::Granted
        }
        Ok(status) if status == UNAuthorizationStatus::Denied => DesktopAuth::Denied,
        _ => DesktopAuth::Unknown,
    }
}

// ── permission elsewhere ────────────────────────────────────────────────

/// Neither Windows nor a Linux desktop asks before the first banner.
#[cfg(not(target_os = "macos"))]
pub fn request_permission() {}

/// Windows reports nothing Orbit can read through GPUI, so Settings links to
/// its notification page instead of guessing.
#[cfg(windows)]
pub fn permission() -> DesktopAuth {
    DesktopAuth::Unknown
}

/// Whether a notification service answers. A D-Bus round trip: call it from a
/// background thread, never from the UI thread.
#[cfg(any(target_os = "linux", target_os = "freebsd"))]
pub fn permission() -> DesktopAuth {
    match notify_rust::get_server_information() {
        Ok(_) => DesktopAuth::Granted,
        Err(_) => DesktopAuth::NoService,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn preview_collapses_whitespace_and_truncates_on_a_word() {
        assert_eq!(preview("  hello\n\nworld\t!", 64), "hello world !");
        let long = "the quick brown fox jumps over the lazy dog";
        let cut = preview(long, 20);
        assert!(cut.ends_with('…'), "{cut}");
        assert!(cut.chars().count() <= 21, "{cut}");
        assert!(!cut.contains("  "), "{cut}");
        assert!(long.starts_with(cut.trim_end_matches('…')), "{cut}");
    }

    #[test]
    fn preview_drops_control_characters() {
        assert_eq!(preview("a\u{7}b\u{1b}c", 64), "abc");
    }

    #[test]
    fn prefs_read_known_fields_and_default_the_rest() {
        assert_eq!(
            Prefs::from_value(&json!({ "desktop": false })),
            Prefs {
                desktop: false,
                sound: true,
                toasts: true,
            }
        );
        assert_eq!(Prefs::from_value(&json!({})), Prefs::default());
        assert_eq!(
            Prefs::from_value(&json!({ "sound": false, "desktop": true })),
            Prefs {
                desktop: true,
                sound: false,
                toasts: true,
            }
        );
        assert_eq!(
            Prefs::from_value(&json!({ "toasts": false })),
            Prefs {
                desktop: true,
                sound: true,
                toasts: false,
            }
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn applescript_literal_escapes_quotes_and_backslashes() {
        assert_eq!(
            applescript_literal(r#"say "hi" \ now"#),
            r#"say \"hi\" \\ now"#
        );
    }
}
