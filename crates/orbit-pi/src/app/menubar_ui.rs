//! The menu-bar usage panel (macOS): a `PopUp` window hung under the status
//! item. Its Overview tab sums spend and every provider's tightest limit; its
//! Providers tab shows the same quota blocks as the top-bar popover: one row a
//! provider, its meters under its name, no frame around any of it.
//!
//! The panel is its own GPUI window (a non-activating `NSPanel`), so it opens
//! over whatever app is frontmost without bringing Orbit forward, and works
//! while the main window is closed. It owns no data: it views the parked
//! [`OrbitApp`] and repaints when the shell does. The pure decisions — the
//! title, the placement, the age label — live in `crate::menubar`.

use std::{
    cell::Cell,
    rc::Rc,
    time::{Duration, Instant},
};

use gpui::{
    canvas, fill, size, Animation, AnimationExt, App, Bounds, Div, Entity, FocusHandle, Global,
    KeyDownEvent, Subscription, WindowBackgroundAppearance, WindowBounds, WindowHandle, WindowKind,
    WindowOptions,
};

use super::session::{quota_amount, quota_provider_card, quota_reset_hint, quota_tint};
use super::*;
use crate::menubar::{
    self, Age, CardWindows, NormDelta, ProviderSpend, Spend, SpendSummary, PANEL_W,
};
use crate::theme::tokens::{
    chart, panel, ButtonSize, DynamicSpacing, IconSize, Motion, Radius, TextSize,
};
use crate::toast::ToastKind;
use crate::tray::PanelAnchor;
use crate::ui::button::{Button, ButtonGroup, ButtonVariant, IconButton, SegmentFill};
use crate::ui::popover::DismissGuard;
use crate::ui::card::stat_tile;
use crate::motion::Hover;
use crate::ui::prelude::*;
use crate::ui::style::text::num_font;
use crate::ui::text::EllipsizedLine;
use crate::usage::format as usage_format;

/// Data older than this is re-fetched when the panel opens.
const STALE_AFTER_MS: i64 = 5 * 60_000;

/// The open panel, if any, and the guard that stops the click which closed it
/// (by taking focus away) from opening it again on its own release.
#[derive(Default)]
struct PanelState {
    window: Option<WindowHandle<MenuBarPanel>>,
    dismissed: DismissGuard,
    /// The tab the panel was last left on.
    tab: PanelTab,
}

impl Global for PanelState {}

/// How often the alert rule looks at the quota cache. Snapshots land every
/// minute or so; a few seconds' delay on an alert is invisible.
const ALERT_CHECK_EVERY: Duration = Duration::from_secs(5);

impl OrbitApp {
    /// The status item's title for the current headline quota, unless the
    /// user turned it off.
    pub(crate) fn menu_bar_status(&self) -> Option<String> {
        if !self.menubar_prefs.show_title {
            return None;
        }
        let provider = self.menubar_prefs.title_provider(&self.model_provider);
        menubar::status_text(&self.quota.headline(provider))
    }

    /// The used fraction the menu-bar icon's dial shows: the same headline
    /// window as the title, drawn even while the title is switched off.
    pub(crate) fn menu_bar_fraction(&self) -> Option<f32> {
        let provider = self.menubar_prefs.title_provider(&self.model_provider);
        menubar::status_fraction(&self.quota.headline(provider))
    }

    /// Show the bridge's last readings until this launch's first snapshot
    /// lands (`quota::load_shared_cache`), so the cards and the menu-bar
    /// title are not blank. Called once from the app's startup path, not from
    /// `OrbitApp::new`, which tests use and which must not read the real home
    /// folder.
    pub(crate) fn seed_quota_from_shared_cache(&mut self) {
        self.quota.seed(crate::quota::load_shared_cache());
    }

    /// Post a notification for every quota window that newly passed the
    /// user's threshold or ran out (`quota_alerts::due_alerts`). Called from
    /// the heartbeat; does its work at most every [`ALERT_CHECK_EVERY`].
    pub(crate) fn check_quota_alerts(&mut self) {
        if !self.menubar_prefs.alerts {
            return;
        }
        // With every notification channel off nothing can be shown, so hold
        // the alert rather than mark it posted: it arrives once a channel is
        // turned back on, if the window is still past its threshold.
        let channels = self.notification_prefs;
        if !channels.desktop && !channels.sound && !channels.toasts {
            return;
        }
        let now = Instant::now();
        if self
            .quota_alerts_checked
            .is_some_and(|at| now.duration_since(at) < ALERT_CHECK_EVERY)
        {
            return;
        }
        self.quota_alerts_checked = Some(now);
        let now_ms = chrono::Local::now().timestamp_millis();
        let reports = self.quota.usage_reports(&self.model_provider);
        let alerts = crate::quota_alerts::due_alerts(
            &reports,
            self.menubar_prefs.alert_threshold,
            &self.quota_alerts,
            now_ms,
        );
        if alerts.is_empty() {
            return;
        }
        for alert in &alerts {
            let provider = crate::providers::provider_display_name(&alert.provider);
            let (title, kind) = match alert.level {
                crate::quota_alerts::Level::Threshold => (
                    tr!(
                        "menubar.alert_threshold",
                        provider = provider,
                        percent = alert.percent
                    ),
                    ToastKind::Warning,
                ),
                crate::quota_alerts::Level::Exhausted => (
                    tr!("menubar.alert_exhausted", provider = provider),
                    ToastKind::Error,
                ),
            };
            let body = super::session::quota_reset_hint(alert.resets_at, now_ms);
            self.post_notification(None, Some(&title), &alert.window_label, &body, kind);
        }
        self.quota_alerts.mark(&alerts, now_ms);
    }
}

/// Open the panel under `anchor`, or close it when it is already open.
pub(crate) fn toggle_menu_bar_panel(
    shell: Entity<OrbitApp>,
    anchor: Option<PanelAnchor>,
    cx: &mut App,
) {
    let open = cx.default_global::<PanelState>().window.take();
    if let Some(handle) = open {
        handle
            .update(cx, |_, window, _| window.remove_window())
            .ok();
        return;
    }
    if cx.global_mut::<PanelState>().dismissed.swallows() {
        return;
    }
    open_panel(shell, anchor, cx);
}

/// Close the panel if it is open (the main window is coming forward).
pub(crate) fn close_menu_bar_panel(cx: &mut App) {
    let Some(handle) = cx.try_global::<PanelState>().and_then(|state| state.window) else {
        return;
    };
    cx.global_mut::<PanelState>().window = None;
    handle
        .update(cx, |_, window, _| window.remove_window())
        .ok();
}

