//! The menu-bar usage panel (macOS): a `PopUp` window hung under the status
//! item. Its Overview tab sums spend and every provider's tightest limit; its
//! Providers tab shows the same quota cards as the top-bar popover, each with
//! a status badge.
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
    canvas, fill, size, Animation, AnimationExt, App, Bounds, Entity, FocusHandle, Global,
    KeyDownEvent, PathBuilder, Subscription, WindowBackgroundAppearance, WindowBounds,
    WindowHandle, WindowKind, WindowOptions,
};

use super::session::{quota_amount, quota_provider_card, quota_reset_hint, quota_tint};
use super::*;
use crate::menubar::{
    self, Age, CardWindows, NormDelta, ProviderSpend, Spend, SpendSummary, PANEL_W,
};
use crate::theme::tokens::{chart, panel, ButtonSize, DynamicSpacing, IconSize, Radius, TextSize};
use crate::toast::ToastKind;
use crate::tray::PanelAnchor;
use crate::ui::button::{Button, ButtonGroup, ButtonVariant, IconButton, SegmentFill};
use crate::ui::chip::{Badge, BadgeFill};
use crate::ui::popover::DismissGuard;
use crate::ui::card::stat_tile;
use crate::ui::prelude::*;
use crate::ui::style::text::num_font;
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
                .find(|display| u32::from(display.id()) == anchor.display)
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
    let opened = cx.open_window(options, |window, cx| {
        cx.new(|cx| MenuBarPanel::new(shell, max_h, window, cx))
    });
    match opened {
        Ok(handle) => cx.global_mut::<PanelState>().window = Some(handle),
        Err(err) => eprintln!("Orbit: could not open the usage panel: {err}"),
    }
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
        window.focus(&focus);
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
        let rows = div()
            .flex()
            .flex_col()
            .gap(DynamicSpacing::Base08.px(&theme))
            .children(
                reports
                    .iter()
                    .map(|report| limit_row(report, threshold, now, reveal.clone(), theme)),
            );
        sections.push(section(
            tr!("menubar.limits"),
            None,
            rows.into_any_element(),
            theme,
        ));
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
                    let bar = cell_bar(share as f32, None, theme.accent, reveal.clone(), theme);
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
        (Some(used), _) => Some(cell_bar(used, norm, ink, reveal, theme).into_any_element()),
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
                                .child(money(balance)),
                        )
                }))
                .into_any_element(),
        ),
        _ => None,
    };
    let badge = (status != menubar::ProviderStatus::Ok).then(|| status_badge(status, theme));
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
                .child(figure),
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

/// The card for one provider, by what it reports: windows with a used share
/// get the dial card, balances alone the balance card, and an error or
/// anything else the plain quota card that can say it. Shared by the
/// menu-bar panel and the in-app usage popover. `action` sits at the end of
/// the name row (the popover's hide toggle); `hidden` names the card for the
/// popover's hidden group; `animate` replays the fill — off where the surface
/// opens often, as the popover does.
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
            let animate = animate && !theme.reduce_motion();
            limit_card(report, windows, status, now, animate, action, theme)
        }
        None if report.error.is_none() && !report.balances.is_empty() => {
            let animate = animate && !theme.reduce_motion();
            balance_card(report, status, now, animate, action, theme)
        }
        _ => {
            return quota_provider_card(app, report, theme, hidden, action);
        }
    };
    div()
        .w_full()
        .debug_selector(move || selector.clone())
        .child(card)
        .into_any_element()
}

/// Ticks around the dial.
const GAUGE_TICKS: usize = 30;
/// The dial's box, and the arc it sweeps: 270°, open at the bottom.
const GAUGE_BOX: f32 = 60.;
const GAUGE_SWEEP: f32 = 1.5 * std::f32::consts::PI;
/// Cells in a window's bar.
const BAR_CELLS: usize = 24;
const BAR_H: f32 = 8.;
/// The narrowest a bar cell may get before the bar uses fewer cells.
const BAR_MIN_CELL: f32 = 5.;

