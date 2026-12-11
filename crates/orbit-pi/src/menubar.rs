//! The menu-bar usage panel's pure half: what the status item's title says,
//! where the panel opens under it, and how old the numbers are.
//!
//! The panel itself is a GPUI `PopUp` window (`app/menubar_ui.rs`) and the
//! status item is AppKit (`tray/macos.rs`); both read their geometry and text
//! from here so the decisions are testable without a window.

use orbit_rpc::{QuotaBalance, QuotaReport, QuotaWindow};

use crate::quota::QuotaHeadline;
use crate::tray::PanelAnchor;
use crate::usage::model::{
    local_day_start, local_week_start, ModelEntry, ProviderEntry, UsageRecord,
};

/// The panel's fixed width, in points.
pub const PANEL_W: f32 = 340.;
/// The tallest the panel grows before its provider list scrolls.
pub const PANEL_MAX_H: f32 = 560.;
/// Gap between the menu bar's bottom edge and the panel's top.
const GAP: f32 = 4.;
/// Closest the panel comes to a display edge.
const EDGE: f32 = 8.;

/// Settings → General → Usage in the menu bar, persisted in
/// `~/.orbit-pi/menubar.json`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Prefs {
    /// Put the headline quota beside the menu-bar icon (macOS).
    pub show_title: bool,
    /// Notify when a quota window passes `alert_threshold` or runs out.
    pub alerts: bool,
    /// Percent used that triggers the first alert; one of
    /// [`crate::quota_alerts::THRESHOLDS`].
    pub alert_threshold: u8,
    /// The provider the menu-bar title follows; `None` follows the active
    /// model's provider (the top-bar pill's rule).
    pub pinned_provider: Option<String>,
}

impl Default for Prefs {
    fn default() -> Self {
        Self {
            show_title: true,
            alerts: true,
            alert_threshold: crate::quota_alerts::DEFAULT_THRESHOLD,
            pinned_provider: None,
        }
    }
}

impl Prefs {
    fn path() -> std::path::PathBuf {
        crate::platform::home_dir()
            .join(".orbit-pi")
            .join("menubar.json")
    }

    pub fn load() -> Self {
        std::fs::read_to_string(Self::path())
            .ok()
            .and_then(|raw| serde_json::from_str::<serde_json::Value>(&raw).ok())
            .map(|value| Self::from_value(&value))
            .unwrap_or_default()
    }

    /// Field by field, falling back to the default, so a partial or
    /// hand-edited file never switches something off by accident. A threshold
    /// outside the offered set is ignored for the same reason.
    fn from_value(value: &serde_json::Value) -> Self {
        let mut prefs = Self::default();
        if let Some(on) = value.get("showTitle").and_then(serde_json::Value::as_bool) {
            prefs.show_title = on;
        }
        if let Some(on) = value.get("alerts").and_then(serde_json::Value::as_bool) {
            prefs.alerts = on;
        }
        if let Some(threshold) = value
            .get("alertThreshold")
            .and_then(serde_json::Value::as_u64)
            .and_then(|t| u8::try_from(t).ok())
            .filter(|t| crate::quota_alerts::THRESHOLDS.contains(t))
        {
            prefs.alert_threshold = threshold;
        }
        prefs.pinned_provider = value
            .get("pinnedProvider")
            .and_then(serde_json::Value::as_str)
            .filter(|id| !id.trim().is_empty())
            .map(str::to_string);
        prefs
    }

    fn to_value(&self) -> serde_json::Value {
        serde_json::json!({
            "showTitle": self.show_title,
            "alerts": self.alerts,
            "alertThreshold": self.alert_threshold,
            "pinnedProvider": self.pinned_provider,
        })
    }

    /// The provider whose quota the title meters: the pinned one, else the
    /// active model's.
    pub fn title_provider<'a>(&'a self, active: &'a str) -> &'a str {
        self.pinned_provider.as_deref().unwrap_or(active)
    }

    pub fn persist(&self) {
        let bytes = self.to_value().to_string();
        if let Err(err) = crate::subagent_file::write_atomic(&Self::path(), bytes.as_bytes()) {
            eprintln!("Orbit: could not save menu-bar settings: {err}");
        }
    }
}

