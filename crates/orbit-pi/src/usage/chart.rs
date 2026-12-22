//! The usage timeline.
//!
//! The plot is drawn with GPUI's own `canvas`: a dashed grid, a filled area and
//! a smooth stroke, in the app's palette. Orbit keeps the parts a general
//! chart library cannot know: the compact y-axis figures, the hover marker and
//! the readout card — the page's own interaction, in the page's own type
//! (§18/§56).
//!
//! Restraint is the point (§17): one highlighted slice, not a stacked rainbow.
//! Totals and previous periods use quiet ink. A model slice takes its shared
//! categorical data color; provider and workspace slices keep the app accent.
//! Model identity colors are data, not extra chrome accents.

use std::{cell::Cell, rc::Rc};

use gpui::{
    canvas, div, fill, linear_color_stop, linear_gradient, point, prelude::*, px, relative, size,
    Animation, AnimationExt, AnyElement, App, Bounds, ContentMask, Corners, ElementId, FontWeight,
    Hsla, IntoElement, MouseButton, PathBuilder, SharedString, Window,
};

use super::aggregate::{ChartMetric, ChartStyle, LatencyMetric, TimeSeries};
use super::format;
use crate::theme::tokens::{chart, DynamicSpacing, StyledExt, TextSize};
use crate::theme::Theme;

const PLOT_H: f32 = 168.;
const Y_AXIS_W: f32 = 56.;
const TOOLTIP_W: f32 = 208.;
/// The strip below the plot reserved for the x-axis labels.
const AXIS_GAP: f32 = 18.;
/// Most x-axis labels before they start colliding.
const MAX_X_LABELS: usize = 8;
/// Approximate width of one x-axis label, used to center it on its bucket.
const X_LABEL_W: f32 = 64.;

/// The page's hover callback: the bucket under the pointer, or nothing.
type HoverFn = Rc<dyn Fn(Option<usize>, &mut Window, &mut App)>;
/// The page's select callback: the bucket that was clicked (§9).
type SelectFn = Rc<dyn Fn(usize, &mut Window, &mut App)>;

/// Idle buckets count as zero, but cannot establish pricing on their own.
fn bucket_cost(totals: &super::aggregate::Totals) -> Option<f64> {
    if totals.requests == 0 {
        Some(0.)
    } else {
        (totals.priced_requests > 0 && totals.cost_usd.is_finite()).then_some(totals.cost_usd)
    }
}

pub(super) fn cost_average(series: &TimeSeries) -> Option<f64> {
    let mut sum = 0.;
    let mut count = 0;
    let mut priced = false;
    for point in &series.points {
        if let Some(cost) = bucket_cost(&point.totals) {
            priced |= point.totals.priced_requests > 0;
            sum += cost;
            count += 1;
        }
    }
    priced.then(|| sum / count as f64)
}

/// The plotted value of one bucket. Latency is the only metric whose register
/// is user-switchable (§20); everything else reads straight off the totals.
pub fn point_value(
    metric: ChartMetric,
    latency_metric: LatencyMetric,
    point: &super::aggregate::SeriesPoint,
) -> f64 {
    if metric == ChartMetric::Cost {
        // format::cost renders a missing measurement as a dash, including
        // in the slice and previous-period rows.
        bucket_cost(&point.totals).unwrap_or(f64::NAN)
    } else if metric == ChartMetric::Latency {
        latency_metric
            .value(&point.latency)
            .or_else(|| point.totals.avg_duration_ms())
            .unwrap_or(0.0)
    } else {
        metric.value(&point.totals)
    }
}

/// Round a maximum up to a friendly axis top (1/2/2.5/5 × 10ⁿ).
fn nice_max(max: f64) -> f64 {
    if !max.is_finite() || max <= 0.0 {
        return 1.0;
    }
    let exponent = max.log10().floor();
    let base = 10f64.powf(exponent);
    let normalized = max / base;
    let step = if normalized <= 1.0 {
        1.0
    } else if normalized <= 2.0 {
        2.0
    } else if normalized <= 2.5 {
        2.5
    } else if normalized <= 5.0 {
        5.0
    } else {
        10.0
    };
    step * base
}

/// Axis label for a value in this metric's units.
fn axis_label(value: f64, metric: ChartMetric) -> String {
    match metric {
        ChartMetric::Cost => format::cost(value),
        ChartMetric::Latency => format::duration_ms(value),
        _ => format::compact(value.max(0.0) as u64),
    }
}

/// One slice drawn against the total: its series on the same buckets, and
/// the name the readout gives it.
pub struct ChartHighlight<'a> {
    pub series: &'a TimeSeries,
    pub label: String,
    pub color: Hsla,
}

/// A bucket's plotted values, with a missing or negative measure drawn at 0.
fn plotted(series: &TimeSeries, metric: ChartMetric, latency_metric: LatencyMetric) -> Vec<f64> {
    series
        .points
        .iter()
        .map(|point| {
            let value = point_value(metric, latency_metric, point);
            if value.is_finite() {
                value.max(0.0)
            } else {
                0.0
            }
        })
        .collect()
}

