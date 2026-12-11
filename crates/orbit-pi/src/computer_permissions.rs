//! Computer use is opt-in. Even when enabled, an unblocked operation still requires consent.

use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const OPS: [&str; 4] = ["snapshot", "buttons", "press", "record"];
/// Autonomous capabilities: a listed one is enabled (the master switch still gates it).
pub(crate) const CAPS: [&str; 3] = ["app", "screen", "clipboard"];
const FILE: &str = "computer-use-permissions.json";

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ComputerPermissions {
    #[serde(default)] // Legacy blocked-only files never opted in.
    enabled: bool,
    blocked: BTreeSet<String>,
    /// Absent in legacy files (0); when present it must be 2.
    #[serde(default, deserialize_with = "version_two")]
    version: u8,
    #[serde(default)]
    autonomous: BTreeSet<String>,
}

fn version_two<'de, D: serde::Deserializer<'de>>(d: D) -> Result<u8, D::Error> {
    match u8::deserialize(d)? {
        2 => Ok(2),
        other => Err(serde::de::Error::custom(format!(
            "unsupported computer-use permissions version {other}"
        ))),
    }
}

/// The helper must check its own macOS grants; Orbit's process may have different ones.
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DevicePermissions {
    pub(crate) screen: bool,
    pub(crate) accessibility: bool,
    /// Full control's watch tap (Esc Esc, pause on a real mouse movement).
    /// `None` from a helper that predates full control.
    #[serde(default)]
    pub(crate) input_monitoring: Option<bool>,
    /// Whether the helper may read the clipboard without the system asking
    /// (Privacy & Security → Paste from Other Apps). `None` from an older
    /// helper.
    #[serde(default)]
    pub(crate) clipboard: Option<bool>,
    /// Whether the helper may post events (clicks, keys). macOS files this
    /// under Accessibility, but it can lag behind that switch. `None` from
    /// an older helper.
    #[serde(default)]
    pub(crate) post_events: Option<bool>,
    /// Whether `request-permissions` can still raise the system's paste
    /// alert: only while Paste from Other Apps is the system default. After
    /// Ask or Always Deny only System Settings changes it. `None` from an
    /// older helper.
    #[serde(default)]
    pub(crate) clipboard_asks: Option<bool>,
}

impl DevicePermissions {
    pub(crate) fn check(helper: &Path) -> Result<Self, String> {
        Self::run(helper, "permission-status", Duration::from_secs(5))
    }

    pub(crate) fn request(helper: &Path) -> Result<Self, String> {
        Self::run(helper, "request-permissions", Duration::from_secs(120))
    }

    /// Runs on the background executor. Replies are tiny; don't surface a binary's
    /// arbitrary stderr in Settings or let a stuck system prompt hold a worker forever.
    fn run(helper: &Path, verb: &str, timeout: Duration) -> Result<Self, String> {
        let mut child = Command::new(helper)
            .arg(verb)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|err| err.to_string())?;
        let deadline = Instant::now() + timeout;
        loop {
            match child.try_wait() {
                Ok(Some(status)) if status.success() => break,
                Ok(Some(status)) => return Err(status.to_string()),
                Ok(None) if Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(50));
                }
                other => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(other
                        .err()
                        .map_or_else(|| "Timed out".into(), |e| e.to_string()));
                }
            }
        }
        let mut bytes = Vec::new();
        if let Some(stdout) = child.stdout.take() {
            stdout
                .take(257)
                .read_to_end(&mut bytes)
                .map_err(|err| err.to_string())?;
        }
        if bytes.len() > 256 || bytes.iter().find(|b| !b.is_ascii_whitespace()) != Some(&b'{') {
            return Err("Invalid helper response".into());
        }
        serde_json::from_slice(&bytes).map_err(|_| "Invalid helper response".into())
    }
}

fn path() -> Result<PathBuf, String> {
    crate::platform::home_dir_opt()
        .filter(|home| home.is_absolute())
        .map(|home| home.join(".orbit-pi").join(FILE))
        .ok_or_else(|| "No absolute home directory for computer-use permissions".to_owned())
}

impl ComputerPermissions {
    pub(crate) fn load() -> Result<Self, String> {
        Self::load_at(&path()?)
    }

