//! Usage alerts: a notification when a provider's quota window passes the
//! user's threshold, and another when it runs out — once each per window per
//! reset, remembered across restarts in `~/.orbit-pi/quota-alerts.json`.
//!
//! The rule ([`due_alerts`]) is pure; the app posts what it returns through
//! its ordinary notification channels and records it with [`AlertState::mark`].

use std::collections::HashMap;
use std::path::PathBuf;

use orbit_rpc::QuotaReport;
use serde_json::{json, Value};

use crate::quota::{canonical_provider, stale_since};

/// Thresholds the Settings control offers, in percent used.
pub const THRESHOLDS: [u8; 4] = [75, 80, 90, 95];
/// The threshold until the user picks one.
pub const DEFAULT_THRESHOLD: u8 = 80;

/// Two reset times this close apart are the same reset. Some providers report
/// "resets in N seconds", which the bridge turns into a time that drifts by a
/// few seconds between fetches; a real reset moves it by hours.
const SAME_RESET_MS: i64 = 10 * 60_000;

/// How far past its threshold a window is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    /// Past the user's threshold.
    Threshold,
    /// Used up.
    Exhausted,
}

impl Level {
    fn as_u8(self) -> u8 {
        match self {
            Self::Threshold => 1,
            Self::Exhausted => 2,
        }
    }

    fn from_u8(value: u64) -> Option<Self> {
        match value {
            1 => Some(Self::Threshold),
            2 => Some(Self::Exhausted),
            _ => None,
        }
    }
}

/// One alert to post.
#[derive(Debug, Clone, PartialEq)]
pub struct Alert {
    pub provider: String,
    pub window_id: String,
    pub window_label: String,
    pub percent: u8,
    pub level: Level,
    pub resets_at: i64,
}

impl Alert {
    fn key(&self) -> String {
        alert_key(&self.provider, &self.window_id)
    }
}

fn alert_key(provider: &str, window: &str) -> String {
    format!("{provider}\u{1f}{window}")
}

/// What has been announced: per window, the reset it was announced for and
/// the highest level reached.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct AlertState {
    seen: HashMap<String, (i64, Level)>,
}

impl AlertState {
    fn path() -> PathBuf {
        crate::platform::home_dir()
            .join(".orbit-pi")
            .join("quota-alerts.json")
    }

    /// Read the state; anything unreadable is treated as nothing announced
    /// yet (the worst case is one repeated alert).
    pub fn load() -> Self {
        std::fs::read_to_string(Self::path())
            .ok()
            .and_then(|raw| serde_json::from_str::<Value>(&raw).ok())
            .map(|value| Self::from_value(&value))
            .unwrap_or_default()
    }

    fn from_value(value: &Value) -> Self {
        let mut seen = HashMap::new();
        if let Some(entries) = value.get("seen").and_then(Value::as_object) {
            for (key, entry) in entries {
                let resets_at = entry.get("resetsAt").and_then(Value::as_i64);
                let level = entry
                    .get("level")
                    .and_then(Value::as_u64)
                    .and_then(Level::from_u8);
                if let (Some(resets_at), Some(level)) = (resets_at, level) {
                    seen.insert(key.clone(), (resets_at, level));
                }
            }
        }
        Self { seen }
    }

    fn to_value(&self) -> Value {
        let seen: serde_json::Map<String, Value> = self
            .seen
            .iter()
            .map(|(key, (resets_at, level))| {
                (
                    key.clone(),
                    json!({ "resetsAt": resets_at, "level": level.as_u8() }),
                )
            })
            .collect();
        json!({ "version": 1, "seen": seen })
    }

    /// Record posted alerts, drop windows whose reset has passed, and write
    /// the file.
    pub fn mark(&mut self, alerts: &[Alert], now_ms: i64) {
        for alert in alerts {
            self.seen
                .insert(alert.key(), (alert.resets_at, alert.level));
        }
        self.seen
            .retain(|_, (resets_at, _)| *resets_at + SAME_RESET_MS > now_ms);
        let bytes = self.to_value().to_string();
        if let Err(err) = crate::subagent_file::write_atomic(&Self::path(), bytes.as_bytes()) {
            eprintln!("Orbit: could not save usage alerts: {err}");
        }
    }

    fn announced(&self, key: &str, resets_at: i64) -> Option<Level> {
        let (seen_reset, level) = self.seen.get(key)?;
        ((seen_reset - resets_at).abs() < SAME_RESET_MS).then_some(*level)
    }
}