/// The timeline chart for one metric.
///
/// `on_hover` reports the bucket under the pointer (or nothing when the
/// pointer leaves the plot), so the page keeps the readout in its own state
/// and the marker and card always agree. With a `highlight`, the total is
/// drawn in quiet ink and the slice in its identity color on top of it.
#[allow(clippy::too_many_arguments)]
pub fn timeline(
    id: &'static str,
    series: &TimeSeries,
    highlight: Option<ChartHighlight<'_>>,
    previous: Option<&TimeSeries>,
    style: ChartStyle,
    metric: ChartMetric,
    latency_metric: LatencyMetric,
    hover: Option<usize>,
    selected: Option<usize>,
    theme: Theme,
    reduced_motion: bool,
    on_hover: impl Fn(Option<usize>, &mut Window, &mut App) + 'static,
    on_select: impl Fn(usize, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let values = plotted(series, metric, latency_metric);
    // The slice must sit on the total's buckets; anything else is stale.
    let highlight = highlight.filter(|slice| slice.series.points.len() == values.len());
    let overlay: Option<Vec<f64>> = highlight
        .as_ref()
        .map(|slice| plotted(slice.series, metric, latency_metric));
    // The previous window on the same bucket positions, as a dashed line.
    let previous = previous.filter(|earlier| earlier.points.len() == values.len());
    let spend = metric == ChartMetric::Cost && style == ChartStyle::Bars;
    let earlier: Option<Vec<f64>> = previous.map(|earlier| {
        if spend {
            // Keep gaps in the comparison stroke instead of dipping to zero.
            earlier
                .points
                .iter()
                .map(|point| point_value(metric, latency_metric, point))
                .collect()
        } else {
            plotted(earlier, metric, latency_metric)
        }
    });
    // The percentile envelope describes the total; with a slice on top it
    // would read as the slice's, so it steps aside.
    let band: Vec<Option<(f64, f64)>> = series
        .points
        .iter()
        .map(|point| {
            let latency = &point.latency;
            (overlay.is_none() && metric == ChartMetric::Latency && latency.has_percentiles())
                .then_some((latency.p50_ms as f64, latency.p95_ms as f64))
        })
        .collect();
    let max = nice_max(
        values
            .iter()
            .copied()
            .chain(overlay.iter().flatten().copied())
            .chain(earlier.iter().flatten().copied())
            .chain(band.iter().flatten().map(|(_, upper)| *upper))
            .fold(0.0, f64::max),
    );
    // Bars carry no envelope: a band laid over columns reads as noise.
    let show_band = style == ChartStyle::Area
        && band.windows(2).any(|pair| pair.iter().all(Option::is_some));
    let hover = hover.filter(|ix| *ix < values.len());
    let selected = selected.filter(|ix| *ix < values.len());
    let count = values.len();
    let accent = highlight.as_ref().map_or(
        // Money keeps the accent where a palette has a hue for it. The Orbit
        // pair's bars are neutral: only a named series has a color.
        if spend && !theme.has_ink_states() {
            theme.accent
        } else {
            theme.text_secondary
        },
        |slice| slice.color,
    );

    // X labels: one every `tick_margin` buckets, so names never collide.
    let tick_margin = if count <= MAX_X_LABELS {
        1
    } else {
        count.div_ceil(MAX_X_LABELS)
    };

    // Y axis: five figures, each centered on the grid line it names, in the
    // same 10px register as the x labels.
    let plot_h = PLOT_H - AXIS_GAP;
    let line_h = theme.ui_px(10.) * 1.4;
    let axis = div()
        .relative()
        .w(px(Y_AXIS_W))
        .h(px(PLOT_H))
        .flex_none()
        .child(
            div()
                .absolute()
                .top_0()
                .left_0()
                .w_full()
                .h(px(plot_h))
                .text_size(TextSize::XSmall.px(&theme))
                .text_color(theme.text_muted)
                .children((0..=4).map(|step| {
                    // step 4 = the axis maximum (top line), 0 = the baseline.
                    // The plot's origin is its top edge, so the position is the
                    // complement of the value's fraction.
                    let fraction = 1.0 - step as f32 / 4.0;
                    div()
                        .absolute()
                        .top(relative(fraction))
                        .right(px(8.))
                        .mt(-(line_h / 2.0))
                        .child(axis_label(max * (step as f64 / 4.0), metric))
                        .into_any_element()
                })),
        );

    // Hover + click targets: one flexible cell per bucket. Exact hit-testing
    // with no pointer-to-data coordinate math, and cheap at ≤ 70 cells.
    let on_hover: HoverFn = Rc::new(on_hover);
    let on_select: SelectFn = Rc::new(on_select);
    let cells: Vec<AnyElement> = (0..count)
        .map(|ix| {
            let on_hover = on_hover.clone();
            let on_select = on_select.clone();
            div()
                .id(ElementId::NamedInteger(
                    "usage-chart-cell".into(),
                    ix as u64,
                ))
                .flex_1()
                .h_full()
                .on_hover(move |entered, window, cx| {
                    if *entered {
                        on_hover(Some(ix), window, cx);
                    }
                })
                // A click selects this bucket as the page's time scope (§9).
                .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                    on_select(ix, window, cx);
                })
                .into_any_element()
        })
        .collect();
    let clear_hover = on_hover.clone();

    // The readout sits inside the plot so it can never escape the page, and
    // flips side with the bucket so it never covers the marker.
    let tooltip = hover.map(|ix| {
        readout(
            series,
            highlight.as_ref(),
            previous,
            metric,
            latency_metric,
            ix,
            theme,
            count,
        )
    });
    // The marker rides the line the eye is following: the slice when there is
    // one, the total otherwise.
    let marked = overlay.clone().unwrap_or_else(|| values.clone());

    let plot = div()
        .relative()
        .flex_1()
        .min_w_0()
        .h(px(PLOT_H))
        // The plot itself: grid, area and stroke, painted by the canvas.
        .child(div().absolute().inset_0().child(plot_canvas(
            values.clone(),
            overlay,
            earlier,
            band,
            max,
            style,
            // A bar lights up under the pointer (or while it is the selected
            // scope) instead of carrying a marker dot.
            hover.or(selected),
            if spend { cost_average(series) } else { None },
            if theme.has_ink_states() {
                theme.text_primary
            } else {
                theme.accent_text
            },
            accent,
            theme.text_muted,
            theme.hairline(),
            reduced_motion,
        )))
        // The x labels, in the axis strip below the plot.
        .child(x_axis_labels(series, count, tick_margin, theme))
        // A selected bucket keeps a visible band so the active time scope is
        // obvious even after the pointer leaves (§73).
        .children(selected.map(|ix| selection_band(ix, count, accent)))
        // The page owns the pointer: one invisible cell per bucket, plus a
        // guide line and a marker drawn over the plot.
        .children(
            hover
                .filter(|_| style == ChartStyle::Area)
                .map(|ix| marker(ix, count, marked[ix], max, accent, theme)),
        )
        .child(
            div()
                .id(SharedString::new_static("usage-chart-overlay"))
                .absolute()
                .inset_0()
                .flex()
                .on_hover(move |entered, window, cx| {
                    if !*entered {
                        clear_hover(None, window, cx);
                    }
                })
                .children(cells),
        )
        .children(tooltip);

    div()
        .id(id)
        .w_full()
        .flex()
        .flex_col()
        .child(div().w_full().flex().items_start().child(axis).child(plot))
        .when(show_band, |chart| {
            chart.child(
                div()
                    .pl(px(Y_AXIS_W))
                    .text_size(TextSize::XSmall.px(&theme))
                    .text_color(theme.text_muted)
                    .child("P50–P95"),
            )
        })
}