    fn load_at(path: &Path) -> Result<Self, String> {
        let mut options = std::fs::OpenOptions::new();
        options.read(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
        }
        let file = match options.open(path) {
            Ok(file) => file,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(Self::default()),
            Err(err) => return Err(err.to_string()),
        };
        if !file.metadata().map_err(|err| err.to_string())?.is_file() {
            return Err("Expected a regular computer-use permissions file".into());
        }
        let mut bytes = Vec::new();
        file.take(4097)
            .read_to_end(&mut bytes)
            .map_err(|err| err.to_string())?;
        if bytes.len() > 4096 || bytes.iter().find(|b| !b.is_ascii_whitespace()) != Some(&b'{') {
            return Err("Invalid computer-use permissions file".into());
        }
        let policy: Self = serde_json::from_slice(&bytes).map_err(|err| err.to_string())?;
        if policy.blocked.iter().any(|op| !OPS.contains(&op.as_str())) {
            return Err("Unknown operation in computer-use permissions".to_owned());
        }
        if policy.autonomous.iter().any(|cap| !CAPS.contains(&cap.as_str())) {
            return Err("Unknown capability in computer-use permissions".to_owned());
        }
        Ok(policy)
    }

    pub(crate) fn enabled(&self) -> bool {
        self.enabled
    }

    pub(crate) fn set_enabled(&mut self, enabled: bool) -> Result<(), String> {
        self.set_enabled_at(&path()?, enabled)
    }

    fn set_enabled_at(&mut self, path: &Path, enabled: bool) -> Result<(), String> {
        let mut next = Self::load_at(path)?;
        next.enabled = enabled;
        self.save_at(path, next)
    }

    pub(crate) fn is_blocked(&self, op: &str) -> bool {
        !OPS.contains(&op) || self.blocked.contains(op)
    }

    pub(crate) fn set_blocked(&mut self, op: &str, blocked: bool) -> Result<(), String> {
        self.set_blocked_at(&path()?, op, blocked)
    }

    fn set_blocked_at(&mut self, path: &Path, op: &str, blocked: bool) -> Result<(), String> {
        if !OPS.contains(&op) {
            return Err("Unknown computer-use operation".to_owned());
        }
        let mut next = Self::load_at(path)?;
        if blocked {
            next.blocked.insert(op.to_owned());
        } else {
            next.blocked.remove(op);
        }
        self.save_at(path, next)
    }

    pub(crate) fn autonomous_enabled(&self, cap: &str) -> bool {
        self.autonomous.contains(cap)
    }

    /// Whether the allowed operations need Accessibility: buttons and press
    /// read and act through AX, and app and full-screen control post clicks
    /// and keys. Mirrors the helper's `Policy.needsAccessibility`; nothing
    /// does while the master switch is off.
    pub(crate) fn needs_accessibility(&self) -> bool {
        self.enabled
            && (!self.is_blocked("buttons")
                || !self.is_blocked("press")
                || self.autonomous_enabled("app")
                || self.autonomous_enabled("screen"))
    }

    /// Whether the allowed operations need Screen Recording: every legacy
    /// operation captures, app control takes window screenshots and
    /// full-screen control captures the display. Mirrors the helper's
    /// `Policy.needsScreen`; nothing does while the master switch is off.
    pub(crate) fn needs_screen(&self) -> bool {
        self.enabled
            && (OPS.iter().any(|op| !self.is_blocked(op))
                || self.autonomous_enabled("app")
                || self.autonomous_enabled("screen"))
    }

    /// Whether full-screen control is on, so its watch tap (Esc Esc, pause
    /// on a real mouse movement) needs Input Monitoring. As the helper's
    /// `Policy.needsInputMonitoring`, nothing does with the master switch off.
    pub(crate) fn needs_input_monitoring(&self) -> bool {
        self.enabled && self.autonomous_enabled("screen")
    }

    /// Whether app or full-screen control is on, so the helper posts clicks
    /// and keys (post-event access). As the helper's
    /// `Policy.needsPostEvents`, nothing does with the master switch off.
    pub(crate) fn needs_post_events(&self) -> bool {
        self.enabled && (self.autonomous_enabled("app") || self.autonomous_enabled("screen"))
    }

    /// Whether clipboard access is on, so the helper needs Paste from Other
    /// Apps to read it. Nothing does with the master switch off.
    pub(crate) fn needs_clipboard(&self) -> bool {
        self.enabled && self.autonomous_enabled("clipboard")
    }

    pub(crate) fn set_autonomous(&mut self, cap: &str, on: bool) -> Result<(), String> {
        self.set_autonomous_at(&path()?, cap, on)
    }