/// The status item's title beside the icon: the headline window's used
/// percentage (`62%`). `None` leaves the icon alone — a balance or a quiet
/// headline has no single number worth a menu-bar slot, and the panel carries
/// the detail.
pub fn status_text(headline: &QuotaHeadline<'_>) -> Option<String> {
    match headline {
        QuotaHeadline::Window { window, .. } => {
            let fraction = window.fraction()?;
            Some(format!("{:.0}%", fraction * 100.))
        }
        QuotaHeadline::Balance { .. } | QuotaHeadline::Quiet => None,
    }
}

/// The headline window's used fraction (0..=1) for the status item's dial,
/// or `None` when there is no single window to gauge — the icon then stays
/// the plain Orbit mark rather than an empty ring that would read as 0%.
pub fn status_fraction(headline: &QuotaHeadline<'_>) -> Option<f32> {
    match headline {
        QuotaHeadline::Window { window, .. } => window.fraction().map(|f| f.clamp(0., 1.)),
        QuotaHeadline::Balance { .. } | QuotaHeadline::Quiet => None,
    }
}

/// How finely [`dial_icon_alpha`] samples each pixel (per axis) to
/// anti-alias the arcs.
const ICON_SAMPLES: usize = 4;

/// The status item's dial as an alpha mask, `side`×`side`, row-major: the
/// panel's 270° gauge shrunk to a menu-bar glyph. The track is drawn at
/// [`ICON_TRACK_ALPHA`], the used arc fully opaque, and a dot sits in the
/// middle so the ring reads as Orbit's mark. macOS paints a template image's
/// alpha in the menu bar's own ink, so no colour is chosen here.
pub fn dial_icon_alpha(fraction: f32, side: usize) -> Vec<u8> {
    let s = side as f32;
    let centre = s / 2.;
    // Proportions of an 18pt glyph: a 15pt ring, a 2pt stroke, a 2pt dot.
    let radius = s * 6.6 / 18.;
    let half_stroke = s * 1.0 / 18.;
    let dot = s * 1.6 / 18.;
    let fraction = fraction.clamp(0., 1.);
    let sweep = ICON_SWEEP * fraction;
    // Round caps: the ends of an arc, as points on the ring.
    let cap = |angle: f32| (centre + radius * angle.cos(), centre + radius * angle.sin());
    let start = cap(ICON_START);
    let end = cap(ICON_START + sweep);
    let track_end = cap(ICON_START + ICON_SWEEP);
    let mut alpha = vec![0u8; side * side];
    for y in 0..side {
        for x in 0..side {
            let mut sum = 0.;
            for sy in 0..ICON_SAMPLES {
                for sx in 0..ICON_SAMPLES {
                    let px = x as f32 + (sx as f32 + 0.5) / ICON_SAMPLES as f32;
                    let py = y as f32 + (sy as f32 + 0.5) / ICON_SAMPLES as f32;
                    let (dx, dy) = (px - centre, py - centre);
                    let dist = (dx * dx + dy * dy).sqrt();
                    if dist <= dot {
                        sum += 1.;
                        continue;
                    }
                    // Angle along the sweep, from the start clockwise (y grows
                    // down, so atan2 already turns clockwise on screen).
                    let along = (dy.atan2(dx) - ICON_START).rem_euclid(std::f32::consts::TAU);
                    let near = |(cx, cy): (f32, f32)| {
                        ((px - cx).powi(2) + (py - cy).powi(2)).sqrt() <= half_stroke
                    };
                    let on_ring = (dist - radius).abs() <= half_stroke;
                    let used =
                        fraction > 0. && ((on_ring && along <= sweep) || near(start) || near(end));
                    if used {
                        sum += 1.;
                    } else if (on_ring && along <= ICON_SWEEP) || near(start) || near(track_end) {
                        sum += ICON_TRACK_ALPHA;
                    }
                }
            }
            let coverage = sum / (ICON_SAMPLES * ICON_SAMPLES) as f32;
            alpha[y * side + x] = (coverage * 255.).round() as u8;
        }
    }
    alpha
}