fn open_panel(shell: Entity<OrbitApp>, anchor: Option<PanelAnchor>, cx: &mut App) {
    let display = anchor
        .and_then(|anchor| {
            cx.displays()
                .into_iter()
                .find(|display| u64::from(display.id()) == u64::from(anchor.display))
        })
        .or_else(|| cx.primary_display());
    let Some(display) = display else {
        return;
    };
    let screen = display.bounds().size;
    let (display_w, display_h) = (f32::from(screen.width), f32::from(screen.height));
    // No frame to hang from: the top-right corner, where status items live.
    let (x, y) = match anchor {
        Some(anchor) => menubar::panel_origin(&anchor, display_w),
        None => (display_w - PANEL_W - 8., 28.),
    };
    let max_h = menubar::panel_max_height(y, display_h);

    // Fetch again if what the shell holds is old; the cards show what is
    // there meanwhile, with its age in the header.
    shell.update(cx, |app, cx| {
        let now = chrono::Local::now().timestamp_millis();
        let reports = app.quota.usage_reports(&app.model_provider);
        let stale = match reports.iter().filter_map(|report| report.fetched_at).max() {
            Some(newest) => now - newest >= STALE_AFTER_MS,
            None => true,
        };
        if stale {
            app.quota_refresh(cx);
        }
        // Spend comes from the Usage page's index of pi's session files; ask
        // for a fresh scan (rate-limited inside the page; off the UI thread).
        app.usage.update(cx, |page, cx| page.mark_stale(cx));
    });

    let options = WindowOptions {
        // Opened at its tallest and fitted to its content on the first frame.
        // The window is clear, so the part the card does not cover is never
        // seen before the fit.
        window_bounds: Some(WindowBounds::Windowed(Bounds {
            origin: point(px(x), px(y)),
            size: size(px(PANEL_W), px(max_h)),
        })),
        titlebar: None,
        focus: true,
        show: true,
        kind: WindowKind::PopUp,
        is_movable: false,
        is_resizable: false,
        is_minimizable: false,
        display_id: Some(display.id()),
        window_background: WindowBackgroundAppearance::Transparent,
        app_id: Some("dev.orbit.pi".into()),
        ..Default::default()
    };
    let opened = cx.open_window(options, move |window, cx| {
        cx.new(|cx| MenuBarPanel::new(shell, max_h, window, cx))
    });
    cx.spawn(async move |cx| {
        match opened.await {
            Ok(handle) => cx.update(|cx| cx.global_mut::<PanelState>().window = Some(handle)),
            Err(err) => eprintln!("Orbit: could not open the usage panel: {err}"),
        }
    })
    .detach();
}

/// The panel's root view.
pub(crate) struct MenuBarPanel {
    shell: Entity<OrbitApp>,
    focus: FocusHandle,
    max_h: f32,
    /// The content height the window was last fitted to.
    fitted: Rc<Cell<f32>>,
    /// The spend fold, kept until the usage index or the day changes: the
    /// panel repaints with the shell, far more often than either moves.
    spend: Option<(SpendKey, PanelSpend)>,
    _repaint: Subscription,
    _usage: Subscription,
    _activation: Subscription,
}

impl MenuBarPanel {
    fn new(
        shell: Entity<OrbitApp>,
        max_h: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        // The shell notifies whenever its state moves (a quota snapshot, a
        // refresh finishing); the panel shows that state, so it follows.
        let repaint = cx.observe(&shell, |_, _, cx| cx.notify());
        // A finished usage scan lands on the Usage page, not the shell.
        let usage = shell.read(cx).usage.clone();
        let usage = cx.observe(&usage, |_, _, cx| cx.notify());
        // A click anywhere else takes key status from the panel: that is the
        // outside click that closes it.
        let activation = cx.observe_window_activation(window, |_, window, cx| {
            if !window.is_window_active() {
                dismiss(window, cx, true);
            }
        });
        Self {
            shell,
            focus,
            max_h,
            fitted: Rc::new(Cell::new(max_h)),
            spend: None,
            _repaint: repaint,
            _usage: usage,
            _activation: activation,
        }
    }
}

/// What a cached [`SpendSummary`] was folded from: the index's scan time and
/// the local day it was folded on.
type SpendKey = (i64, i64);

/// What the Overview tab folds from the usage index.
#[derive(Clone)]
struct PanelSpend {
    summary: SpendSummary,
    /// This week's spend per provider, costliest first.
    providers: Vec<ProviderSpend>,
}

impl MenuBarPanel {
    /// Today / this week / seven days of spend and this week per provider,
    /// or `None` before the first usage scan lands.
    fn spend_summary(&mut self, cx: &App) -> Option<PanelSpend> {
        let page = self.shell.read(cx).usage.read(cx);
        let index = page.index()?;
        let now = chrono::Local::now().timestamp_millis();
        let key = (
            index.scanned_at_ms,
            crate::usage::model::local_day_start(now),
        );
        if let Some((cached, summary)) = &self.spend {
            if *cached == key {
                return Some(summary.clone());
            }
        }
        let spend = PanelSpend {
            summary: menubar::spend_summary(&index.requests, now),
            providers: menubar::spend_by_provider(
                &index.requests,
                &index.models,
                &index.providers,
                crate::usage::model::local_week_start(now),
                now,
            ),
        };
        self.spend = Some((key, spend.clone()));
        Some(spend)
    }
}

/// Close the panel from inside its own window. `outside` arms the guard so
/// the status-item click that caused it does not reopen the panel.
fn dismiss(window: &mut Window, cx: &mut App, outside: bool) {
    let state = cx.default_global::<PanelState>();
    state.window = None;
    if outside {
        state.dismissed.arm();
    }
    window.remove_window();
}

/// Close the panel, then run `then` against the app once the window is gone.
fn dismiss_then(window: &mut Window, cx: &mut App, then: impl FnOnce(&mut App) + 'static) {
    dismiss(window, cx, false);
    cx.defer(then);
}

impl Render for MenuBarPanel {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = *theme::get(cx);
        let spend = self.spend_summary(cx);
        let tab = cx
            .try_global::<PanelState>()
            .map(|state| state.tab)
            .unwrap_or_default();
        let panel = cx.entity();
        let shell = self.shell.clone();
        let app = self.shell.read(cx);
        let now = chrono::Local::now().timestamp_millis();

        let reports = app.quota.usage_reports(&app.model_provider);
        let hidden = &app.hidden_quota_providers;
        let visible: Vec<&QuotaReport> = reports
            .into_iter()
            .filter(|report| !hidden.contains(&report.provider))
            .collect();
        let age = menubar::freshest_age(&visible, now);
        let threshold = app.menubar_prefs.alert_threshold;

        let refresh_icon = refresh_glyph(
            "menubar-refresh-spin",
            ButtonSize::Medium.icon_size().px(&theme),
            app.quota_refreshing,
            theme.text_secondary,
            theme,
        );
        let refresh = IconButton::glyph("menubar-refresh", refresh_icon)
            .size(ButtonSize::Medium)
            .tip(tr!("common.refresh"))
            .on_mouse_up(&theme, {
                let shell = shell.clone();
                move |_, _, cx| shell.update(cx, |app, cx| app.quota_refresh(cx))
            });