    fn set_autonomous_at(&mut self, path: &Path, cap: &str, on: bool) -> Result<(), String> {
        if !CAPS.contains(&cap) {
            return Err("Unknown computer-use capability".to_owned());
        }
        let mut next = Self::load_at(path)?;
        if on {
            next.autonomous.insert(cap.to_owned());
        } else {
            next.autonomous.remove(cap);
        }
        self.save_at(path, next)
    }

    fn save_at(&mut self, path: &Path, mut next: Self) -> Result<(), String> {
        next.version = 2;
        let json = serde_json::to_string(&next).map_err(|err| err.to_string())?;
        crate::mcp::config::write_atomic_secure(path, &json).map_err(|err| err.to_string())?;
        *self = next;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn device_report_uses_distinct_verbs_and_rejects_old_helpers() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let helper = dir.path().join("Fake Helper");
        std::fs::write(&helper, "#!/bin/sh\ncase \"$1\" in\npermission-status) echo '{\"screen\":true,\"accessibility\":false}' ;;\nrequest-permissions) echo '{\"screen\":false,\"accessibility\":true}' ;;\n*) exit 1 ;;\nesac").unwrap();
        std::fs::set_permissions(&helper, std::fs::Permissions::from_mode(0o700)).unwrap();
        let report = DevicePermissions::check(&helper).unwrap();
        assert!(report.screen && !report.accessibility);
        let report = DevicePermissions::request(&helper).unwrap();
        assert!(!report.screen && report.accessibility);
        for response in ["exit 2", "echo '{}'"] {
            std::fs::write(&helper, format!("#!/bin/sh\n{response}\n")).unwrap();
            assert!(DevicePermissions::check(&helper).is_err());
        }
    }