/// The dial starts at the lower left (135°, clockwise on screen) and sweeps
/// 270°, leaving its gap at the bottom like the panel's gauges.
const ICON_START: f32 = 0.75 * std::f32::consts::PI;
const ICON_SWEEP: f32 = 1.5 * std::f32::consts::PI;
/// The unused part of the ring: present, but plainly quieter than the used arc.
const ICON_TRACK_ALPHA: f32 = 0.35;

/// Where the panel opens, relative to the top-left of the status item's
/// display: centred under the item, kept [`EDGE`] clear of the display's
/// sides, and hung [`GAP`] below the menu bar.
pub fn panel_origin(anchor: &PanelAnchor, display_w: f32) -> (f32, f32) {
    let centred = anchor.x + anchor.width / 2. - PANEL_W / 2.;
    let max_x = (display_w - PANEL_W - EDGE).max(EDGE);
    (centred.clamp(EDGE, max_x), anchor.bottom + GAP)
}

/// The height the panel may use on a display of height `display_h` when its
/// top sits at `top`: [`PANEL_MAX_H`], or less on a short display.
pub fn panel_max_height(top: f32, display_h: f32) -> f32 {
    (display_h - top - EDGE).clamp(160., PANEL_MAX_H)
}

/// How long ago the newest report was fetched, in the coarsest unit that
/// still reads at a glance.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Age {
    Now,
    Minutes(i64),
    Hours(i64),
    Days(i64),
}

/// The age of the freshest report, or `None` when no report carries a fetch
/// time. `now_ms` is injected to keep it a pure function.
pub fn freshest_age(reports: &[&QuotaReport], now_ms: i64) -> Option<Age> {
    let newest = reports
        .iter()
        .filter_map(|report| report.fetched_at)
        .max()?;
    let secs = now_ms.saturating_sub(newest).max(0) / 1000;
    Some(match secs {
        0..=59 => Age::Now,
        60..=3599 => Age::Minutes(secs / 60),
        3600..=86_399 => Age::Hours(secs / 3600),
        _ => Age::Days(secs / 86_400),
    })
}

/// Spend over one period, from pi's own per-request records.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Spend {
    pub requests: u64,
    pub tokens: u64,
    /// Sum of the costs pi recorded.
    pub cost_usd: f64,
    /// Requests that carried a cost. Fewer than `requests` means the cost is
    /// a floor (a model with no price table), and the UI says so.
    pub priced: u64,
}

impl Spend {
    fn add(&mut self, record: &UsageRecord) {
        self.requests += 1;
        self.tokens += record.tokens.total;
        if let Some(cost) = record.cost_usd {
            self.cost_usd += cost;
            self.priced += 1;
        }
    }

    /// Whether some requests carried no cost, so `cost_usd` is a floor.
    pub fn partial(&self) -> bool {
        self.priced < self.requests
    }
}

/// How many days the panel's bar strip covers, today last.
pub const SPEND_DAYS: usize = 7;

/// Today, this week (from Monday, local time) and the last [`SPEND_DAYS`]
/// local days, today last.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SpendSummary {
    pub today: Spend,
    pub week: Spend,
    pub days: [Spend; SPEND_DAYS],
}

/// Fold `records` into a [`SpendSummary`] for `now_ms`. Day edges are local
/// midnights, found by stepping back one millisecond from each, so a DST day
/// keeps its real length.
pub fn spend_summary(records: &[UsageRecord], now_ms: i64) -> SpendSummary {
    let today = local_day_start(now_ms);
    let week = local_week_start(now_ms);
    let mut starts = [today; SPEND_DAYS];
    for slot in (0..SPEND_DAYS - 1).rev() {
        starts[slot] = local_day_start(starts[slot + 1] - 1);
    }
    let mut summary = SpendSummary::default();
    for record in records.iter().filter(|record| record.ts_ms <= now_ms) {
        let ts = record.ts_ms;
        if ts >= today {
            summary.today.add(record);
        }
        if ts >= week {
            summary.week.add(record);
        }
        if ts >= starts[0] {
            let slot = starts.iter().rposition(|start| ts >= *start).unwrap_or(0);
            summary.days[slot].add(record);
        }
    }
    summary
}