/// A provider's card in the Providers tab: its session window on a dial, and
/// every metered window — the session first, then the longer ones — as cell
/// bars with today's norm marked, and how its use
/// stands against that norm. With `animate`, dial and bars fill on one clock
/// when the card appears (`chart::DRAW`); without it (Reduce Motion, or a
/// surface opened often) they paint full at once.
fn limit_card(
    report: &QuotaReport,
    windows: CardWindows<'_>,
    status: menubar::ProviderStatus,
    now: i64,
    animate: bool,
    action: Option<AnyElement>,
    theme: Theme,
) -> AnyElement {
    let reveal = Rc::new(Cell::new(if animate { 0. } else { 1. }));
    let gauge_used = windows.gauge.fraction().unwrap_or(0.).clamp(0., 1.);

    let percent = div()
        .absolute()
        .inset_0()
        .flex()
        .items_center()
        .justify_center()
        .child(
            div()
                .flex()
                .items_end()
                .child(
                    div()
                        .font(num_font())
                        .text_size(TextSize::Large.px(&theme))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.text_primary)
                        .child(format!("{}", (gauge_used * 100.).round() as u8)),
                )
                .child(
                    div()
                        .pb(px(2.))
                        .text_size(TextSize::XSmall.px(&theme))
                        .text_color(theme.text_secondary)
                        .child("%"),
                ),
        );
    let dial = div()
        .relative()
        .flex_none()
        .size(px(GAUGE_BOX))
        .child(gauge_canvas(
            vec![(gauge_used, quota_tint(gauge_used, theme))],
            quota_tint(gauge_used, theme).opacity(0.2),
            reveal.clone(),
        ))
        .child(percent);

    let mut name_row = div()
        .flex()
        .items_center()
        .gap(DynamicSpacing::Base06.px(&theme))
        .child(
            div()
                .flex_none()
                .size(px(20.))
                .rounded(Radius::Medium.px(&theme))
                .bg(theme.hairline())
                .flex()
                .items_center()
                .justify_center()
                .child(icon_dyn(
                    crate::model_selector::provider_icon(&report.provider),
                    IconSize::XSmall.px(&theme),
                    provider_mark_color(&report.provider, &theme, theme.text_muted),
                )),
        )
        .child(
            // Wraps rather than truncates: a long account name ("ChatGPT
            // (Codex) · Work") stays whole beside a badge and a toggle.
            div()
                .flex_1()
                .min_w_0()
                .text_size(TextSize::Default.px(&theme))
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme.text_primary)
                .child(crate::providers::provider_display_name(&report.provider)),
        );
    // Only a state worth noticing gets a badge; a calm card stays quiet.
    if status != menubar::ProviderStatus::Ok {
        name_row = name_row.child(status_badge(status, theme));
    }
    name_row = name_row.children(action);

    let mut session = window_name(windows.gauge);
    if let Some(resets_at) = windows.gauge.resets_at {
        session = format!("{session} · {}", quota_reset_hint(resets_at, now));
    }
    let mut column = div()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .gap(DynamicSpacing::Base02.px(&theme))
        .child(name_row)
        .child(
            div()
                .text_size(TextSize::Small.px(&theme))
                .text_color(theme.text_secondary)
                .child(session),
        );

    // The dial's window gets a bar too, first, so the session and the
    // longer limits read on one scale and can be compared at a glance.
    for window in std::iter::once(&windows.gauge).chain(&windows.bars) {
        let used = window.fraction().unwrap_or(0.).clamp(0., 1.);
        column = column.child(
            div()
                .flex()
                .items_center()
                .gap(DynamicSpacing::Base08.px(&theme))
                .child(
                    div()
                        .flex_none()
                        .w(px(60.))
                        .text_size(TextSize::XSmall.px(&theme))
                        .text_color(theme.text_secondary)
                        .child(window_name(window)),
                )
                .child(cell_bar(
                    used,
                    menubar::norm(window, now),
                    quota_tint(used, theme),
                    reveal.clone(),
                    theme,
                ))
                .child(
                    div()
                        .flex_none()
                        .w(px(34.))
                        .flex()
                        .justify_end()
                        .font(num_font())
                        .text_size(TextSize::Small.px(&theme))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme.text_primary)
                        .child(format!("{}%", (used * 100.).round() as u8)),
                ),
        );
    }

    // Today's norm for the longest window shown (the one the week's plan
    // hangs on), else the dial's own.
    let normed = windows.bars.first().copied().unwrap_or(windows.gauge);
    if let (Some(norm), Some(used)) = (menubar::norm(normed, now), normed.fraction()) {
        column = column.child(norm_line(norm, used, theme));
    }

    for balance in &report.balances {
        let value = if balance.currency.is_empty() {
            quota_amount(balance.amount)
        } else {
            format!("{} {}", quota_amount(balance.amount), balance.currency)
        };
        column = column.child(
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
                        .text_color(theme.text_secondary)
                        .child(balance.label.clone()),
                )
                .child(
                    div()
                        .flex_none()
                        .font(num_font())
                        .text_color(theme.text_primary)
                        .child(value),
                ),
        );
    }
    if let Some(fetched) = crate::quota::stale_since(report, now) {
        column = column.child(
            div()
                .text_size(TextSize::XSmall.px(&theme))
                .text_color(theme.text_muted)
                .child(tr!("session.quota_as_of", time = format_epoch_ms(fetched))),
        );
    }

    let card = div()
        .w_full()
        .rounded(panel::RADIUS.px(&theme))
        .border_1()
        .border_color(theme.hairline())
        .bg(theme.overlay)
        .p(DynamicSpacing::Base12.px(&theme))
        .flex()
        .items_center()
        .gap(DynamicSpacing::Base08.px(&theme))
        .child(dial)
        .child(column);
    if !animate {
        return card.into_any_element();
    }
    card.with_animation(
        ElementId::Name(format!("menubar-card-{}", report.provider).into()),
        Animation::new(chart::DRAW).with_easing(chart::ease()),
        move |card, progress| {
            reveal.set(progress);
            card
        },
    )
    .into_any_element()
}