    #[cfg(unix)]
    #[test]
    fn old_helpers_without_input_monitoring_parse() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let helper = dir.path().join("Fake Helper");
        let reply = |json: &str| format!("#!/bin/sh\necho '{json}'\n");
        std::fs::write(&helper, reply(r#"{"screen":true,"accessibility":true}"#)).unwrap();
        std::fs::set_permissions(&helper, std::fs::Permissions::from_mode(0o700)).unwrap();
        let old = DevicePermissions::check(&helper).unwrap();
        assert!(old.screen && old.accessibility);
        assert_eq!((old.input_monitoring, old.clipboard), (None, None));
        std::fs::write(
            &helper,
            reply(r#"{"clipboard":true,"input_monitoring":false,"screen":true,"accessibility":true}"#),
        )
        .unwrap();
        let new = DevicePermissions::check(&helper).unwrap();
        assert_eq!((new.input_monitoring, new.clipboard), (Some(false), Some(true)));
        std::fs::write(&helper, reply(r#"{"screen":true,"accessibility":true,"future":1}"#))
            .unwrap();
        assert!(DevicePermissions::check(&helper).is_err(), "unknown keys still fail");
    }

    #[cfg(unix)]
    #[test]
    fn post_events_status_parses_and_old_helpers_read_none() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let helper = dir.path().join("Fake Helper");
        let reply = |json: &str| format!("#!/bin/sh\necho '{json}'\n");
        std::fs::write(&helper, reply(r#"{"screen":true,"accessibility":true,"input_monitoring":true,"clipboard":true}"#)).unwrap();
        std::fs::set_permissions(&helper, std::fs::Permissions::from_mode(0o700)).unwrap();
        assert_eq!(DevicePermissions::check(&helper).unwrap().post_events, None, "an older helper");
        for (value, want) in [("false", Some(false)), ("true", Some(true))] {
            std::fs::write(
                &helper,
                reply(&format!(r#"{{"screen":true,"accessibility":true,"post_events":{value}}}"#)),
            )
            .unwrap();
            assert_eq!(DevicePermissions::check(&helper).unwrap().post_events, want);
        }
    }

    #[cfg(unix)]
    #[test]
    fn clipboard_asks_parses_and_old_helpers_read_none() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let helper = dir.path().join("Fake Helper");
        let reply = |json: &str| format!("#!/bin/sh\necho '{json}'\n");
        std::fs::write(&helper, reply(r#"{"screen":true,"accessibility":true,"clipboard":false}"#)).unwrap();
        std::fs::set_permissions(&helper, std::fs::Permissions::from_mode(0o700)).unwrap();
        assert_eq!(DevicePermissions::check(&helper).unwrap().clipboard_asks, None, "an older helper");
        for (value, want) in [("false", Some(false)), ("true", Some(true))] {
            // The longest reply a current helper writes stays under the cap.
            std::fs::write(
                &helper,
                reply(&format!(
                    r#"{{"screen":false,"accessibility":false,"input_monitoring":false,"clipboard":false,"post_events":false,"clipboard_asks":{value}}}"#
                )),
            )
            .unwrap();
            assert_eq!(DevicePermissions::check(&helper).unwrap().clipboard_asks, want);
        }
    }

    /// The helper's `Policy.needsScreen` / `needsAccessibility` truth table
    /// (contrib/orbit-computer-use-helper/Policy.swift): Settings must ask
    /// for exactly what the helper will need.
    #[test]
    fn needs_mirror_the_helper_policy() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE);
        let all = ["snapshot", "record", "buttons", "press"];
        // enabled, blocked, autonomous, needs_screen, needs_accessibility
        type Case<'a> = (bool, &'a [&'a str], &'a [&'a str], bool, bool);
        let cases: &[Case] = &[
            (false, &[], &["app", "screen", "clipboard"], false, false),
            (true, &all, &[], false, false),
            (true, &all, &["clipboard"], false, false),
            (true, &all, &["app"], true, true),
            (true, &all, &["screen"], true, true),
            (true, &["record", "buttons", "press"], &[], true, false),
            (true, &["snapshot", "buttons", "press"], &[], true, false),
            (true, &["snapshot", "record", "press"], &[], true, true),
            (true, &["snapshot", "record", "buttons"], &[], true, true),
            (true, &[], &[], true, true),
        ];
        for &(enabled, blocked, autonomous, screen, ax) in cases {
            let json = serde_json::json!({
                "version": 2, "enabled": enabled, "blocked": blocked, "autonomous": autonomous
            });
            std::fs::write(&path, json.to_string()).unwrap();
            let policy = ComputerPermissions::load_at(&path).unwrap();
            assert_eq!((policy.needs_screen(), policy.needs_accessibility()), (screen, ax), "{json}");
        }
    }

    #[test]
    fn the_screen_and_clipboard_switches_write_the_policy() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE);
        std::fs::write(&path, r#"{"version":2,"enabled":true,"blocked":[],"autonomous":["app"]}"#)
            .unwrap();
        let mut settings = ComputerPermissions::load_at(&path).unwrap();
        assert!(!settings.needs_input_monitoring() && !settings.needs_clipboard());
        settings.set_autonomous_at(&path, "screen", true).unwrap();
        settings.set_autonomous_at(&path, "clipboard", true).unwrap();
        let saved = ComputerPermissions::load_at(&path).unwrap();
        assert!(saved.autonomous_enabled("screen") && saved.autonomous_enabled("clipboard"));
        assert!(saved.autonomous_enabled("app"), "app control is untouched");
        assert!(saved.needs_input_monitoring() && saved.needs_clipboard());
        settings.set_autonomous_at(&path, "screen", false).unwrap();
        let saved = ComputerPermissions::load_at(&path).unwrap();
        assert!(!saved.needs_input_monitoring() && saved.needs_clipboard());
        // The master switch off: nothing needs either.
        settings.set_enabled_at(&path, false).unwrap();
        let off = ComputerPermissions::load_at(&path).unwrap();
        assert!(!off.needs_input_monitoring() && !off.needs_clipboard());
    }

    #[test]
    fn stale_settings_edit_preserves_other_operations() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE);
        let mut settings = ComputerPermissions::load_at(&path).unwrap();
        assert!(!settings.enabled());
        assert!(!settings.is_blocked("press"));
        assert!(settings.is_blocked("unknown"));
        std::fs::write(&path, r#"{"enabled":true,"blocked":["press"]}"#).unwrap();
        settings.set_blocked_at(&path, "snapshot", true).unwrap();
        assert!(settings.is_blocked("press"));
        settings.set_blocked_at(&path, "press", false).unwrap();
        assert!(settings.is_blocked("snapshot"));
        assert!(!settings.is_blocked("press"));
        assert!(settings.set_blocked_at(&path, "unknown", true).is_err());
        let saved: serde_json::Value =
            serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
        assert_eq!(
            saved,
            serde_json::json!({"version": 2, "enabled": true, "blocked": ["snapshot"], "autonomous": []})
        );
    }

    #[test]
    fn toggling_master_preserves_latest_blocks_including_legacy_files() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE);
        let mut settings = ComputerPermissions::default();
        std::fs::write(&path, r#"{"blocked":["press"]}"#).unwrap();
        let legacy = ComputerPermissions::load_at(&path).unwrap();
        assert!(!legacy.enabled());
        assert!(legacy.is_blocked("press"));
        settings.set_enabled_at(&path, true).unwrap();
        assert!(settings.enabled());
        assert!(settings.is_blocked("press"));
        let mut other = ComputerPermissions::load_at(&path).unwrap();
        assert!(other.enabled());
        other.set_blocked_at(&path, "buttons", true).unwrap();
        settings.set_enabled_at(&path, false).unwrap();
        let saved = ComputerPermissions::load_at(&path).unwrap();
        assert!(!saved.enabled());
        assert!(saved.is_blocked("buttons") && saved.is_blocked("press"));
    }

    #[test]
    fn needs_nothing_when_master_switch_is_off() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE);
        // Nothing blocked and App control on: everything would need both
        // permissions, but the master switch is off, so nothing does.
        std::fs::write(&path, r#"{"version":2,"enabled":false,"blocked":[],"autonomous":["app"]}"#).unwrap();
        let off = ComputerPermissions::load_at(&path).unwrap();
        assert!(!off.enabled());
        assert!(!off.needs_screen());
        assert!(!off.needs_accessibility());
    }

    #[test]
    fn app_control_alone_needs_screen_and_accessibility() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE);
        let every_op_blocked = r#""blocked":["snapshot","record","buttons","press"]"#;
        std::fs::write(&path, format!(r#"{{"version":2,"enabled":true,{every_op_blocked},"autonomous":[]}}"#)).unwrap();
        let none = ComputerPermissions::load_at(&path).unwrap();
        assert!(!none.needs_screen() && !none.needs_accessibility());
        std::fs::write(&path, format!(r#"{{"version":2,"enabled":true,{every_op_blocked},"autonomous":["app"]}}"#)).unwrap();
        let app = ComputerPermissions::load_at(&path).unwrap();
        assert!(app.needs_screen() && app.needs_accessibility());
        std::fs::write(&path, r#"{"version":2,"enabled":true,"blocked":["buttons","press"],"autonomous":[]}"#).unwrap();
        let snapshot = ComputerPermissions::load_at(&path).unwrap();
        assert!(snapshot.needs_screen() && !snapshot.needs_accessibility());
    }

    #[test]
    fn v2_round_trips_and_legacy_reads_as_no_autonomous() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE);
        std::fs::write(&path, r#"{"enabled":true,"blocked":[]}"#).unwrap();
        let mut settings = ComputerPermissions::load_at(&path).unwrap();
        assert!(settings.enabled());
        assert!(!settings.autonomous_enabled("app"));
        settings.set_autonomous_at(&path, "app", true).unwrap();
        assert!(settings.autonomous_enabled("app"));
        let saved: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(saved["version"], 2);
        assert_eq!(saved["autonomous"], serde_json::json!(["app"]));
        assert!(settings.set_autonomous_at(&path, "bogus", true).is_err());
        settings.set_autonomous_at(&path, "app", false).unwrap();
        assert!(!ComputerPermissions::load_at(&path).unwrap().autonomous_enabled("app"));
        for raw in [
            r#"{"version":2,"enabled":true,"blocked":[],"autonomous":["bogus"]}"#,
            r#"{"version":1,"enabled":true,"blocked":[]}"#,
            r#"{"version":0,"enabled":true,"blocked":[]}"#,
        ] {
            std::fs::write(&path, raw).unwrap();
            assert!(ComputerPermissions::load_at(&path).is_err());
            assert!(settings.set_autonomous_at(&path, "app", true).is_err());
            assert_eq!(std::fs::read_to_string(&path).unwrap(), raw);
        }
    }

    #[test]
    fn invalid_policy_is_neither_accepted_nor_overwritten() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE);
        let mut settings = ComputerPermissions::default();
        for raw in [
            "{",
            "{}",
            "[]",
            r#"{"enabled":true}"#,
            r#"{"enabled":null,"blocked":[]}"#,
            r#"{"enabled":"true","blocked":[]}"#,
            r#"{"enabled":false,"enabled":true,"blocked":[]}"#,
            r#"{"blocked":false}"#,
            r#"{"blocked":[],"unknown":42}"#,
            r#"{"blocked":["press"],"blocked":[]}"#,
            r#"[["press"]]"#,
            r#"{"blocked":["future"]}"#,
        ] {
            std::fs::write(&path, raw).unwrap();
            assert!(ComputerPermissions::load_at(&path).is_err());
            assert!(settings.set_enabled_at(&path, true).is_err());
            assert!(settings.set_blocked_at(&path, "buttons", false).is_err());
            assert_eq!(std::fs::read_to_string(&path).unwrap(), raw);
        }
        assert!(ComputerPermissions::load_at(dir.path()).is_err());
    }
}