/// The plot's geometry, painted directly: a dashed grid, the baseline, the
/// filled area under the series, then the series line on top. With an
/// `overlay` the total is painted in `ink` and the overlay in its series color
/// over it, on the same curve recipe.
///
/// Points sit at their bucket's center, so the marker and the selection band —
/// both positioned from the same fractions — land on the line (§73).
#[allow(clippy::too_many_arguments)]
fn plot_canvas(
    values: Vec<f64>,
    overlay: Option<Vec<f64>>,
    earlier: Option<Vec<f64>>,
    band: Vec<Option<(f64, f64)>>,
    max: f64,
    style: ChartStyle,
    emphasis: Option<usize>,
    average: Option<f64>,
    peak_color: Hsla,
    accent: Hsla,
    ink: Hsla,
    grid: Hsla,
    reduced_motion: bool,
) -> AnyElement {
    let reveal = Rc::new(Cell::new(1.0_f32));
    let paint_reveal = reveal.clone();
    let canvas = canvas(
        |_, _, _| (),
        move |bounds: Bounds<gpui::Pixels>, _, window, _| {
            let width = f32::from(bounds.size.width);
            let plot_h = f32::from(bounds.size.height) - AXIS_GAP;
            if width <= 0. || plot_h <= 0. {
                return;
            }

            let at = |x: f32, y: f32| point(bounds.origin.x + px(x), bounds.origin.y + px(y));

            // Dashed grid at the quarter lines, solid baseline at the foot.
            let dash: f32 = 4.;
            let gap: f32 = 2.;
            for step in 0..4 {
                let y = plot_h * step as f32 / 4.0;
                let mut x = 0.;
                while x < width {
                    let w = dash.min(width - x);
                    window.paint_quad(fill(Bounds::new(at(x, y), size(px(w), px(1.))), grid));
                    x += dash + gap;
                }
            }
            window.paint_quad(fill(
                Bounds::new(at(0., plot_h), size(px(width), px(1.))),
                grid,
            ));

            if values.is_empty() {
                return;
            }
            let n = values.len();
            let x_at = |i: usize| (i as f32 + 0.5) / n as f32 * width;
            let y_at = |v: f64| plot_h * (1.0 - (v / max.max(f64::EPSILON)).clamp(0.0, 1.0) as f32);

            // Both paths use the same shape, so the fill and stroke meet exactly.
            // Horizontal control tangents keep each segment within its endpoints,
            // including at peaks and valleys, without inventing extra extrema.
            let trace = |path: &mut PathBuilder, values: &[f64]| {
                for i in 0..n {
                    if !values[i].is_finite() {
                        continue;
                    }
                    if i == 0 || !values[i - 1].is_finite() {
                        path.move_to(at(x_at(i), y_at(values[i])));
                        continue;
                    }
                    let x0 = x_at(i - 1);
                    let x1 = x_at(i);
                    let (a, b) = curve_controls(x0, y_at(values[i - 1]), x1, y_at(values[i]));
                    path.cubic_bezier_to(at(x1, y_at(values[i])), at(a.0, a.1), at(b.0, b.1));
                }
            };
            let shapes = |values: &[f64]| {
                let mut area = PathBuilder::fill();
                trace(&mut area, values);
                area.line_to(at(x_at(n - 1), plot_h));
                area.line_to(at(x_at(0), plot_h));
                area.close();
                let mut line = PathBuilder::stroke(px(1.5));
                trace(&mut line, values);
                (area, line)
            };
            let (area, line) = shapes(&values);
            // The previous window: a dashed stroke and no fill, so it reads as
            // a reference line behind the data, told apart by shape not hue.
            let earlier_line =
                earlier
                    .as_deref()
                    .filter(|earlier| earlier.len() == n)
                    .map(|earlier| {
                        let mut path = PathBuilder::stroke(px(1.25)).dash_array(&[px(4.), px(3.)]);
                        trace(&mut path, earlier);
                        path
                    });
            let overlay_shapes = overlay
                .as_deref()
                .filter(|overlay| overlay.len() == n)
                .map(shapes);
            // Without a slice, `accent` is neutral series ink. With a slice,
            // the total steps back and `accent` carries the slice's color.
            let base = if overlay_shapes.is_some() {
                ink
            } else {
                accent
            };
            let mask = ContentMask {
                bounds: Bounds::new(
                    bounds.origin,
                    size(px(width * paint_reveal.get()), px(plot_h + 2.)),
                ),
            };
            window.with_content_mask(Some(mask), |window| {
                if style == ChartStyle::Bars {
                    // Bars: the neutral total, the colored slice from the
                    // same baseline inside it, and
                    // the bucket under the pointer at full strength. The
                    // previous window stays a dashed line over the bars.
                    let slot = width / n as f32;
                    let mut bars = bar_geometry(slot);
                    let peak = if average.is_some() {
                        bars.radius = (bars.width / 2.).min(6.);
                        let highest = values.iter().copied().fold(0., f64::max);
                        values.iter().position(|v| *v == highest)
                    } else {
                        None
                    };
                    let has_overlay = overlay.as_ref().is_some_and(|o| o.len() == n);
                    for (i, value) in values.iter().enumerate() {
                        let lit = emphasis == Some(i);
                        let color = match (has_overlay, lit) {
                            (true, true) => ink.opacity(0.55),
                            (true, false) => ink.opacity(0.32),
                            (false, true) => accent,
                            (false, false) if peak == Some(i) => peak_color,
                            (false, false) if average.is_some() => accent.opacity(0.88),
                            (false, false) => accent.opacity(0.62),
                        };
                        paint_bar(window, at, x_at(i), bars, y_at(*value), plot_h, color);
                    }
                    if let Some(overlay) = overlay.as_deref().filter(|o| o.len() == n) {
                        for (i, value) in overlay.iter().enumerate() {
                            let color = if emphasis == Some(i) {
                                accent
                            } else {
                                accent.opacity(0.78)
                            };
                            paint_bar(window, at, x_at(i), bars, y_at(*value), plot_h, color);
                        }
                    }
                    if let Some(average) = average {
                        let mut rule = PathBuilder::stroke(px(1.)).dash_array(&[px(7.), px(4.)]);
                        rule.move_to(at(0., y_at(average)));
                        rule.line_to(at(width, y_at(average)));
                        if let Ok(path) = rule.build() {
                            window.paint_path(path, ink);
                        }
                    }
                    if let Some(Ok(path)) = earlier_line.map(|path| path.build()) {
                        window.paint_path(path, ink);
                    }
                    return;
                }
                if let Some(Ok(path)) = earlier_line.map(|path| path.build()) {
                    window.paint_path(path, ink);
                }
                if let Ok(path) = area.build() {
                    window.paint_path(
                        path,
                        linear_gradient(
                            180.,
                            linear_color_stop(base.opacity(0.22), 0.),
                            linear_color_stop(base.opacity(0.02), 1.),
                        ),
                    );
                }
                // Break the envelope wherever a bucket lacks enough samples;
                // connecting across such gaps would imply unmeasured percentiles.
                for range in band_runs(&band) {
                    let mut envelope = PathBuilder::fill();
                    let mut upper = PathBuilder::stroke(px(1.)).dash_array(&[px(4.), px(3.)]);
                    let mut lower = PathBuilder::stroke(px(1.)).dash_array(&[px(4.), px(3.)]);
                    let first = range.start;
                    let (lo, hi) = band[first].expect("band run contains only measurements");
                    envelope.move_to(at(x_at(first), y_at(hi)));
                    upper.move_to(at(x_at(first), y_at(hi)));
                    lower.move_to(at(x_at(first), y_at(lo)));
                    for i in first + 1..range.end {
                        let (prev_lo, prev_hi) = band[i - 1].expect("valid band run");
                        let (lo, hi) = band[i].expect("valid band run");
                        let x0 = x_at(i - 1);
                        let x1 = x_at(i);
                        for (path, from, to) in [
                            (&mut envelope, prev_hi, hi),
                            (&mut upper, prev_hi, hi),
                            (&mut lower, prev_lo, lo),
                        ] {
                            let (a, b) = curve_controls(x0, y_at(from), x1, y_at(to));
                            path.cubic_bezier_to(at(x1, y_at(to)), at(a.0, a.1), at(b.0, b.1));
                        }
                    }
                    let last = range.end - 1;
                    envelope.line_to(at(x_at(last), y_at(band[last].expect("valid band run").0)));
                    for i in (first..last).rev() {
                        let from = band[i + 1].expect("valid band run").0;
                        let to = band[i].expect("valid band run").0;
                        let (a, b) = curve_controls(x_at(i + 1), y_at(from), x_at(i), y_at(to));
                        envelope.cubic_bezier_to(at(x_at(i), y_at(to)), at(a.0, a.1), at(b.0, b.1));
                    }
                    envelope.close();
                    if let Ok(path) = envelope.build() {
                        window.paint_path(
                            path,
                            linear_gradient(
                                180.,
                                linear_color_stop(accent.opacity(0.16), 0.),
                                linear_color_stop(accent.opacity(0.04), 1.),
                            ),
                        );
                    }
                    for boundary in [upper, lower] {
                        if let Ok(path) = boundary.build() {
                            window.paint_path(path, accent.opacity(0.55));
                        }
                    }
                }
                if let Ok(path) = line.build() {
                    window.paint_path(path, base);
                }
                if let Some((area, line)) = overlay_shapes {
                    if let Ok(path) = area.build() {
                        window.paint_path(
                            path,
                            linear_gradient(
                                180.,
                                linear_color_stop(accent.opacity(0.28), 0.),
                                linear_color_stop(accent.opacity(0.04), 1.),
                            ),
                        );
                    }
                    if let Ok(path) = line.build() {
                        window.paint_path(path, accent);
                    }
                }
            });
        },
    )
    .absolute()
    .inset_0();
    if reduced_motion {
        canvas.into_any_element()
    } else {
        canvas
            .with_animation(
                "usage-chart-reveal",
                Animation::new(chart::REVEAL).with_easing(chart::ease()),
                move |canvas, progress| {
                    reveal.set(progress);
                    canvas
                },
            )
            .into_any_element()
    }
}