/// A balance-only provider's card in the Providers tab (credits, a wallet),
/// laid out like [`limit_card`]: the headline balance in the dial, its ring
/// split by what the balance is made of (each part's share, in its own ink),
/// and each part as a cell bar of that share with its amount. Nothing here
/// is a limit, so nothing is drawn as one — the shares are real fractions of
/// the headline (`menubar::balance_parts`).
fn balance_card(
    report: &QuotaReport,
    status: menubar::ProviderStatus,
    now: i64,
    animate: bool,
    action: Option<AnyElement>,
    theme: Theme,
) -> AnyElement {
    let Some(balances) = menubar::balance_parts(report) else {
        return div().into_any_element();
    };
    let reveal = Rc::new(Cell::new(if animate { 0. } else { 1. }));
    // Categorical, not status: the parts are kinds of money, not states.
    let palette = [
        theme.accent,
        theme.text_secondary,
        theme.accent.opacity(0.5),
        theme.text_muted,
    ];
    // Inks go by size, not by order: the largest part takes the accent, so
    // the ring's colour is the money that is actually there.
    let mut by_share: Vec<usize> = (0..balances.parts.len()).collect();
    by_share.sort_by(|a, b| balances.parts[*b].1.total_cmp(&balances.parts[*a].1));
    let ink = |ix: usize| {
        let rank = by_share.iter().position(|part| *part == ix).unwrap_or(ix);
        palette[rank % palette.len()]
    };

    let head = balances.head;
    // The ring leaves about four characters of room: large amounts are
    // abbreviated (`1.2K`) and the caption carries the exact one; the size
    // steps down with length so even `999.99` stays clear of the ticks.
    let (figure, abbreviated) = menubar::dial_amount(head.amount);
    let figure_size = match figure.chars().count() {
        0..=4 => TextSize::Small,
        _ => TextSize::XSmall,
    };
    let center = div()
        .absolute()
        .inset_0()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(px(2.))
        .child(
            div()
                .font(num_font())
                .line_height(px(13.))
                .text_size(figure_size.px(&theme))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme.text_primary)
                .child(figure),
        )
        .children((!head.currency.is_empty()).then(|| {
            // Bespoke: a unit under the dial's figure sits a step below the
            // text scale, at the 10px the usage charts label their axes in.
            div()
                .line_height(px(10.))
                .text_size(theme.ui_px(10.))
                .text_color(theme.text_secondary)
                .child(head.currency.clone())
        }));
    let segments: Vec<(f32, Hsla)> = balances
        .parts
        .iter()
        .enumerate()
        .map(|(ix, (_, share))| (*share, ink(ix)))
        .collect();
    let dial = div()
        .relative()
        .flex_none()
        .size(px(GAUGE_BOX))
        .child(gauge_canvas(
            segments,
            theme.text_muted.opacity(0.2),
            reveal.clone(),
        ))
        .child(center);

    let mut name_row = div()
        .flex()
        .items_center()
        .gap(DynamicSpacing::Base06.px(&theme))
        .child(
            div()
                .flex_none()
                .size(px(20.))
                .rounded(Radius::Medium.px(&theme))
                .bg(theme.hairline())
                .flex()
                .items_center()
                .justify_center()
                .child(icon_dyn(
                    crate::model_selector::provider_icon(&report.provider),
                    IconSize::XSmall.px(&theme),
                    provider_mark_color(&report.provider, &theme, theme.text_muted),
                )),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_size(TextSize::Default.px(&theme))
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme.text_primary)
                .child(crate::providers::provider_display_name(&report.provider)),
        );
    if status != menubar::ProviderStatus::Ok {
        name_row = name_row.child(status_badge(status, theme));
    }
    name_row = name_row.children(action);

    let mut column = div()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .gap(DynamicSpacing::Base02.px(&theme))
        .child(name_row)
        .child(
            div()
                .text_size(TextSize::Small.px(&theme))
                .text_color(theme.text_secondary)
                .child(if abbreviated {
                    let exact = if head.currency.is_empty() {
                        quota_amount(head.amount)
                    } else {
                        format!("{} {}", quota_amount(head.amount), head.currency)
                    };
                    format!("{} · {} · {exact}", tr!("menubar.balance"), head.label)
                } else {
                    format!("{} · {}", tr!("menubar.balance"), head.label)
                }),
        );
    for (ix, (part, share)) in balances.parts.iter().enumerate() {
        column = column.child(
            div()
                .flex()
                .items_center()
                .gap(DynamicSpacing::Base08.px(&theme))
                .child(
                    div()
                        .flex_none()
                        .w(px(60.))
                        .text_size(TextSize::XSmall.px(&theme))
                        .text_color(theme.text_secondary)
                        .child(part.label.clone()),
                )
                .child(cell_bar(*share, None, ink(ix), reveal.clone(), theme))
                .child(
                    // The amount, not a percent: the currency is in the dial.
                    div()
                        .flex_none()
                        .min_w(px(34.))
                        .flex()
                        .justify_end()
                        .font(num_font())
                        .text_size(TextSize::Small.px(&theme))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme.text_primary)
                        .child(quota_amount(part.amount)),
                ),
        );
    }
    if let Some(fetched) = crate::quota::stale_since(report, now) {
        column = column.child(
            div()
                .text_size(TextSize::XSmall.px(&theme))
                .text_color(theme.text_muted)
                .child(tr!("session.quota_as_of", time = format_epoch_ms(fetched))),
        );
    }

    let card = div()
        .w_full()
        .rounded(panel::RADIUS.px(&theme))
        .border_1()
        .border_color(theme.hairline())
        .bg(theme.overlay)
        .p(DynamicSpacing::Base12.px(&theme))
        .flex()
        .items_center()
        .gap(DynamicSpacing::Base08.px(&theme))
        .child(dial)
        .child(column);
    if !animate {
        return card.into_any_element();
    }
    card.with_animation(
        ElementId::Name(format!("menubar-balance-{}", report.provider).into()),
        Animation::new(chart::DRAW).with_easing(chart::ease()),
        move |card, progress| {
            reveal.set(progress);
            card
        },
    )
    .into_any_element()
}