        // Live while a pi process is up: only a running session fetches new
        // readings. Otherwise the panel shows the last ones, and says so.
        let live = app.client.is_some();
        let mut status = if live {
            tr!("menubar.live")
        } else {
            tr!("menubar.offline")
        };
        if let Some(age) = age {
            status = format!("{status} · {}", age_label(age));
        }
        let dot = div().flex_none().size(px(7.)).rounded_full().bg(if live {
            theme.success
        } else {
            theme.text_muted
        });
        let heading = div()
            .flex()
            .flex_col()
            .gap(px(1.))
            .child(
                div()
                    .text_size(TextSize::Default.px(&theme))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme.text_primary)
                    .child(tr!("menu.usage")),
            )
            .child(
                div().flex().items_center().gap(px(5.)).child(dot).child(
                    div()
                        .text_size(TextSize::XSmall.px(&theme))
                        .text_color(theme.text_secondary)
                        .child(status),
                ),
            );

        let mut tabs = ButtonGroup::new(SegmentFill::Selected).size(ButtonSize::Default);
        for (index, (choice, label)) in [
            (PanelTab::Providers, tr!("menubar.tab_providers")),
            (PanelTab::Overview, tr!("menubar.tab_overview")),
        ]
        .into_iter()
        .enumerate()
        {
            let panel = panel.clone();
            tabs = tabs.segment(
                ("menubar-tab", index),
                label,
                choice == tab,
                move |_, _, cx| {
                    cx.default_global::<PanelState>().tab = choice;
                    panel.update(cx, |_, cx| cx.notify());
                },
            );
        }

        let header = div()
            .flex_none()
            .px(DynamicSpacing::Base12.px(&theme))
            .pt(px(10.))
            .pb(DynamicSpacing::Base08.px(&theme))
            .border_b_1()
            .border_color(theme.hairline())
            .flex()
            .flex_col()
            .gap(DynamicSpacing::Base08.px(&theme))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(DynamicSpacing::Base08.px(&theme))
                    .child(heading)
                    .child(div().flex_1())
                    .child(refresh),
            )
            .child(tabs.render(&theme).w_full());

        // The tab's content is the part that scrolls: header and footer stay
        // put, and `min_h_0` lets it give way once the card reaches its cap.
        // Each card carries its own frame and inset, so the list is parted by
        // one step of space between cards, not by a padding around them all.
        let mut body = div()
            .id("menubar-body")
            .min_h_0()
            .overflow_y_scroll()
            .p(DynamicSpacing::Base08.px(&theme))
            .flex()
            .flex_col()
            .gap(DynamicSpacing::Base08.px(&theme));
        let reduce_motion = theme.reduce_motion();
        // The Overview's columns and bars share one reveal clock, started when
        // the tab is shown (opening the panel or switching to it).
        let overview_reveal = Rc::new(Cell::new(if reduce_motion { 1. } else { 0. }));
        body = match tab {
            PanelTab::Overview => body.children(overview(
                app,
                spend.as_ref(),
                &visible,
                threshold,
                now,
                overview_reveal.clone(),
                theme,
            )),
            PanelTab::Providers => {
                if visible.is_empty() {
                    body.child(no_usage(theme))
                } else {
                    body.children(visible.iter().map(|report| {
                        usage_card(app, report, threshold, now, false, None, true, theme)
                    }))
                }
            }
        };

        let body = if tab == PanelTab::Overview && !reduce_motion {
            body.with_animation(
                "menubar-overview-reveal",
                Animation::new(chart::DRAW).with_easing(chart::ease()),
                move |body, progress| {
                    overview_reveal.set(progress);
                    body
                },
            )
            .into_any_element()
        } else {
            body.into_any_element()
        };

        let footer_button = |id: &'static str, label: String| {
            Button::new(id, ButtonVariant::Ghost)
                .size(ButtonSize::Default)
                .render(&theme)
                .child(label)
        };
        let footer = div()
            .flex_none()
            .px(DynamicSpacing::Base06.px(&theme))
            .py(DynamicSpacing::Base06.px(&theme))
            .border_t_1()
            .border_color(theme.hairline())
            .flex()
            .items_center()
            .gap(DynamicSpacing::Base04.px(&theme))
            .child(
                footer_button("menubar-show", tr!("tray.show_orbit")).on_mouse_up(
                    MouseButton::Left,
                    |_, window, cx| {
                        dismiss_then(window, cx, |cx| {
                            crate::main_window::reveal(cx);
                        })
                    },
                ),
            )
            .child(
                footer_button("menubar-usage", tr!("menubar.usage_details")).on_mouse_up(
                    MouseButton::Left,
                    move |_, window, cx| {
                        let shell = shell.clone();
                        dismiss_then(window, cx, move |cx| {
                            crate::main_window::reveal(cx);
                            shell.update(cx, |app, cx| app.open_usage(cx));
                        })
                    },
                ),
            )
            .child(div().flex_1())
            .child(
                footer_button("menubar-quit", tr!("tray.quit_orbit"))
                    .on_mouse_up(MouseButton::Left, |_, window, cx| {
                        dismiss_then(window, cx, crate::main_window::request_quit)
                    }),
            );

        // Measure the card on each frame and fit the window to it once the
        // frame is done (resizing mid-draw would re-enter the window).
        let fitted = self.fitted.clone();
        let measure = canvas(
            move |bounds, window, cx| {
                let height = f32::from(bounds.size.height).ceil();
                if (height - fitted.get()).abs() < 0.5 || height < 1. {
                    return;
                }
                fitted.set(height);
                let handle = window.window_handle();
                cx.defer(move |cx| {
                    handle
                        .update(cx, |_, window, _| {
                            crate::tray::fit_panel_height(window, height)
                        })
                        .ok();
                });
            },
            |_, _, _, _| {},
        )
        .absolute()
        .size_full();

        // Bespoke: this card *is* a window, so it takes the floating surface's
        // fill, radius and hairline but not its frost — a backdrop blur here
        // would sample the window's own clear pixels, not the desktop — and
        // not its drop shadow, which the window edge would clip.
        let card = div()
            .relative()
            .w_full()
            .flex_none()
            .max_h(px(self.max_h))
            .flex()
            .flex_col()
            .overflow_hidden()
            .bg(theme.surface_elevated)
            .rounded(panel::RADIUS.px(&theme))
            .border_1()
            .border_color(theme.border_strong)
            .font_family(theme::ui_font_family())
            .child(header)
            .child(body)
            .child(footer)
            .child(measure);

        div()
            .id("menubar-panel")
            .debug_selector(|| "menubar-panel".to_string())
            .track_focus(&self.focus)
            .size_full()
            .flex()
            .flex_col()
            .on_key_down(cx.listener(|_, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key == "escape" {
                    dismiss(window, cx, false);
                }
            }))
            .child(card)
    }
}

/// The panel's two views. Providers opens first — the limits are what the
/// menu-bar title is about. Remembered while the app runs, so the panel
/// reopens where it was left.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum PanelTab {
    Overview,
    #[default]
    Providers,
}