/// The alerts `reports` call for at `now_ms` with the user's `threshold`, in
/// report order. A window alerts when it has a used fraction and a reset time
/// (without one there is no "once per reset" to keep), its reading is live
/// (not held back — see [`stale_since`]), its report carries no error, and it
/// has reached a level not yet announced for this reset. Ids that resolve to
/// one account alert once.
pub fn due_alerts(
    reports: &[&QuotaReport],
    threshold: u8,
    state: &AlertState,
    now_ms: i64,
) -> Vec<Alert> {
    let mut alerts = Vec::new();
    let mut accounts = Vec::new();
    for report in reports {
        if report.error.is_some() || stale_since(report, now_ms).is_some() {
            continue;
        }
        let account = canonical_provider(&report.provider);
        if accounts.contains(&account) {
            continue;
        }
        accounts.push(account);
        for window in &report.windows {
            let (Some(fraction), Some(resets_at)) = (window.fraction(), window.resets_at) else {
                continue;
            };
            if resets_at <= now_ms {
                continue;
            }
            let percent = (fraction * 100.).round().clamp(0., 100.) as u8;
            let level = if fraction >= 1.0 {
                Level::Exhausted
            } else if percent >= threshold {
                Level::Threshold
            } else {
                continue;
            };
            let key = alert_key(account, &window.id);
            if state
                .announced(&key, resets_at)
                .is_some_and(|announced| announced >= level)
            {
                continue;
            }
            alerts.push(Alert {
                provider: account.to_string(),
                window_id: window.id.clone(),
                window_label: window.label.clone(),
                percent,
                level,
                resets_at,
            });
        }
    }
    alerts
}

#[cfg(test)]
mod tests {
    use super::*;
    use orbit_rpc::{QuotaKind, QuotaWindow};

    const NOW: i64 = 1_000_000_000_000;
    const HOUR: i64 = 3_600_000;

    fn report(provider: &str, percent: f32, resets_at: Option<i64>) -> QuotaReport {
        QuotaReport {
            provider: provider.into(),
            kind: QuotaKind::Subscription,
            plan: None,
            windows: vec![QuotaWindow {
                id: "five_hour".into(),
                label: "5-hour".into(),
                used_percent: Some(percent),
                used: None,
                limit: None,
                unit: None,
                resets_at,
                window_ms: None,
            }],
            balances: vec![],
            note: None,
            fetched_at: Some(NOW),
            error: None,
        }
    }

    #[test]
    fn a_window_alerts_once_per_level_per_reset() {
        let mut state = AlertState::default();
        let below = report("anthropic", 70., Some(NOW + HOUR));
        assert!(due_alerts(&[&below], 80, &state, NOW).is_empty());

        let past = report("anthropic", 82., Some(NOW + HOUR));
        let alerts = due_alerts(&[&past], 80, &state, NOW);
        assert_eq!(alerts.len(), 1);
        assert_eq!((alerts[0].percent, alerts[0].level), (82, Level::Threshold));
        state.seen.insert(alerts[0].key(), (alerts[0].resets_at, alerts[0].level));

        // Still past it, a reset time that drifted by seconds: announced.
        let drifted = report("anthropic", 88., Some(NOW + HOUR + 5_000));
        assert!(due_alerts(&[&drifted], 80, &state, NOW).is_empty());

        // Running out is its own, louder alert.
        let out = report("anthropic", 100., Some(NOW + HOUR));
        let alerts = due_alerts(&[&out], 80, &state, NOW);
        assert_eq!(alerts[0].level, Level::Exhausted);
        state.seen.insert(alerts[0].key(), (alerts[0].resets_at, alerts[0].level));
        assert!(due_alerts(&[&out], 80, &state, NOW).is_empty());

        // After the reset, the next window announces again.
        let mut next = report("anthropic", 85., Some(NOW + 6 * HOUR));
        next.fetched_at = Some(NOW + 2 * HOUR);
        assert_eq!(due_alerts(&[&next], 80, &state, NOW + 2 * HOUR).len(), 1);
    }

    #[test]
    fn nothing_alerts_that_cannot_be_kept_to_once() {
        let state = AlertState::default();
        // No reset time: no way to know when to alert again.
        assert!(due_alerts(&[&report("anthropic", 95., None)], 80, &state, NOW).is_empty());
        // An errored report may carry stale windows.
        let mut errored = report("anthropic", 95., Some(NOW + HOUR));
        errored.error = Some("HTTP 429".into());
        assert!(due_alerts(&[&errored], 80, &state, NOW).is_empty());
        // A held-back reading is not news.
        let mut old = report("anthropic", 95., Some(NOW + HOUR));
        old.fetched_at = Some(NOW - 3 * HOUR);
        assert!(due_alerts(&[&old], 80, &state, NOW).is_empty());
    }

    #[test]
    fn the_state_round_trips_and_forgets_past_resets() {
        let mut state = AlertState::default();
        state.seen.insert(alert_key("a", "w"), (NOW + HOUR, Level::Threshold));
        state.seen.insert(alert_key("b", "w"), (NOW - HOUR, Level::Exhausted));
        assert_eq!(AlertState::from_value(&state.to_value()), state);
        state.seen.retain(|_, (resets_at, _)| *resets_at + SAME_RESET_MS > NOW);
        assert_eq!(state.seen.len(), 1);
        // A malformed file means nothing announced, not a crash.
        assert_eq!(
            AlertState::from_value(&json!({"seen": {"x": {"level": 9}}})),
            AlertState::default()
        );
    }
}