/// The dial: [`GAUGE_TICKS`] radial ticks on a 270° arc. `segments` light
/// it from the start of the arc, each its share in its own ink, one after
/// another (a limit is one segment; a balance, one per part); the rest is
/// `track`. `reveal` (0–1) grows the lit arc.
fn gauge_canvas(
    segments: Vec<(f32, Hsla)>,
    track: Hsla,
    reveal: Rc<Cell<f32>>,
) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            let side = f32::from(bounds.size.width.min(bounds.size.height));
            let (cx, cy) = (
                f32::from(bounds.origin.x) + f32::from(bounds.size.width) / 2.,
                f32::from(bounds.origin.y) + f32::from(bounds.size.height) / 2.,
            );
            let outer = side / 2. - 2.;
            let inner = outer - side * 0.14;
            // Where each segment's ticks end, from the running share.
            let progress = reveal.get();
            let mut running = 0.;
            let ends: Vec<(usize, Hsla)> = segments
                .iter()
                .map(|(share, ink)| {
                    running = (running + share).min(1.);
                    (lit_cells(running, GAUGE_TICKS, progress), *ink)
                })
                .collect();
            for tick in 0..GAUGE_TICKS {
                // Clockwise from 7:30 to 4:30, measured from 12 o'clock.
                let angle =
                    -GAUGE_SWEEP / 2. + GAUGE_SWEEP * tick as f32 / (GAUGE_TICKS - 1) as f32;
                let (sin, cos) = angle.sin_cos();
                let mut path = PathBuilder::stroke(px(3.));
                path.move_to(point(px(cx + inner * sin), px(cy - inner * cos)));
                path.line_to(point(px(cx + outer * sin), px(cy - outer * cos)));
                let color = ends
                    .iter()
                    .find(|(end, _)| tick < *end)
                    .map_or(track, |(_, ink)| *ink);
                if let Ok(path) = path.build() {
                    window.paint_path(path, color);
                }
            }
        },
    )
    .absolute()
    .inset_0()
}