// ── spotlight bars ─────────────────────────────────────────────────────────

/// Height of the spotlight's plot, axis strip included.
const SPOT_H: f32 = 196.;
/// Room above the tallest bar for its two-line value label.
const SPOT_LABEL_ROOM: f32 = 36.;
/// Width the value label is laid out in, centred on its bar.
const SPOT_LABEL_W: f32 = 112.;

/// What the spotlight's bar strip reads: one model's tokens per bucket.
pub struct SpotlightBars<'a> {
    pub id: &'static str,
    pub values: &'a [u64],
    /// Each bucket's short label, for the axis ends and the lit bar.
    pub labels: Vec<String>,
    pub peak: Option<usize>,
    pub hover: Option<usize>,
    pub color: Hsla,
    pub theme: Theme,
    pub reduced_motion: bool,
}

/// The spotlight's bars: no y axis and no grid, just a faint track behind each
/// bucket, the bars in the model's color, and one lit bar — under the pointer,
/// else the peak — at full strength with its figure above it. The axis names only
/// the first and last bucket. Restraint carries the read (§17).
pub fn spotlight_bars(
    spec: SpotlightBars<'_>,
    on_hover: impl Fn(Option<usize>, &mut Window, &mut App) + 'static,
) -> AnyElement {
    let SpotlightBars {
        id,
        values,
        labels,
        peak,
        hover,
        color,
        theme,
        reduced_motion,
    } = spec;
    let count = values.len();
    let hover = hover.filter(|ix| *ix < count);
    let lit = hover.or(peak.filter(|ix| *ix < count));
    let max = values.iter().copied().max().unwrap_or(0) as f64;
    let plotted: Vec<f64> = values.iter().map(|v| *v as f64).collect();

    let grow = Rc::new(Cell::new(1.0_f32));
    let paint_grow = grow.clone();
    let track = theme.text_muted.opacity(0.07);
    let ink = color.opacity(0.78);
    let accent = color;
    let bars = canvas(
        |_, _, _| (),
        move |bounds: Bounds<gpui::Pixels>, _, window, _| {
            let width = f32::from(bounds.size.width);
            let height = f32::from(bounds.size.height);
            if width <= 0. || height <= 0. || plotted.is_empty() {
                return;
            }
            let n = plotted.len();
            let at = |x: f32, y: f32| point(bounds.origin.x + px(x), bounds.origin.y + px(y));
            let slot = width / n as f32;
            let geometry = bar_geometry(slot);
            let progress = paint_grow.get();
            for (i, value) in plotted.iter().enumerate() {
                let center = (i as f32 + 0.5) * slot;
                // The track names the bucket even when it is empty.
                window.paint_quad(
                    fill(
                        Bounds::new(
                            at(center - geometry.width / 2.0, 0.),
                            size(px(geometry.width), px(height)),
                        ),
                        track,
                    )
                    .corner_radii(px(geometry.radius)),
                );
                let fraction = if max > 0.0 { (value / max) as f32 } else { 0.0 };
                let top = height * (1.0 - fraction * progress);
                let color = if lit == Some(i) { accent } else { ink };
                paint_bar(window, at, center, geometry, top, height, color);
            }
        },
    )
    .absolute()
    .inset_0();
    let bars = if reduced_motion {
        bars.into_any_element()
    } else {
        bars.with_animation(
            SharedString::from(format!("{id}-grow")),
            Animation::new(chart::REVEAL).with_easing(chart::ease()),
            move |bars, progress| {
                grow.set(progress);
                bars
            },
        )
        .into_any_element()
    };

    // The lit bar's figure, sitting on its top edge. Near either end of the
    // strip it anchors to the bar instead of centring, so it never clips.
    let label = lit.and_then(|ix| {
        let value = *values.get(ix)?;
        let fraction = (ix as f32 + 0.5) / count.max(1) as f32;
        let height = if max > 0.0 { value as f64 / max } else { 0.0 } as f32;
        let text = div()
            .flex()
            .flex_col()
            .gap(px(1.))
            .whitespace_nowrap()
            .children((hover == Some(ix)).then(|| {
                div()
                    .text_size(TextSize::XSmall.px(&theme))
                    .text_color(theme.text_muted)
                    .child(labels.get(ix).cloned().unwrap_or_default())
            }))
            .child(
                div()
                    .font(crate::ui::style::text::num_font())
                    .text_size(TextSize::Small.px(&theme))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(color)
                    .child(format::compact(value)),
            )
            .child(div().h(px(4.)));
        let placed = div().absolute().bottom(relative(height));
        let placed = if fraction < 0.15 {
            placed.left(relative(fraction)).ml(px(-6.)).items_start()
        } else if fraction > 0.85 {
            placed.right(relative(1.0 - fraction)).mr(px(-6.)).items_end()
        } else {
            placed
                .left(relative(fraction))
                .w(px(SPOT_LABEL_W))
                .ml(px(-(SPOT_LABEL_W / 2.)))
                .items_center()
        };
        Some(placed.flex().flex_col().child(text).into_any_element())
    });

    let on_hover: HoverFn = Rc::new(on_hover);
    let cells: Vec<AnyElement> = (0..count)
        .map(|ix| {
            let on_hover = on_hover.clone();
            div()
                .id(ElementId::NamedInteger(
                    SharedString::from(format!("{id}-cell")),
                    ix as u64,
                ))
                .flex_1()
                .h_full()
                .on_hover(move |entered, window, cx| {
                    if *entered {
                        on_hover(Some(ix), window, cx);
                    }
                })
                .into_any_element()
        })
        .collect();
    let clear = on_hover.clone();

    let axis_label = |text: Option<&String>| {
        div()
            .whitespace_nowrap()
            .child(text.cloned().unwrap_or_default())
    };
    let axis = div()
        .flex_none()
        .h(px(AXIS_GAP))
        .pt(px(4.))
        .flex()
        .justify_between()
        .text_size(TextSize::XSmall.px(&theme))
        .text_color(theme.text_muted)
        .child(axis_label(labels.first()))
        .when(count > 1, |axis| axis.child(axis_label(labels.last())));

    div()
        .id(id)
        .w_full()
        .h(px(SPOT_H))
        .flex()
        .flex_col()
        .child(
            div()
                .relative()
                .flex_1()
                .min_h_0()
                .pt(px(SPOT_LABEL_ROOM))
                .child(
                    div()
                        .relative()
                        .size_full()
                        .child(bars)
                        .children(label)
                        .child(
                            div()
                                .id(SharedString::from(format!("{id}-overlay")))
                                .absolute()
                                .inset_0()
                                .flex()
                                .on_hover(move |entered, window, cx| {
                                    if !*entered {
                                        clear(None, window, cx);
                                    }
                                })
                                .children(cells),
                        ),
                ),
        )
        .child(axis)
        .into_any_element()
}