/// The Overview tab: spend tiles, the last seven days as cell columns, every
/// provider's tightest limit as a cell bar with its norm, and this week's
/// spend by provider. Columns and bars fill on one clock, `reveal`.
fn overview(
    app: &OrbitApp,
    spend: Option<&PanelSpend>,
    reports: &[&QuotaReport],
    threshold: u8,
    now: i64,
    reveal: Rc<Cell<f32>>,
    theme: Theme,
) -> Vec<AnyElement> {
    let mut sections = Vec::new();
    match spend {
        Some(spend) => {
            let summary = &spend.summary;
            sections.push(
                div()
                    .flex()
                    .gap(DynamicSpacing::Base06.px(&theme))
                    .child(spend_tile(
                        tr!("menubar.today"),
                        cost_text(&summary.today),
                        tr!(
                            "menubar.tokens",
                            count = usage_format::compact(summary.today.tokens)
                        ),
                        theme,
                    ))
                    .child(spend_tile(
                        tr!("menubar.this_week"),
                        cost_text(&summary.week),
                        tr!(
                            "menubar.tokens",
                            count = usage_format::compact(summary.week.tokens)
                        ),
                        theme,
                    ))
                    .child(spend_tile(
                        tr!("menubar.requests"),
                        usage_format::compact(summary.today.requests),
                        tr!(
                            "menubar.requests_week",
                            count = usage_format::compact(summary.week.requests)
                        ),
                        theme,
                    ))
                    .into_any_element(),
            );
            let (chart, peak) = day_columns(summary, reveal.clone(), theme);
            sections.push(section(tr!("menubar.last_7_days"), peak, chart, theme));
        }
        None => sections.push(section(
            tr!("menubar.spend"),
            None,
            div()
                .text_size(TextSize::Small.px(&theme))
                .text_color(theme.text_secondary)
                .child(tr!("menubar.reading_history"))
                .into_any_element(),
            theme,
        )),
    }

    if reports.is_empty() {
        sections.push(no_usage(theme));
    } else {
        // Every provider as its own card, reading like the Providers tab's: the
        // same header (with the reset countdown) and meter rows the popover
        // shows, so the panel and the popover say the same thing in the same
        // shape. A balance-only provider keeps the compact row — it has no
        // meters to card.
        sections.push(
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(DynamicSpacing::Base08.px(&theme))
                .children(reports.iter().map(|report| {
                    if menubar::card_windows(report).is_some() {
                        usage_card(app, report, threshold, now, false, None, true, theme)
                    } else {
                        limit_row(report, threshold, now, reveal.clone(), theme)
                    }
                }))
                .into_any_element(),
        );
    }

    if let Some(spend) = spend {
        if !spend.providers.is_empty() {
            let by_cost = spend.providers.iter().any(|row| row.spend.priced > 0);
            let value = |row: &ProviderSpend| {
                if by_cost {
                    row.spend.cost_usd
                } else {
                    row.spend.tokens as f64
                }
            };
            let peak = spend.providers.iter().map(value).fold(0.0_f64, f64::max);
            let rows = div()
                .flex()
                .flex_col()
                .gap(DynamicSpacing::Base08.px(&theme))
                .children(spend.providers.iter().map(|row| {
                    let share = if peak > 0. { value(row) / peak } else { 0. };
                    let figure = if by_cost {
                        cost_text(&row.spend)
                    } else {
                        tr!(
                            "menubar.tokens",
                            count = usage_format::compact(row.spend.tokens)
                        )
                    };
                    let bar = meter_bar(share as f32, None, theme.accent, reveal.clone(), theme);
                    provider_line(
                        &row.id,
                        None,
                        Some(bar.into_any_element()),
                        figure,
                        None,
                        theme,
                    )
                }));
            sections.push(section(
                tr!("menubar.by_provider_week"),
                None,
                rows.into_any_element(),
                theme,
            ));
        }
    }
    sections
}

/// A titled group inside the Overview tab, on the same ink wash as the
/// provider cards so both tabs read as one surface. `trailing` is a quiet
/// figure at the title's right (the chart's peak).
fn section(
    title: String,
    trailing: Option<String>,
    content: AnyElement,
    theme: Theme,
) -> AnyElement {
    div()
        .w_full()
        .rounded(panel::RADIUS.px(&theme))
        .border_1()
        .border_color(theme.hairline())
        .bg(theme.overlay)
        .px(DynamicSpacing::Base12.px(&theme))
        .py(px(10.))
        .flex()
        .flex_col()
        .gap(DynamicSpacing::Base08.px(&theme))
        .child(
            div()
                .flex()
                .items_center()
                .gap(DynamicSpacing::Base08.px(&theme))
                .text_size(TextSize::XSmall.px(&theme))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme.text_secondary)
                        .child(title),
                )
                .children(trailing.map(|text| {
                    div()
                        .flex_none()
                        .font(num_font())
                        .text_color(theme.text_muted)
                        .child(text)
                })),
        )
        .child(content)
        .into_any_element()
}

/// One spend figure in the panel: the shared [`stat_tile`] in the panel's
/// own quiet box, three to a row.
fn spend_tile(label: String, value: String, detail: String, theme: Theme) -> AnyElement {
    stat_tile(label, value, Some(detail), &theme)
        .rounded(panel::RADIUS.px(&theme))
        .border_1()
        .border_color(theme.hairline())
        .bg(theme.overlay)
        .px(DynamicSpacing::Base06.px(&theme))
        .py(DynamicSpacing::Base08.px(&theme))
        .into_any_element()
}

/// How many of `cells` to light for `share` at reveal `progress`. Any use
/// lights at least one cell once the reveal is done, so 1 % never reads as
/// nothing.
fn lit_cells(share: f32, cells: usize, progress: f32) -> usize {
    if share <= 0. {
        return 0;
    }
    let full = ((share * cells as f32).round() as usize).clamp(1, cells);
    (full as f32 * progress).round() as usize
}

/// Cells stacked in each day's column.
const COLUMN_CELLS: usize = 8;
const COLUMN_CELL_H: f32 = 5.;
const COLUMN_GAP: f32 = 2.;

/// The last seven days as columns of cells, today last and in the accent,
/// with the weekday under each; and the peak day's figure for the section
/// title. Columns plot cost when any request this week was priced, otherwise
/// tokens, so a run on an unpriced model still shows its shape. A day with
/// any use lights at least one cell — a quiet day is not an empty one.
fn day_columns(
    summary: &SpendSummary,
    reveal: Rc<Cell<f32>>,
    theme: Theme,
) -> (AnyElement, Option<String>) {
    let by_cost = summary.week.priced > 0;
    let value = |spend: &Spend| {
        if by_cost {
            spend.cost_usd
        } else {
            spend.tokens as f64
        }
    };
    let peak = summary.days.iter().map(value).fold(0.0_f64, f64::max);
    let shares: Vec<f32> = summary
        .days
        .iter()
        .map(|day| {
            if peak > 0. {
                (value(day) / peak) as f32
            } else {
                0.
            }
        })
        .collect();
    let peak_text = (peak > 0.).then(|| {
        let figure = if by_cost {
            usage_format::cost(peak)
        } else {
            usage_format::compact(peak as u64)
        };
        tr!("menubar.peak", value = figure)
    });

    let (lit_today, lit_past, unlit) = (
        theme.accent,
        theme.accent.opacity(0.5),
        theme.text_muted.opacity(0.15),
    );
    let height = COLUMN_CELLS as f32 * (COLUMN_CELL_H + COLUMN_GAP) - COLUMN_GAP;
    let columns = canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            let count = shares.len();
            let gap = 6.;
            let width = f32::from(bounds.size.width);
            let column = (width - gap * (count - 1) as f32) / count as f32;
            if column <= 0. {
                return;
            }
            let (x0, bottom) = (
                f32::from(bounds.origin.x),
                f32::from(bounds.origin.y) + f32::from(bounds.size.height),
            );
            let progress = reveal.get();
            for (slot, share) in shares.iter().enumerate() {
                let lit = lit_cells(*share, COLUMN_CELLS, progress);
                let ink = if slot == count - 1 {
                    lit_today
                } else {
                    lit_past
                };
                let x = x0 + slot as f32 * (column + gap);
                for cell in 0..COLUMN_CELLS {
                    let y = bottom - (cell + 1) as f32 * (COLUMN_CELL_H + COLUMN_GAP) + COLUMN_GAP;
                    window.paint_quad(
                        fill(
                            Bounds::new(point(px(x), px(y)), size(px(column), px(COLUMN_CELL_H))),
                            if cell < lit { ink } else { unlit },
                        )
                        .corner_radii(px(1.5)),
                    );
                }
            }
        },
    )
    .w_full()
    .h(px(height));

    let today = chrono::Datelike::weekday(&chrono::Local::now()).num_days_from_monday();
    let last = menubar::SPEND_DAYS - 1;
    let labels = div().flex().gap(px(6.)).children(
        menubar::weekday_slots(today)
            .into_iter()
            .enumerate()
            .map(|(slot, weekday)| {
                let is_today = slot == last;
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .justify_center()
                    .truncate()
                    .text_size(TextSize::XSmall.px(&theme))
                    .when(is_today, |label| label.font_weight(FontWeight::MEDIUM))
                    .text_color(if is_today {
                        theme.text_primary
                    } else {
                        theme.text_muted
                    })
                    .child(crate::i18n::translate(&format!("usage.weekday_{weekday}")))
            }),
    );
    let chart = div()
        .flex()
        .flex_col()
        .gap(px(5.))
        .child(columns)
        .child(labels)
        .into_any_element();
    (chart, peak_text)
}