/// A window as [`BAR_CELLS`] cells, the used share lit, with today's norm as
/// a bright tick when the window states its length.
fn cell_bar(
    used: f32,
    norm: Option<f32>,
    ink: Hsla,
    reveal: Rc<Cell<f32>>,
    theme: Theme,
) -> impl IntoElement {
    let marker = theme.text_primary;
    canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            let width = f32::from(bounds.size.width);
            let (x0, y0) = (f32::from(bounds.origin.x), f32::from(bounds.origin.y));
            let gap = 2.;
            // As many cells as stay legible (at least BAR_MIN_CELL wide), up
            // to BAR_CELLS: a narrow bar keeps its segments instead of
            // squeezing 24 of them into slivers.
            let cells =
                (((width + gap) / (BAR_MIN_CELL + gap)).floor() as usize).clamp(6, BAR_CELLS);
            let cell = (width - gap * (cells - 1) as f32) / cells as f32;
            if cell <= 0. {
                return;
            }
            let lit = lit_cells(used, cells, reveal.get());
            for ix in 0..cells {
                let x = x0 + ix as f32 * (cell + gap);
                let color = if ix < lit { ink } else { ink.opacity(0.18) };
                window.paint_quad(
                    fill(
                        Bounds::new(point(px(x), px(y0 + 2.)), size(px(cell), px(BAR_H))),
                        color,
                    )
                    .corner_radii(px(1.5)),
                );
            }
            if let Some(norm) = norm {
                let x = x0 + (width * norm.clamp(0., 1.) - 1.).max(0.);
                window.paint_quad(
                    fill(
                        Bounds::new(point(px(x), px(y0)), size(px(2.), px(BAR_H + 4.))),
                        marker,
                    )
                    .corner_radii(px(1.)),
                );
            }
        },
    )
    .flex_1()
    .min_w_0()
    .h(px(BAR_H + 4.))
}

/// "● Today's norm: 86% · 45% to spare", the dot and the verdict in warning
/// ink when use runs over the norm.
fn norm_line(norm: f32, used: f32, theme: Theme) -> AnyElement {
    let (verdict, ink) = match menubar::norm_delta(used, norm) {
        NormDelta::Spare(points) => (
            tr!("menubar.norm_spare", points = points),
            theme.text_primary,
        ),
        NormDelta::Over(points) => (tr!("menubar.norm_over", points = points), theme.warning),
        NormDelta::OnNorm => (tr!("menubar.norm_on"), theme.text_primary),
    };
    // The dot stands for the norm tick, so it takes the tick's ink — until
    // use runs over the norm, when it turns to the verdict's warning.
    let dot = if matches!(menubar::norm_delta(used, norm), NormDelta::Over(_)) {
        theme.warning
    } else {
        theme.text_primary
    };
    // Wraps rather than truncates: the verdict is the point of the line, and
    // a long translation should move to the next line, not lose its end.
    div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap_x(px(5.))
        .gap_y(px(2.))
        .text_size(TextSize::XSmall.px(&theme))
        .child(div().flex_none().size(px(6.)).rounded_full().bg(dot))
        .child(
            div()
                .flex_none()
                .text_color(theme.text_secondary)
                .child(tr!("menubar.norm", percent = (norm * 100.).round() as u8)),
        )
        .child(div().flex_none().text_color(theme.text_muted).child("·"))
        .child(
            div()
                .flex_none()
                .font_weight(FontWeight::MEDIUM)
                .text_color(ink)
                .child(verdict),
        )
        .into_any_element()
}

/// The provider's state as a capsule.
fn status_badge(status: menubar::ProviderStatus, theme: Theme) -> AnyElement {
    use menubar::ProviderStatus;
    let (label, ink) = match status {
        ProviderStatus::Ok => (tr!("menubar.status_ok"), theme.success),
        ProviderStatus::Low => (tr!("menubar.status_low"), theme.warning),
        ProviderStatus::Limit => (tr!("menubar.status_limit"), theme.error),
        ProviderStatus::Error => (tr!("menubar.status_error"), theme.error),
    };
    Badge::new(label, ink, BadgeFill::Solid(ink.opacity(0.12)))
        .render(&theme)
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