/// Contiguous measured runs; a single bucket cannot form an envelope.
fn band_runs(band: &[Option<(f64, f64)>]) -> Vec<std::ops::Range<usize>> {
    let mut runs = Vec::new();
    let mut start = 0;
    while start < band.len() {
        if band[start].is_none() {
            start += 1;
            continue;
        }
        let mut end = start + 1;
        while end < band.len() && band[end].is_some() {
            end += 1;
        }
        if end - start >= 2 {
            runs.push(start..end);
        }
        start = end;
    }
    runs
}

/// A bar's width and the corner radius on its top edge, for one bucket's
/// `slot` of the plot. The gap scales with the slot, so a week reads as seven
/// solid columns and three months as a fine comb, never as touching bars.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) struct BarGeometry {
    pub width: f32,
    pub radius: f32,
}

pub(super) fn bar_geometry(slot: f32) -> BarGeometry {
    let slot = slot.max(0.0);
    let gap = (slot * 0.28).clamp(1.0, 14.0);
    let width = (slot - gap).clamp(1.0, BAR_MAX_W);
    BarGeometry {
        width,
        radius: (width / 2.0).min(3.0),
    }
}

/// Widest a bar gets, so a two-day range does not paint two slabs.
const BAR_MAX_W: f32 = 56.;