/// A provider's session limit as one row: mark, name, a badge when it is not
/// calm and the percent; the window's name and reset; and the window as a
/// cell bar with today's norm. Every row shows the same kind of limit — the
/// rolling 5-hour window, else the provider's main one (the Providers dial,
/// `menubar::card_windows`) — and says which, so rows compare like for like.
fn limit_row(
    report: &QuotaReport,
    threshold: u8,
    now: i64,
    reveal: Rc<Cell<f32>>,
    theme: Theme,
) -> AnyElement {
    let status = menubar::provider_status(report, threshold);
    let window = menubar::card_windows(report).map(|windows| windows.gauge);
    let used = window
        .and_then(|window| window.fraction())
        .map(|fraction| fraction.clamp(0., 1.));
    let money = |balance: &orbit_rpc::QuotaBalance| {
        if balance.currency.is_empty() {
            quota_amount(balance.amount)
        } else {
            format!("{} {}", quota_amount(balance.amount), balance.currency)
        }
    };
    // A balance-only provider (credits, a wallet) has no meter. It keeps the
    // row's three lines all the same: its first balance is the figure, the
    // caption names it, and its other balances sit where the bar would.
    let head = report.balances.first().filter(|_| used.is_none());
    let figure = match (used, head) {
        (Some(used), _) => format!("{}%", (used * 100.).round() as u8),
        (None, Some(head)) => money(head),
        (None, None) => "—".to_string(),
    };
    let ink = match status {
        menubar::ProviderStatus::Limit | menubar::ProviderStatus::Error => theme.error,
        _ => quota_tint(used.unwrap_or(0.), theme),
    };
    let norm = window.and_then(|window| menubar::norm(window, now));
    let bar = match (used, head) {
        (Some(used), _) => Some(meter_bar(used, norm, ink, reveal, theme).into_any_element()),
        (None, Some(_)) if report.balances.len() > 1 => Some(
            div()
                .flex()
                .flex_wrap()
                .gap(px(4.))
                .children(report.balances.iter().skip(1).map(|balance| {
                    div()
                        .flex()
                        .items_center()
                        .gap(px(4.))
                        .px(px(6.))
                        .py(px(1.))
                        .rounded(Radius::Medium.px(&theme))
                        .border_1()
                        .border_color(theme.hairline())
                        .text_size(TextSize::XSmall.px(&theme))
                        .child(
                            div()
                                .text_color(theme.text_secondary)
                                .child(balance.label.clone()),
                        )
                        .child(
                            div()
                                .font(num_font())
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(theme.text_primary)
                                .child(crate::ui::text::number(gpui::SharedString::from(format!("balance-{}", balance.label)), money(balance))),
                        )
                }))
                .into_any_element(),
        ),
        _ => None,
    };
    let badge = (status != menubar::ProviderStatus::Ok).then(|| status_text(status, theme));
    let balance_caption = head.map(|head| format!("{} · {}", tr!("menubar.balance"), head.label));
    let caption = balance_caption.or_else(|| {
        window.map(|window| {
            let name = window_name(window);
            match window.resets_at {
                Some(resets_at) => format!("{name} · {}", quota_reset_hint(resets_at, now)),
                None => name,
            }
        })
    });
    provider_line(&report.provider, caption, bar, figure, badge, theme)
}

/// Mark and name over an optional caption and meter, the figure at the right.
fn provider_line(
    provider: &str,
    caption: Option<String>,
    meter: Option<AnyElement>,
    figure: String,
    badge: Option<AnyElement>,
    theme: Theme,
) -> AnyElement {
    let name = div()
        .flex()
        .items_center()
        .gap(px(6.))
        .child(icon_dyn(
            crate::model_selector::provider_icon(provider),
            IconSize::XSmall.px(&theme),
            provider_mark_color(provider, &theme, theme.text_muted),
        ))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_size(TextSize::Small.px(&theme))
                .text_color(theme.text_primary)
                .child(crate::providers::provider_display_name(provider)),
        )
        .children(badge)
        .child(
            div()
                .flex_none()
                .font(num_font())
                .text_size(TextSize::Small.px(&theme))
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme.text_primary)
                .child(crate::ui::text::number(gpui::SharedString::from(format!("quota-{provider}")), figure)),
        );
    div()
        .flex()
        .flex_col()
        .gap(px(4.))
        .child(name)
        .children(caption.map(|caption| {
            div()
                .text_size(TextSize::XSmall.px(&theme))
                .text_color(theme.text_secondary)
                .child(caption)
        }))
        .children(meter.map(|meter| div().flex().child(meter)))
        .into_any_element()
}

/// A window's name on the usage cards: any 5-hour window is "5-hour",
/// whatever the adapter calls it, so one card never names one window two
/// ways; others keep the provider's label.
fn window_name(window: &orbit_rpc::QuotaWindow) -> String {
    if crate::quota::is_five_hour_window(window) {
        tr!("menubar.window_5h")
    } else {
        window.label.clone()
    }
}

/// The block for one provider, by what it reports: windows with a used share
/// get the metered block, balances alone the balance block, and an error or
/// anything else the plain block that can say it. Shared by the menu-bar panel
/// and the in-app usage popover. `action` sits at the end of the header row (the
/// popover's hide toggle); `hidden` names the block for the popover's hidden
/// group and dims its mark and meters.
#[allow(clippy::too_many_arguments)]
pub(super) fn usage_card(
    app: &OrbitApp,
    report: &QuotaReport,
    threshold: u8,
    now: i64,
    hidden: bool,
    action: Option<AnyElement>,
    animate: bool,
    theme: Theme,
) -> AnyElement {
    let status = menubar::provider_status(report, threshold);
    let selector = format!(
        "quota-card-{}-{}",
        if hidden { "hidden" } else { "visible" },
        report.provider
    );
    let card = match menubar::card_windows(report) {
        Some(windows) if report.error.is_none() => {
            limit_card(report, windows, status, now, hidden, action, animate, theme)
        }
        None if report.error.is_none() && !report.balances.is_empty() => {
            balance_card(report, status, now, hidden, action, animate, theme)
        }
        _ => {
            return quota_provider_card(app, report, theme, hidden, action);
        }
    };
    div()
        .w_full()
        .id(SharedString::from(selector.clone()))
        .debug_selector(move || selector.clone())
        .child(card)
        .into_any_element()
}