/// A provider's state at a glance, for the panel's badge: the worst of its
/// windows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum ProviderStatus {
    /// Every window is under the alert threshold and on pace to last.
    Ok,
    /// A window is past the alert threshold. Pace alone does not count: early
    /// in a window the projection is noisy (13 % used can "run out"), and the
    /// card's pace line already says it. The badge agrees with the alerts.
    Low,
    /// A window is used up.
    Limit,
    /// The last fetch failed; the windows shown may be old.
    Error,
}

/// The badge for `report` with the user's alert `threshold`. A report with
/// no metered window (a balance, a note) reads as `Ok`.
pub fn provider_status(report: &QuotaReport, threshold: u8) -> ProviderStatus {
    if report.error.is_some() {
        return ProviderStatus::Error;
    }
    let mut status = ProviderStatus::Ok;
    for window in &report.windows {
        let Some(fraction) = window.fraction() else {
            continue;
        };
        let here = if fraction >= 1.0 {
            ProviderStatus::Limit
        } else if (fraction * 100.).round() >= f32::from(threshold) {
            ProviderStatus::Low
        } else {
            ProviderStatus::Ok
        };
        status = status.max(here);
    }
    status
}

/// One provider's share of the spend since some moment.
#[derive(Debug, Clone, PartialEq)]
pub struct ProviderSpend {
    /// pi's provider id (`anthropic`), for the mark and the display name.
    pub id: String,
    pub spend: Spend,
}

/// Spend per provider from `since_ms` to `now_ms`, costliest first (tokens
/// break ties, so unpriced providers still sort by how much they did).
/// Records are tied to a provider through their model, as the Usage page
/// does; a record whose model or provider index is out of range is skipped
/// rather than guessed.
pub fn spend_by_provider(
    records: &[UsageRecord],
    models: &[ModelEntry],
    providers: &[ProviderEntry],
    since_ms: i64,
    now_ms: i64,
) -> Vec<ProviderSpend> {
    let mut totals: Vec<Spend> = vec![Spend::default(); providers.len()];
    for record in records
        .iter()
        .filter(|record| record.ts_ms >= since_ms && record.ts_ms <= now_ms)
    {
        let Some(model) = models.get(usize::from(record.model)) else {
            continue;
        };
        if let Some(total) = totals.get_mut(usize::from(model.provider)) {
            total.add(record);
        }
    }
    let mut rows: Vec<ProviderSpend> = providers
        .iter()
        .zip(totals)
        .filter(|(_, spend)| spend.requests > 0)
        .map(|(provider, spend)| ProviderSpend {
            id: provider.id.clone(),
            spend,
        })
        .collect();
    rows.sort_by(|a, b| {
        b.spend
            .cost_usd
            .total_cmp(&a.spend.cost_usd)
            .then(b.spend.tokens.cmp(&a.spend.tokens))
            .then(a.id.cmp(&b.id))
    });
    rows
}

/// How a provider's card in the panel lays its windows out: one window on
/// the gauge, the rest as bars beneath it.
#[derive(Debug, Clone, PartialEq)]
pub struct CardWindows<'a> {
    /// The window the dial shows: the rolling 5-hour session when the
    /// provider has one (the limit that moves within a working day), else the
    /// most-used window.
    pub gauge: &'a QuotaWindow,
    /// Every other window with a used fraction, longest first (a stated
    /// length wins; unknown lengths keep the provider's order).
    pub bars: Vec<&'a QuotaWindow>,
}

/// The gauge and bar windows for `report`, or `None` when it has no window
/// with a used fraction (a balance-only or errored provider keeps the plain
/// card).
pub fn card_windows(report: &QuotaReport) -> Option<CardWindows<'_>> {
    let metered: Vec<&QuotaWindow> = report
        .windows
        .iter()
        .filter(|window| window.fraction().is_some())
        .collect();
    let gauge = metered
        .iter()
        .copied()
        .find(|window| crate::quota::is_five_hour_window(window))
        .or_else(|| {
            metered.iter().copied().max_by(|a, b| {
                let (a, b) = (a.fraction().unwrap_or(0.), b.fraction().unwrap_or(0.));
                a.total_cmp(&b)
            })
        })?;
    let mut bars: Vec<&QuotaWindow> = metered
        .into_iter()
        .filter(|window| !std::ptr::eq(*window, gauge))
        .collect();
    // Stable: windows without a stated length keep the provider's order.
    bars.sort_by_key(|window| std::cmp::Reverse(window.window_ms.unwrap_or(0)));
    Some(CardWindows { gauge, bars })
}