/// One bar centred on `center`, from the baseline up to `top`. A zero bar is
/// not painted: an empty bucket reads as a gap, not as a hairline of data.
fn paint_bar(
    window: &mut Window,
    at: impl Fn(f32, f32) -> gpui::Point<gpui::Pixels>,
    center: f32,
    bars: BarGeometry,
    top: f32,
    baseline: f32,
    color: Hsla,
) {
    let height = baseline - top;
    if height < 0.5 {
        return;
    }
    let radius = px(bars.radius.min(height));
    window.paint_quad(
        fill(
            Bounds::new(
                at(center - bars.width / 2.0, top),
                size(px(bars.width), px(height)),
            ),
            color,
        )
        .corner_radii(Corners {
            top_left: radius,
            top_right: radius,
            bottom_right: px(0.),
            bottom_left: px(0.),
        }),
    );
}

/// Cubic control points for a monotone segment between consecutive buckets.
pub(super) fn curve_controls(x0: f32, y0: f32, x1: f32, y1: f32) -> ((f32, f32), (f32, f32)) {
    let third = (x1 - x0) / 3.0;
    ((x0 + third, y0), (x1 - third, y1))
}

/// The x-axis labels, centered under their buckets. The first and last hug the
/// plot edges so they are never clipped by the column.
fn x_axis_labels(
    series: &TimeSeries,
    count: usize,
    tick_margin: usize,
    theme: Theme,
) -> AnyElement {
    let mut strip = div()
        .absolute()
        .bottom_0()
        .left_0()
        .w_full()
        .h(px(AXIS_GAP))
        .text_size(TextSize::XSmall.px(&theme))
        .text_color(theme.text_muted);
    for (i, point) in series.points.iter().enumerate() {
        if (i + 1) % tick_margin != 0 {
            continue;
        }
        let fraction = (i as f32 + 0.5) / count.max(1) as f32;
        let label = div()
            .absolute()
            .top(px(4.))
            .whitespace_nowrap()
            .child(point.label.clone());
        let label = if i == 0 {
            label.left_0()
        } else if i + 1 == count {
            label.right_0()
        } else {
            label
                .left(relative(fraction))
                .w(px(X_LABEL_W))
                .ml(px(-(X_LABEL_W / 2.)))
                .text_align(gpui::TextAlign::Center)
        };
        strip = strip.child(label);
    }
    strip.into_any_element()
}

/// The hover guide and marker: pure layout, so no canvas is needed.
///
/// The dot is placed by `bottom`, which resolves against the plot's height — a
/// percentage margin would resolve against the *width* and park the dot on the
/// baseline. Its ring is the page background, so the marker reads as a point on
/// the line rather than a blob over it.
fn marker(ix: usize, count: usize, value: f64, max: f64, color: Hsla, theme: Theme) -> AnyElement {
    let fraction = (ix as f32 + 0.5) / count.max(1) as f32;
    let value_fraction = (value / max.max(f64::EPSILON)).clamp(0.0, 1.0) as f32;
    div()
        .absolute()
        .top_0()
        .bottom(px(AXIS_GAP))
        .left(relative(fraction))
        .w(px(1.))
        .bg(color.opacity(0.35))
        .child(
            div()
                .absolute()
                .bottom(relative(value_fraction))
                .left(px(-3.5))
                .mt(DynamicSpacing::Base04.px(&theme))
                .size(px(7.))
                .rounded_full()
                .border_2()
                .border_color(theme.background)
                .bg(color),
        )
        .into_any_element()
}

/// The selected bucket's band: a restrained series-color wash behind the point.
fn selection_band(ix: usize, count: usize, color: Hsla) -> AnyElement {
    let fraction = (ix as f32 + 0.5) / count.max(1) as f32;
    div()
        .absolute()
        .top_0()
        .bottom(px(AXIS_GAP))
        .left(relative(fraction))
        .w(relative(1.0 / count.max(1) as f32))
        .ml(relative(-0.5 / count.max(1) as f32))
        .bg(color.opacity(0.10))
        .into_any_element()
}