/// The one width a window's or a balance's name occupies, and the one its value
/// is right-aligned in. Fixed so the meters line up down the list; a label
/// longer than its column ellipsizes rather than wrapping into the bar.
const ROW_LABEL_W: f32 = 56.;
const ROW_VALUE_W: f32 = 34.;
/// The meter: up to [`BAR_CELLS`] cells, the used share lit, and today's norm as
/// a tick standing between them. The row is as tall as the tick, so a meter
/// adds one 6px line to its provider's card. A cell is a 5px square with a 0.25px
/// gap — square segments packed tight, so the meter reads as one solid bar with
/// hairline separations rather than as separate blocks.
const BAR_CELLS: usize = 32;
const CELL: f32 = 5.;
const CELL_GAP: f32 = 0.25;
const TICK_W: f32 = 2.;
const TICK_H: f32 = 6.;
/// How many staggered steps a card's entrance spread runs over: the first row
/// starts at progress 0 and the last at `1 - 1/steps`, so the whole fill lands
/// on the one `chart::DRAW` clock.
const CARD_STAGGER_STEPS: usize = 4;
/// How far a hidden provider's block is dimmed. Only the mark and the meters
/// carry it: the name and the numbers keep full ink, because a provider you hid
/// is still one you might read.
pub(super) const HIDDEN_CARD_DIM: f32 = 0.6;

/// A provider's block in the Providers tab: its name, then one line per metered
/// window — the session first, then the longer ones — with today's norm ticked
/// on each bar. `hidden` dims the mark and the meters, not the reading.
#[allow(clippy::too_many_arguments)]
fn limit_card(
    report: &QuotaReport,
    windows: CardWindows<'_>,
    status: menubar::ProviderStatus,
    now: i64,
    hidden: bool,
    action: Option<AnyElement>,
    animate: bool,
    theme: Theme,
) -> AnyElement {
    // On open, the meters draw from zero on one clock, each window's fill
    // starting a beat after the one above it, so a multi-window card fills top
    // to bottom instead of all at once. Off (the popover re-opens constantly)
    // each meter simply follows its number.
    let entrance = (animate && !theme.reduce_motion()).then(|| Rc::new(Cell::new(0.)));
    // The header carries the block's whole reading at a glance: the headline
    // figure at the right (where every row puts the number you scan for), and
    // the reset countdown when the data gives one — "Limit resets in 4h 9m".
    // It belongs to the block, not to a line of its own: the rows below are all
    // windows, and the one the countdown describes is the first of them.
    let gauge_used = windows.gauge.fraction().unwrap_or(0.).clamp(0., 1.);
    let figure = div()
        .flex_none()
        .font(num_font())
        .text_size(TextSize::Small.px(&theme))
        .font_weight(FontWeight::MEDIUM)
        .text_color(if matches!(
            status,
            menubar::ProviderStatus::Limit | menubar::ProviderStatus::Error
        ) {
            theme.error
        } else {
            theme.text_primary
        })
        .child(crate::ui::text::number("quota-percent", format!("{}%", (gauge_used * 100.).round() as u8)))
        .into_any_element();
    let reset = windows.gauge.resets_at.map(|resets_at| {
        div()
            .flex_none()
            .text_size(TextSize::XSmall.px(&theme))
            .text_color(theme.text_muted)
            .child(quota_reset_hint(resets_at, now))
            .into_any_element()
    });
    let meta = match (reset, windows.gauge.resets_at.is_some()) {
        (Some(reset), true) => Some(
            div()
                .flex()
                .items_center()
                .gap(DynamicSpacing::Base06.px(&theme))
                .child(reset)
                .child(figure)
                .into_any_element(),
        ),
        _ => Some(figure),
    };
    let header = block_header(report, status, hidden, meta, action, theme);

    let mut meters = div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(3.));
    for (beat, window) in std::iter::once(&windows.gauge)
        .chain(&windows.bars)
        .enumerate()
    {
        let used = window.fraction().unwrap_or(0.).clamp(0., 1.);
        let norm = menubar::norm(window, now);
        let label = window_name(window);
        let bar = meter_fill(
            |shown| meter_bar(used, norm, quota_tint(used, theme), shown, theme),
            format!("quota-bar-{}-{}", report.provider, window.id),
            theme,
            used,
            hidden,
            entrance.clone(),
            beat,
        );
        meters = meters.child(meter_row(
            format!("quota-window-{}-{}", report.provider, window.id),
            label,
            bar,
            String::new(),
            norm.map(|norm| tr!("menubar.norm", percent = (norm * 100.).round() as u8)),
            theme,
        ));
    }

    // Only the verdict worth acting on gets a line of its own. The norm itself
    // is the tick on the bars; saying "64% · 12% to spare" under every block was
    // the busiest text in the list.
    let normed = windows.bars.first().copied().unwrap_or(windows.gauge);
    if let (Some(norm), Some(used)) = (menubar::norm(normed, now), normed.fraction()) {
        if let NormDelta::Over(points) = menubar::norm_delta(used, norm) {
            meters = meters.child(
                div()
                    .w_full()
                    .text_size(TextSize::XSmall.px(&theme))
                    .child(
                        div()
                            .text_color(theme.warning)
                            .child(tr!("menubar.norm_over", points = points)),
                    ),
            );
        }
    }

    // One card a provider, on the ink wash with a hairline edge — the popup
    // itself is the raised plane, so the card is the quiet fill that steps off
    // it in every palette. It answers the pointer with the shared row hover:
    // the wash fades in on the interaction clock and the edge deepens a step.
    // Tight: the header and one row a meter.
    let mut block = div()
        .id(ElementId::Name(
            format!("quota-block-{}-{}", if hidden { "hidden" } else { "visible" }, report.provider).into(),
        ))
        .w_full()
        .rounded(panel::RADIUS.px(&theme))
        .border_1()
        .border_color(theme.hairline())
        .bg(theme.overlay)
        .px(DynamicSpacing::Base12.px(&theme))
        .py(DynamicSpacing::Base06.px(&theme))
        .flex()
        .flex_col()
        .gap(DynamicSpacing::Base04.px(&theme))
        .child(header)
        .child(meters);

    for balance in &report.balances {
        block = block.child(meter_row(
            format!("quota-balance-{}-{}", report.provider, balance.label),
            balance.label.clone(),
            div().flex_1().into_any_element(),
            if balance.currency.is_empty() {
                quota_amount(balance.amount)
            } else {
                format!("{} {}", quota_amount(balance.amount), balance.currency)
            },
            None,
            theme,
        ));
    }
    if let Some(fetched) = crate::quota::stale_since(report, now) {
        block = block.child(
            div()
                .text_size(TextSize::XSmall.px(&theme))
                .text_color(theme.text_muted)
                .child(tr!("session.quota_as_of", time = format_epoch_ms(fetched))),
        );
    }
    // The pointer's answer, on the shared interaction clock: the row wash fades
    // in over the card's fill, so a card under the pointer reads one step up
    // from its neighbours without moving or rebuilding. The id and the hover
    // key both carry the visible/hidden tag, so a card shown in the active list
    // and the same provider's card in the Hidden group never share a transition.
    crate::motion::hover(
        block,
        format!(
            "quota-block-{}-{}",
            if hidden { "hidden" } else { "visible" },
            report.provider
        ),
        &theme,
        Hover::wash(&theme),
    )
}