/// Today's norm for `window`: the share of it that has gone by at `now_ms`,
/// which is what even use would have spent by now. `None` without a stated
/// length and reset time, or when `now_ms` lies outside the window.
pub fn norm(window: &QuotaWindow, now_ms: i64) -> Option<f32> {
    let length = window.window_ms.filter(|ms| *ms > 0)?;
    let elapsed = now_ms - (window.resets_at? - length);
    (0..=length)
        .contains(&elapsed)
        .then(|| elapsed as f32 / length as f32)
}

/// Use measured against the norm, in whole percentage points.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NormDelta {
    /// Under the norm by this many points.
    Spare(u8),
    /// Over it by this many points.
    Over(u8),
    /// Within a point of it.
    OnNorm,
}

/// Compare `used` with `norm` (both fractions).
pub fn norm_delta(used: f32, norm: f32) -> NormDelta {
    let points = ((used - norm) * 100.).round().clamp(-100., 100.) as i32;
    match points {
        p if p > 0 => NormDelta::Over(p as u8),
        p if p < 0 => NormDelta::Spare((-p) as u8),
        _ => NormDelta::OnNorm,
    }
}

/// The weekday (0 = Monday) of each of the [`SPEND_DAYS`] slots, today last,
/// given today's weekday.
pub fn weekday_slots(today_from_monday: u32) -> [u32; SPEND_DAYS] {
    let mut slots = [0; SPEND_DAYS];
    for (slot, day) in slots.iter_mut().enumerate() {
        let back = (SPEND_DAYS - 1 - slot) as u32;
        *day = (today_from_monday + 7 * SPEND_DAYS as u32 - back) % 7;
    }
    slots
}

/// A balance-only provider's card: the headline balance (the first the
/// provider reports, such as DeepSeek's Total or Moonshot's Available) and
/// each other balance with its share of the headline — the parts it is
/// made of (Granted + Topped up). A share is clamped to 0–1, and is 0 when
/// the headline is not positive, so a part never draws more than the whole.
#[derive(Debug, Clone, PartialEq)]
pub struct BalanceParts<'a> {
    pub head: &'a QuotaBalance,
    pub parts: Vec<(&'a QuotaBalance, f32)>,
}