/// The hover readout. Every row is a real measurement from the bucket; the
/// metric's own register decides which rows are worth showing.
#[allow(clippy::too_many_arguments)]
fn readout(
    series: &TimeSeries,
    highlight: Option<&ChartHighlight<'_>>,
    previous: Option<&TimeSeries>,
    metric: ChartMetric,
    latency_metric: LatencyMetric,
    ix: usize,
    theme: Theme,
    count: usize,
) -> AnyElement {
    let theme = theme.for_floating();
    let Some(bucket) = series.points.get(ix) else {
        return div().into_any_element();
    };
    // The slice's own figure leads, with its share of the bucket where the
    // measure adds up (latency is an average, so it has no share).
    let slice_rows: Vec<(String, String)> = highlight
        .and_then(|slice| {
            let point = slice.series.points.get(ix)?;
            let value = point_value(metric, latency_metric, point);
            let mut rows = vec![(clip_label(&slice.label), axis_label(value, metric))];
            let total = point_value(metric, latency_metric, bucket);
            if metric != ChartMetric::Latency && total > 0.0 && value.is_finite() {
                rows.push((tr!("usage.share_of_total"), format::share(value / total)));
            }
            Some(rows)
        })
        .unwrap_or_default();
    // The previous window's bucket at the same position, named by its date.
    let earlier_row: Option<(String, String)> = previous
        .and_then(|earlier| earlier.points.get(ix))
        .map(|point| {
            (
                tr!("usage.previous_period_at", stamp = point.label.clone()),
                axis_label(point_value(metric, latency_metric, point), metric),
            )
        });
    let totals = &bucket.totals;
    let mut rows: Vec<(String, String)> = Vec::new();
    match metric {
        ChartMetric::Tokens | ChartMetric::Input | ChartMetric::Output | ChartMetric::Cache => {
            rows.push((tr!("usage.metric_requests"), format::exact(totals.requests)));
            rows.push((
                tr!("usage.slice_input"),
                format::compact(totals.tokens.input),
            ));
            rows.push((
                tr!("usage.slice_output"),
                format::compact(totals.tokens.output),
            ));
            rows.push((
                tr!("usage.slice_cache_read"),
                format::compact(totals.tokens.cache_read),
            ));
            rows.push((
                tr!("usage.slice_cache_write"),
                format::compact(totals.tokens.cache_write),
            ));
        }
        ChartMetric::Requests => {
            rows.push((tr!("usage.metric_requests"), format::exact(totals.requests)));
            rows.push((tr!("usage.metric_errors"), format::exact(totals.errors)));
            rows.push((
                tr!("usage.metric_tokens"),
                format::compact(totals.tokens.total),
            ));
        }
        ChartMetric::Cost => {
            rows.push((
                tr!("usage.stat_cost"),
                format::cost(point_value(metric, latency_metric, bucket)),
            ));
            rows.push((tr!("usage.metric_requests"), format::exact(totals.requests)));
            rows.push((tr!("usage.priced"), format::exact(totals.priced_requests)));
        }
        ChartMetric::Latency => {
            // The active register first, then the others when the bucket has
            // enough observations for them to mean anything (§20).
            let latency = &bucket.latency;
            for choice in LatencyMetric::ALL {
                if let Some(value) = choice.value(latency) {
                    rows.push((
                        latency_row_label(choice, choice == latency_metric),
                        format::duration_ms(value),
                    ));
                } else if choice == LatencyMetric::Average {
                    rows.push((tr!("usage.latency_average"), "—".into()));
                }
            }
            rows.push((
                tr!("usage.measured"),
                format::exact(latency.samples.max(totals.duration_samples)),
            ));
            rows.push((tr!("usage.metric_requests"), format::exact(totals.requests)));
        }
        ChartMetric::Errors => {
            rows.push((tr!("usage.metric_errors"), format::exact(totals.errors)));
            rows.push((tr!("usage.stopped"), format::exact(totals.aborted)));
            rows.push((tr!("usage.metric_requests"), format::exact(totals.requests)));
        }
    }
    let footer = match metric {
        ChartMetric::Tokens | ChartMetric::Input | ChartMetric::Output | ChartMetric::Cache => {
            Some((
                tr!("usage.total"),
                format!(
                    "{} ({})",
                    format::compact(totals.tokens.total),
                    format::exact(totals.tokens.total)
                ),
            ))
        }
        ChartMetric::Errors => totals
            .error_rate()
            .map(|rate| (tr!("usage.failure_rate"), format::percent(rate))),
        _ => None,
    };

    let mut body = div()
        .flex()
        .flex_col()
        .gap(DynamicSpacing::Base02.px(&theme))
        .line_height(theme.ui_px(11.5) * 1.25)
        .child(
            div()
                .text_size(TextSize::Small.px(&theme))
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme.text_primary)
                .child(bucket.stamp.clone()),
        );
    if !slice_rows.is_empty() || earlier_row.is_some() {
        for (label, value) in slice_rows.into_iter().chain(earlier_row) {
            body = body.child(readout_row(&label, &value, theme));
        }
        // Everything under the rule describes the whole bucket.
        body = body.child(div().h(px(1.)).w_full().bg(theme.hairline())).child(
            div()
                .text_size(TextSize::XSmall.px(&theme))
                .text_color(theme.text_muted)
                .child(tr!("usage.total")),
        );
    }
    for (label, value) in rows {
        body = body.child(readout_row(&label, &value, theme));
    }
    if let Some((label, value)) = footer {
        body = body
            .child(div().h(px(1.)).w_full().bg(theme.hairline()))
            .child(readout_row(&label, &value, theme));
    }

    let fraction = (ix as f32 + 0.5) / count.max(1) as f32;
    let on_left_half = fraction <= 0.5;
    let card = div()
        .absolute()
        .top(px(4.))
        .w(px(TOOLTIP_W))
        .p(DynamicSpacing::Base08.px(&theme))
        .elevation_2(&theme)
        .flex()
        .flex_col()
        .child(body)
        .occlude();
    if on_left_half {
        card.ml(DynamicSpacing::Base12.px(&theme))
            .left(relative(fraction))
            .into_any_element()
    } else {
        card.mr(DynamicSpacing::Base12.px(&theme))
            .right(relative(1.0 - fraction))
            .into_any_element()
    }
}