/// A balance-only provider's block in the Providers tab (credits, a wallet):
/// the headline balance in the header, then one line per part of it. Nothing
/// here is a limit, so nothing is drawn as one — each part's bar is its real
/// share of the headline (`menubar::balance_parts`).
#[allow(clippy::too_many_arguments)]
fn balance_card(
    report: &QuotaReport,
    status: menubar::ProviderStatus,
    now: i64,
    hidden: bool,
    action: Option<AnyElement>,
    animate: bool,
    theme: Theme,
) -> AnyElement {
    let Some(balances) = menubar::balance_parts(report) else {
        return div().into_any_element();
    };
    let entrance = (animate && !theme.reduce_motion()).then(|| Rc::new(Cell::new(0.)));
    let head = balances.head;
    let money = |balance: &orbit_rpc::QuotaBalance| {
        if balance.currency.is_empty() {
            quota_amount(balance.amount)
        } else {
            format!("{} {}", quota_amount(balance.amount), balance.currency)
        }
    };
    // The headline is what the wallet holds, so it reads at the right of the
    // header — where every other block puts the number you scan for.
    let total = div()
        .flex_none()
        .font(num_font())
        .text_size(TextSize::Small.px(&theme))
        .font_weight(FontWeight::MEDIUM)
        .text_color(theme.text_primary)
        .child(crate::ui::text::number("balance-total", money(head)))
        .into_any_element();
    let header = block_header(report, status, hidden, Some(total), action, theme);

    // Categorical, not status: the parts are kinds of money, not states. The ink
    // goes by size, so the largest part takes the accent — the colour leads with
    // the money that is actually there.
    let mut by_share: Vec<usize> = (0..balances.parts.len()).collect();
    by_share.sort_by(|a, b| balances.parts[*b].1.total_cmp(&balances.parts[*a].1));
    let palette = [
        theme.accent,
        theme.text_secondary,
        theme.accent.opacity(0.5),
        theme.text_muted,
    ];
    let ink = |ix: usize| {
        let rank = by_share.iter().position(|part| *part == ix).unwrap_or(ix);
        palette[rank % palette.len()]
    };

    let mut meters = div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(3.));
    for (beat, (ix, (part, share))) in balances.parts.iter().enumerate().enumerate() {
        let bar = meter_fill(
            |shown| meter_bar(*share, None, ink(ix), shown, theme),
            format!("quota-part-bar-{}-{ix}", report.provider),
            theme,
            *share,
            hidden,
            entrance.clone(),
            beat,
        );
        meters = meters.child(meter_row(
            format!("quota-part-{}-{ix}", report.provider),
            part.label.clone(),
            bar,
            quota_amount(part.amount),
            None,
            theme,
        ));
    }
    // One card a provider, on the ink wash with a hairline edge — the popup
    // itself is the raised plane, so the card is the quiet fill that steps off
    // it in every palette. It answers the pointer with the shared row hover:
    // the wash fades in on the interaction clock and the edge deepens a step.
    // Tight: the header and one row a meter.
    let mut block = div()
        .id(ElementId::Name(
            format!("quota-block-{}-{}", if hidden { "hidden" } else { "visible" }, report.provider).into(),
        ))
        .w_full()
        .rounded(panel::RADIUS.px(&theme))
        .border_1()
        .border_color(theme.hairline())
        .bg(theme.overlay)
        .px(DynamicSpacing::Base12.px(&theme))
        .py(DynamicSpacing::Base06.px(&theme))
        .flex()
        .flex_col()
        .gap(DynamicSpacing::Base04.px(&theme))
        .child(header)
        .child(meters);
    if let Some(fetched) = crate::quota::stale_since(report, now) {
        block = block.child(
            div()
                .text_size(TextSize::XSmall.px(&theme))
                .text_color(theme.text_muted)
                .child(tr!("session.quota_as_of", time = format_epoch_ms(fetched))),
        );
    }
    crate::motion::hover(
        block,
        format!(
            "quota-block-{}-{}",
            if hidden { "hidden" } else { "visible" },
            report.provider
        ),
        &theme,
        Hover::wash(&theme),
    )
}

/// A block's header: the provider's mark and name, what the reader needs beside
/// them, and the caller's action. The mark is a bare glyph — a tile around it
/// was a box inside a box — and the name ellipsizes, so every block opens on the
/// same line and a comparison scans straight down the names.
fn block_header(
    report: &QuotaReport,
    status: menubar::ProviderStatus,
    hidden: bool,
    meta: Option<AnyElement>,
    action: Option<AnyElement>,
    theme: Theme,
) -> Div {
    let name = crate::providers::provider_display_name(&report.provider);
    let mut header = div()
        .w_full()
        .flex()
        .items_center()
        .gap(DynamicSpacing::Base06.px(&theme))
        .child(
            div()
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .when(hidden, |mark| mark.opacity(HIDDEN_CARD_DIM))
                .child(icon_dyn(
                    crate::model_selector::provider_icon(&report.provider),
                    IconSize::Medium.px(&theme),
                    provider_mark_color(&report.provider, &theme, theme.text_muted),
                )),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .id(ElementId::Name(
                    format!("quota-name-{}", report.provider).into(),
                ))
                .tip(name.clone())
                .text_size(TextSize::Default.px(&theme))
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme.text_primary)
                .child(EllipsizedLine::new(name)),
        );
    // The reset first, then the state, then the caller's control: the countdown
    // is context for the number, the state is the verdict on it.
    header = header.children(meta);
    if status != menubar::ProviderStatus::Ok {
        header = header.child(status_text(status, theme));
    }
    header.children(action)
}

/// One line of a block: a window's name, its meter, its figure. The norm, when
/// there is one, rides the row's tooltip — it is the tick's meaning, and the
/// tick is the mark.
fn meter_row(
    id: String,
    label: String,
    bar: AnyElement,
    value: String,
    norm: Option<String>,
    theme: Theme,
) -> impl IntoElement {
    let mut row = div()
        .w_full()
        .flex()
        .items_center()
        .gap(DynamicSpacing::Base06.px(&theme))
        .id(ElementId::Name(id.clone().into()));
    if let Some(norm) = norm {
        row = row.tip(norm);
    }
    row.child(
        div()
            .flex_none()
            .w(px(ROW_LABEL_W))
            .overflow_hidden()
            .id(ElementId::Name(format!("{id}-label").into()))
            .tip(label.clone())
            .text_size(TextSize::XSmall.px(&theme))
            .text_color(theme.text_secondary)
            .child(EllipsizedLine::new(label)),
    )
    .child(bar)
    // The value column only exists when there is a value: the headline figure
    // sits in the header, so a window row is label + meter and nothing else.
    .children((!value.is_empty()).then(|| {
        div()
            .flex_none()
            .w(px(ROW_VALUE_W))
            .flex()
            .justify_end()
            .font(num_font())
            .text_size(TextSize::Small.px(&theme))
            .font_weight(FontWeight::MEDIUM)
            .text_color(theme.text_primary)
            .child(crate::ui::text::number(gpui::SharedString::from(format!("meter-{id}")), value))
    }))
}