/// The headline and parts of `report`'s balances, or `None` without any.
pub fn balance_parts(report: &QuotaReport) -> Option<BalanceParts<'_>> {
    let (head, rest) = report.balances.split_first()?;
    let parts = rest
        .iter()
        .map(|part| {
            let share = if head.amount > 0. {
                (part.amount / head.amount).clamp(0., 1.) as f32
            } else {
                0.
            };
            (part, share)
        })
        .collect();
    Some(BalanceParts { head, parts })
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_menu_bar_dial_fills_clockwise_from_the_lower_left() {
        let side = 72;
        let at = |alpha: &[u8], x: usize, y: usize| alpha[y * side + x];
        // Points on the ring: left (≈1/6 of the sweep), top (1/2), right (5/6).
        let ring = side as f32 * 6.6 / 18.;
        let c = side / 2;
        let left = (c - ring as usize, c);
        let top = (c, c - ring as usize);
        let right = (c + ring as usize, c);
        let half = dial_icon_alpha(0.5, side);
        assert!(at(&half, left.0, left.1) > 200, "the used arc is opaque");
        let track = at(&half, right.0, right.1);
        assert!(
            track > 40 && track < 140,
            "the rest is a quiet track, got {track}"
        );
        assert!(at(&half, top.0, top.1) > 80, "half-way reaches the top");
        // The gap at the bottom stays empty, and the centre carries the dot.
        assert_eq!(at(&half, c, c + ring as usize), 0);
        assert!(at(&half, c, c) > 200);
        // Nothing used: no opaque arc anywhere on the ring.
        let empty = dial_icon_alpha(0., side);
        assert!(at(&empty, left.0, left.1) < 140);
        // All used: the far end is lit too.
        let full = dial_icon_alpha(1., side);
        assert!(at(&full, right.0, right.1) > 200);
    }
    use orbit_rpc::{QuotaKind, QuotaWindow};

    fn window(percent: Option<f32>) -> QuotaWindow {
        QuotaWindow {
            id: "five_hour".into(),
            label: "5-hour".into(),
            used_percent: percent,
            used: None,
            limit: None,
            unit: None,
            resets_at: None,
            window_ms: None,
        }
    }

    fn report(fetched_at: Option<i64>) -> QuotaReport {
        QuotaReport {
            provider: "anthropic".into(),
            kind: QuotaKind::Subscription,
            plan: None,
            windows: vec![],
            balances: vec![],
            note: None,
            fetched_at,
            error: None,
        }
    }

    #[test]
    fn the_title_is_the_headline_windows_percentage() {
        let r = report(None);
        let w = window(Some(61.6));
        assert_eq!(
            status_text(&QuotaHeadline::Window {
                report: &r,
                window: &w
            })
            .as_deref(),
            Some("62%")
        );
        let unmetered = window(None);
        assert_eq!(
            status_text(&QuotaHeadline::Window {
                report: &r,
                window: &unmetered
            }),
            None,
            "a window without a number leaves the icon alone"
        );
        assert_eq!(status_text(&QuotaHeadline::Quiet), None);
    }

    #[test]
    fn the_panel_centres_under_the_item_and_stays_on_screen() {
        let anchor = |x| PanelAnchor {
            display: 1,
            x,
            width: 40.,
            bottom: 24.,
        };
        // Centred under an item in the middle of the bar.
        assert_eq!(panel_origin(&anchor(1000.), 1512.), (850., 28.));
        // An item near the right edge pushes the panel left, not off screen.
        let (x, _) = panel_origin(&anchor(1480.), 1512.);
        assert_eq!(x, 1512. - PANEL_W - EDGE);
        // And near the left edge it stops at the margin.
        assert_eq!(panel_origin(&anchor(0.), 1512.).0, EDGE);
    }

    #[test]
    fn a_short_display_shrinks_the_panel() {
        assert_eq!(panel_max_height(28., 982.), PANEL_MAX_H);
        assert_eq!(panel_max_height(28., 400.), 400. - 28. - EDGE);
    }

    #[test]
    fn age_reads_the_freshest_report() {
        let now = 1_000_000_000_000;
        let old = report(Some(now - 3 * 3_600_000));
        let fresh = report(Some(now - 5 * 60_000));
        let none = report(None);
        assert_eq!(freshest_age(&[&old, &fresh], now), Some(Age::Minutes(5)));
        assert_eq!(freshest_age(&[&old], now), Some(Age::Hours(3)));
        assert_eq!(freshest_age(&[&none], now), None);
        assert_eq!(
            freshest_age(&[&report(Some(now + 5_000))], now),
            Some(Age::Now),
            "a clock skewed ahead never reads as negative"
        );
    }

    fn spent(ts_ms: i64, cost: Option<f64>) -> UsageRecord {
        use crate::usage::model::{Outcome, TokenCounts};
        UsageRecord {
            ts_ms,
            session: 0,
            model: 0,
            tokens: TokenCounts {
                total: 1_000,
                ..Default::default()
            },
            reasoning: None,
            cost_usd: cost,
            duration_ms: None,
            outcome: Outcome::Stop,
        }
    }

    #[test]
    fn spend_splits_today_week_and_days() {
        let now = local_day_start(chrono::Local::now().timestamp_millis()) + 12 * 3_600_000;
        let today = local_day_start(now);
        let yesterday = local_day_start(today - 1);
        let long_ago = today - 40 * 86_400_000;
        let records = [
            spent(today + 1_000, Some(1.25)),
            spent(today + 2_000, None),
            spent(yesterday + 1_000, Some(0.5)),
            spent(long_ago, Some(9.0)),
            // A clock-skewed record from the future is not today's spend.
            spent(now + 3_600_000, Some(100.0)),
        ];
        let summary = spend_summary(&records, now);
        assert_eq!(summary.today.requests, 2);
        assert_eq!(summary.today.tokens, 2_000);
        assert!((summary.today.cost_usd - 1.25).abs() < 1e-9);
        assert!(summary.today.partial(), "one request had no price");
        assert_eq!(summary.days[SPEND_DAYS - 1], summary.today);
        assert_eq!(summary.days[SPEND_DAYS - 2].requests, 1);
        assert!(summary.days.iter().map(|d| d.requests).sum::<u64>() == 3);
        // The week holds today and, unless today is Monday, yesterday.
        let monday = local_week_start(now) == today;
        assert_eq!(summary.week.requests, if monday { 2 } else { 3 });
    }

    #[test]
    fn prefs_round_trip_and_ignore_junk() {
        let prefs = Prefs {
            show_title: false,
            alerts: false,
            alert_threshold: 90,
            pinned_provider: Some("anthropic".into()),
        };
        assert_eq!(Prefs::from_value(&prefs.to_value()), prefs);
        assert_eq!(prefs.title_provider("ollama-cloud"), "anthropic");
        assert_eq!(
            Prefs::default().title_provider("ollama-cloud"),
            "ollama-cloud"
        );
        // Missing fields keep their defaults; an unoffered threshold is ignored.
        let partial = Prefs::from_value(&serde_json::json!({"alertThreshold": 42}));
        assert_eq!(partial, Prefs::default());
    }

    #[test]
    fn a_provider_reads_as_its_worst_window() {
        let report = |percents: &[f32], error: bool| QuotaReport {
            provider: "anthropic".into(),
            kind: QuotaKind::Subscription,
            plan: None,
            windows: percents.iter().map(|p| window(Some(*p))).collect(),
            balances: vec![],
            note: None,
            fetched_at: None,
            error: error.then(|| "HTTP 429".to_string()),
        };
        assert_eq!(
            provider_status(&report(&[10., 40.], false), 80),
            ProviderStatus::Ok
        );
        assert_eq!(
            provider_status(&report(&[10., 80.], false), 80),
            ProviderStatus::Low
        );
        assert_eq!(
            provider_status(&report(&[85., 100.], false), 80),
            ProviderStatus::Limit
        );
        assert_eq!(
            provider_status(&report(&[10.], true), 80),
            ProviderStatus::Error
        );
        // Nothing metered: nothing to warn about.
        assert_eq!(provider_status(&report(&[], false), 80), ProviderStatus::Ok);
    }

    #[test]
    fn spend_is_split_by_the_model_s_provider() {
        let models = vec![
            ModelEntry {
                provider: 0,
                id: "a".into(),
                label: "a".into(),
                priced: true,
            },
            ModelEntry {
                provider: 1,
                id: "b".into(),
                label: "b".into(),
                priced: false,
            },
        ];
        let providers = vec![
            ProviderEntry {
                id: "anthropic".into(),
                label: "Anthropic".into(),
            },
            ProviderEntry {
                id: "ollama".into(),
                label: "Ollama".into(),
            },
            ProviderEntry {
                id: "idle".into(),
                label: "Idle".into(),
            },
        ];
        let mut records = vec![spent(100, Some(0.5)), spent(200, None), spent(300, None)];
        records[1].model = 1;
        records[2].model = 1;
        // Out of range: skipped, not pinned on someone.
        let mut stray = spent(150, Some(9.));
        stray.model = 7;
        records.push(stray);
        // Before the window.
        records.push(spent(10, Some(4.)));

        let rows = spend_by_provider(&records, &models, &providers, 50, 1_000);
        let ids: Vec<&str> = rows.iter().map(|row| row.id.as_str()).collect();
        assert_eq!(ids, ["anthropic", "ollama"]);
        assert_eq!(rows[0].spend.cost_usd, 0.5);
        assert_eq!((rows[1].spend.requests, rows[1].spend.tokens), (2, 2_000));
    }

    #[test]
    fn the_gauge_takes_the_session_and_bars_the_rest_longest_first() {
        let mk = |id: &str, label: &str, percent: Option<f32>, ms: Option<i64>| QuotaWindow {
            id: id.into(),
            label: label.into(),
            used_percent: percent,
            used: None,
            limit: None,
            unit: None,
            resets_at: None,
            window_ms: ms,
        };
        let report = |windows: Vec<QuotaWindow>| QuotaReport {
            provider: "anthropic".into(),
            kind: QuotaKind::Subscription,
            plan: None,
            windows,
            balances: vec![],
            note: None,
            fetched_at: None,
            error: None,
        };
        let week = 7 * 24 * 3_600_000;
        let r = report(vec![
            mk("seven_day", "Weekly", Some(41.), Some(week)),
            mk("five_hour", "5-hour", Some(72.), Some(5 * 3_600_000)),
            mk("extra", "Credits", None, None),
            mk("month", "Monthly", Some(10.), Some(4 * week)),
        ]);
        let card = card_windows(&r).unwrap();
        assert_eq!(card.gauge.id, "five_hour");
        let bars: Vec<&str> = card.bars.iter().map(|w| w.id.as_str()).collect();
        assert_eq!(bars, ["month", "seven_day"]);

        // No session window: the most-used one is the dial.
        let r = report(vec![
            mk("a", "Weekly", Some(20.), None),
            mk("b", "Monthly", Some(64.), None),
        ]);
        assert_eq!(card_windows(&r).unwrap().gauge.id, "b");
        // Nothing metered: the plain card.
        assert!(card_windows(&report(vec![mk("x", "Credits", None, None)])).is_none());
    }

    #[test]
    fn the_norm_is_the_share_of_the_window_gone_by() {
        let mut w = window(Some(41.));
        w.window_ms = Some(1_000);
        w.resets_at = Some(10_000);
        // The window runs 9 000..10 000.
        assert_eq!(norm(&w, 9_860), Some(0.86));
        assert_eq!(norm(&w, 8_000), None);
        assert_eq!(norm(&w, 10_001), None);
        w.window_ms = None;
        assert_eq!(norm(&w, 9_500), None);

        assert_eq!(norm_delta(0.41, 0.86), NormDelta::Spare(45));
        assert_eq!(norm_delta(0.64, 0.55), NormDelta::Over(9));
        assert_eq!(norm_delta(0.5, 0.504), NormDelta::OnNorm);
    }

    #[test]
    fn the_week_strip_names_its_days_today_last() {
        // Today is Wednesday (2): Thu … Wed.
        assert_eq!(weekday_slots(2), [3, 4, 5, 6, 0, 1, 2]);
        assert_eq!(weekday_slots(6), [0, 1, 2, 3, 4, 5, 6]);
    }

    #[test]
    fn balance_parts_are_shares_of_the_headline() {
        let balance = |label: &str, amount: f64| QuotaBalance {
            label: label.into(),
            amount,
            currency: "USD".into(),
        };
        let mut report = QuotaReport {
            provider: "deepseek".into(),
            kind: QuotaKind::Balance,
            plan: None,
            windows: vec![],
            balances: vec![
                balance("Total", 2.40),
                balance("Granted", 0.),
                balance("Topped up", 2.40),
            ],
            note: None,
            fetched_at: None,
            error: None,
        };
        let parts = balance_parts(&report).unwrap();
        assert_eq!(parts.head.label, "Total");
        let shares: Vec<f32> = parts.parts.iter().map(|(_, share)| *share).collect();
        assert_eq!(shares, [0., 1.]);

        // An empty wallet has no shares to draw; a part never tops the whole.
        report.balances[0].amount = 0.;
        assert!(balance_parts(&report)
            .unwrap()
            .parts
            .iter()
            .all(|(_, s)| *s == 0.));
        report.balances[0].amount = 1.;
        report.balances[2].amount = 5.;
        assert_eq!(balance_parts(&report).unwrap().parts[1].1, 1.);

        report.balances.clear();
        assert!(balance_parts(&report).is_none());
    }

}