/// Most characters of a slice name the readout shows; the card is a fixed
/// width, and a long model id would push its figure off the edge.
const READOUT_LABEL_MAX: usize = 22;

fn clip_label(label: &str) -> String {
    if label.chars().count() <= READOUT_LABEL_MAX {
        return label.to_string();
    }
    let mut clipped: String = label.chars().take(READOUT_LABEL_MAX - 1).collect();
    clipped.push('…');
    clipped
}

/// Static labels for the latency readout, with the active register marked.
fn latency_row_label(choice: LatencyMetric, shown: bool) -> String {
    match (choice, shown) {
        (LatencyMetric::Average, false) => tr!("usage.latency_average"),
        (LatencyMetric::Average, true) => tr!("usage.latency_average_shown"),
        (LatencyMetric::P50, false) => tr!("usage.latency_p50"),
        (LatencyMetric::P50, true) => tr!("usage.latency_p50_shown"),
        (LatencyMetric::P95, false) => tr!("usage.latency_p95"),
        (LatencyMetric::P95, true) => tr!("usage.latency_p95_shown"),
        (LatencyMetric::P99, false) => tr!("usage.latency_p99"),
        (LatencyMetric::P99, true) => tr!("usage.latency_p99_shown"),
    }
}

fn readout_row(label: &str, value: &str, theme: Theme) -> AnyElement {
    div()
        .flex()
        .items_center()
        .justify_between()
        .gap(DynamicSpacing::Base12.px(&theme))
        .whitespace_nowrap()
        .text_size(TextSize::Small.px(&theme))
        .child(
            div()
                .flex_none()
                .text_color(theme.text_muted)
                .child(label.to_string()),
        )
        .child(
            div()
                .min_w_0()
                .text_color(theme.text_primary)
                .child(value.to_string()),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spend_counts_idle_and_free_buckets_but_not_unpriced_activity() {
        use crate::usage::{
            aggregate::{SeriesPoint, Totals},
            model::Granularity,
        };

        let bucket = |requests, priced_requests, cost_usd| SeriesPoint {
            start_ms: 0,
            label: String::new(),
            stamp: String::new(),
            totals: Totals {
                requests,
                priced_requests,
                cost_usd,
                ..Default::default()
            },
            latency: Default::default(),
        };
        let mut series = TimeSeries {
            granularity: Granularity::Day,
            points: vec![bucket(1, 0, 0.), bucket(0, 0, 0.)],
        };
        assert_eq!(cost_average(&series), None);
        let cost = |i| point_value(ChartMetric::Cost, LatencyMetric::Average, &series.points[i]);
        assert_eq!(format::cost(cost(0)), "—");
        assert_eq!(format::cost(cost(1)), "$0.00");
        series.points.push(bucket(1, 1, 0.));
        assert_eq!(cost_average(&series), Some(0.));
        series.points.push(bucket(2, 1, 12.));
        assert_eq!(cost_average(&series), Some(4.));
    }

    #[test]
    fn band_runs_do_not_bridge_missing_buckets() {
        let p = Some((1.0, 2.0));
        assert!(band_runs(&[]).is_empty());
        assert!(band_runs(&[p, None, p]).is_empty());
        assert_eq!(band_runs(&[None, p, p, None, p, p, p]), vec![1..3, 4..7]);
    }

    #[test]
    fn curve_controls_stay_within_each_segment() {
        for (y0, y1) in [(0., 10.), (10., 0.), (5., 5.)] {
            let (a, b) = curve_controls(0., y0, 9., y1);
            assert_eq!(a, (3., y0));
            assert_eq!(b, (6., y1));
        }
    }

    #[test]
    fn bars_keep_a_gap_and_a_bounded_width() {
        // A week across a wide plot: wide columns, capped, with air between.
        let wide = bar_geometry(140.);
        assert_eq!(wide.width, BAR_MAX_W);
        assert!(wide.radius <= 3.);
        // A dense range: the gap shrinks but never closes below a pixel.
        let dense = bar_geometry(6.);
        assert!(dense.width < 6. && dense.width >= 1.);
        // Degenerate slots still paint a visible 1px bar.
        assert_eq!(bar_geometry(0.).width, 1.);
        assert_eq!(bar_geometry(-4.).width, 1.);
    }

    #[test]
    fn axis_tops_are_friendly_numbers() {
        assert_eq!(nice_max(18_400_000.0), 20_000_000.0);
        assert_eq!(nice_max(842.0), 1_000.0);
        assert_eq!(nice_max(1.0), 1.0);
        assert_eq!(nice_max(2_500.0), 2_500.0);
        assert_eq!(nice_max(0.0), 1.0);
        assert!(nice_max(f64::NAN) > 0.0);
    }

    #[test]
    fn axis_labels_use_the_metric_register() {
        assert_eq!(axis_label(18_400_000.0, ChartMetric::Tokens), "18.4M");
        assert_eq!(axis_label(1_800.0, ChartMetric::Latency), "1.8s");
        assert_eq!(axis_label(12.4, ChartMetric::Cost), "$12.40");
        assert_eq!(axis_label(482.0, ChartMetric::Requests), "482");
    }
}