/// The meter a value paints, on one of two clocks. With `entrance` (the card is
/// arriving), the fill grows on the card's `chart::DRAW` clock, offset by the
/// row's `beat` so a multi-row card fills top to bottom; without it, the fill
/// follows the number through a `Motion::Layout` transition, sliding from where
/// the eye last saw it. Reduce Motion resolves both at once. `dim` fades the
/// meter for a hidden provider without touching the numbers beside it.
fn meter_fill<T>(
    build: impl FnOnce(Rc<Cell<f32>>) -> T,
    name: String,
    theme: Theme,
    used: f32,
    dim: bool,
    entrance: Option<Rc<Cell<f32>>>,
    beat: usize,
) -> AnyElement
where
    T: Styled + IntoElement + 'static,
{
    let dim = if dim { HIDDEN_CARD_DIM } else { 1. };
    let shown = Rc::new(Cell::new(1.));
    let element = build(shown.clone()).opacity(dim);
    // On open, the card's entrance clock drives the meter too, offset by its
    // row: beat 0 starts at once and each next row begins a step later, so a
    // multi-row card fills top to bottom. The offset lives in the 0-1 progress
    // space, so it costs no extra clock — just a clamped window on the one the
    // card already runs.
    if entrance.is_some() {
        let span = 1. / (CARD_STAGGER_STEPS as f32);
        let delay = span * beat as f32;
        let shown_at = move |progress: f32| ((progress - delay) / span).clamp(0., 1.);
        return element
            .with_animation(
                ElementId::Name(format!("{name}-enter").into()),
                Animation::new(chart::DRAW).with_easing(chart::ease()),
                move |element, progress| {
                    shown.set(shown_at(progress));
                    element
                },
            )
            .into_any_element();
    }
    crate::motion::state(
        element,
        name,
        &theme,
        Motion::Layout,
        used,
        move |element, target| {
            // The bar takes a 0-1 multiplier over the share it was built with;
            // the transition carries the share itself, so it lands at 1.
            shown.set(if used > 0. {
                (target / used).clamp(0., 1.)
            } else {
                1.
            });
            element
        },
    )
}

/// One meter: [`BAR_CELLS`] cells, the used share lit, and today's norm as a
/// tick standing between them. `shown` (0-1) is the multiplier the transition
/// drives, so a reading that changes lights cells across rather than snapping.
fn meter_bar(
    used: f32,
    norm: Option<f32>,
    ink: Hsla,
    shown: Rc<Cell<f32>>,
    theme: Theme,
) -> impl IntoElement + Styled {
    let marker = theme.text_primary;
    canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            let width = f32::from(bounds.size.width);
            if width <= 0. {
                return;
            }
            let x0 = f32::from(bounds.origin.x);
            let y0 = f32::from(bounds.origin.y);
            let mid = y0 + TICK_H / 2.;
            // As many cells as fit at the CELL + CELL_GAP pitch, up to
            // BAR_CELLS; spread over the full width whatever their count, so
            // meters of different lengths still read on one scale.
            let cells =
                (((width + CELL_GAP) / (CELL + CELL_GAP)).floor() as usize).clamp(6, BAR_CELLS);
            let pitch = if cells > 1 {
                (width - CELL) / (cells - 1) as f32
            } else {
                width
            };
            let lit = lit_cells(used, cells, shown.get());
            for ix in 0..cells {
                let x = x0 + ix as f32 * pitch;
                let color = if ix < lit { ink } else { ink.opacity(0.16) };
                window.paint_quad(
                    fill(
                        Bounds::new(
                            point(px(x), px(mid - CELL / 2.)),
                            size(px(CELL), px(CELL)),
                        ),
                        color,
                    )
                    .corner_radii(px(0.)),
                );
            }
            if let Some(norm) = norm {
                let x = x0 + (width * norm.clamp(0., 1.) - TICK_W / 2.).max(0.);
                window.paint_quad(
                    fill(
                        Bounds::new(point(px(x), px(y0)), size(px(TICK_W), px(TICK_H))),
                        marker,
                    )
                    .corner_radii(px(1.)),
                );
            }
        },
    )
    .flex_1()
    .min_w_0()
    .h(px(TICK_H))
}

/// The provider's state, in the header. A word in the status ink rather than a
/// capsule: the block is a list row, and a filled pill every other row was the
/// loudest thing in the popover.
fn status_text(status: menubar::ProviderStatus, theme: Theme) -> AnyElement {
    use menubar::ProviderStatus;
    let (label, ink) = match status {
        ProviderStatus::Ok => (tr!("menubar.status_ok"), theme.success),
        ProviderStatus::Low => (tr!("menubar.status_low"), theme.warning),
        ProviderStatus::Limit => (tr!("menubar.status_limit"), theme.error),
        ProviderStatus::Error => (tr!("menubar.status_error"), theme.error),
    };
    div()
        .flex_none()
        .text_size(TextSize::Small.px(&theme))
        .font_weight(FontWeight::MEDIUM)
        .text_color(ink)
        .child(label)
        .into_any_element()
}


/// "$1.20", "≥ $1.20" when some requests had no price, "—" when none did.
fn cost_text(spend: &Spend) -> String {
    if spend.priced == 0 {
        "—".to_string()
    } else if spend.partial() {
        tr!(
            "menubar.cost_floor",
            cost = usage_format::cost(spend.cost_usd)
        )
    } else {
        usage_format::cost(spend.cost_usd)
    }
}

/// No provider reports usage yet.
fn no_usage(theme: Theme) -> AnyElement {
    div()
        .w_full()
        .px(DynamicSpacing::Base12.px(&theme))
        .py(DynamicSpacing::Base16.px(&theme))
        .flex()
        .flex_col()
        .items_center()
        .gap(DynamicSpacing::Base06.px(&theme))
        .child(icon(
            "icons/spark.svg",
            IconSize::Medium.px(&theme),
            theme.text_muted,
        ))
        .child(
            div()
                .text_size(TextSize::Small.px(&theme))
                .text_color(theme.text_secondary)
                .child(tr!("session.no_provider_usage")),
        )
        .into_any_element()
}

/// "Updated 4m ago" for the header.
fn age_label(age: Age) -> String {
    match age {
        Age::Now => tr!("menubar.updated_now"),
        Age::Minutes(minutes) => tr!("menubar.updated_minutes", minutes = minutes),
        Age::Hours(hours) => tr!("menubar.updated_hours", hours = hours),
        Age::Days(days) => tr!("menubar.updated_days", days = days),
    }
}

#[cfg(test)]
mod tests {
    use super::lit_cells;

    #[test]
    fn any_use_lights_a_cell_and_the_reveal_grows_from_nothing() {
        assert_eq!(lit_cells(0., 24, 1.), 0);
        assert_eq!(lit_cells(0.01, 24, 1.), 1);
        assert_eq!(lit_cells(0.5, 24, 1.), 12);
        assert_eq!(lit_cells(0.5, 24, 0.), 0);
        assert_eq!(lit_cells(2., 24, 1.), 24);
    }
}
