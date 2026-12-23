//! Cost shares of priced requests, independent of the table's token ranking.

use gpui::{
    canvas, div, point, prelude::*, px, AnyElement, App, Background, Context, Entity, FontWeight,
    Hsla, MouseButton, PathBuilder, Window,
};

use super::aggregate::{Breakdown, GroupRow, UsageSnapshot};
use super::page::{BreakdownTab, UsagePage};
use super::{filters, format};
use crate::motion::{Lift, LiftExt};
use crate::theme::tokens::{context_menu, picker, DynamicSpacing, Radius, TextSize};
use crate::theme::Theme;
use crate::ui::popover::{dropdown_below, popover_list, DismissGuard, DropdownAlign, PopoverExt};
use crate::ui::prelude::{icon, picker_entry, ControlExt, PressedRamp};
use crate::ui::style::{surface::SurfaceExt, text::num_font};

#[derive(Clone, Copy)]
struct Slice<'a> {
    row: Option<&'a GroupRow>, // None is the combined tail.
    cost: f64,
}

// Keep just the four leaders. Accumulate displaced costs directly rather than
// subtracting the leaders from the total (which loses small tails).
fn slices(data: &Breakdown) -> Option<Vec<Slice<'_>>> {
    let totals = &data.totals;
    if totals.priced_requests == 0 || !totals.cost_usd.is_finite() || totals.cost_usd < 0. {
        return None;
    }
    if totals.cost_usd == 0. {
        return Some(Vec::new());
    }
    let mut top = Vec::<Slice>::with_capacity(4);
    let mut tail = 0.;
    for row in &data.rows {
        let cost = row.totals.cost_usd;
        if row.totals.priced_requests == 0 || cost <= 0. {
            continue;
        }
        let at = top.partition_point(|slice| slice.cost >= cost);
        if at == 4 {
            tail += cost;
        } else {
            if top.len() == 4 {
                tail += top.pop().unwrap().cost;
            }
            top.insert(
                at,
                Slice {
                    row: Some(row),
                    cost,
                },
            );
        }
    }
    if tail > 0. {
        let fourth = &mut top[3];
        fourth.row = None;
        fourth.cost += tail;
    }
    Some(top)
}

const TABS: [BreakdownTab; 3] = [
    BreakdownTab::Models,
    BreakdownTab::Providers,
    BreakdownTab::Workspaces,
];

fn labels() -> [String; 3] {
    [
        tr!("usage.col_model"),
        tr!("usage.col_provider"),
        tr!("usage.col_workspace"),
    ]
}

struct PickerState {
    focus: gpui::FocusHandle,
    cursor: Option<usize>,
    guard: DismissGuard,
}

#[derive(IntoElement)]
struct Selector {
    page: Entity<UsagePage>,
    active: usize,
    theme: Theme,
}

impl RenderOnce for Selector {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let Self {
            page,
            active,
            theme,
        } = self;
        let state = window.use_keyed_state("usage-cost-picker", cx, |window, cx| {
            let focus = cx.focus_handle().tab_stop(true);
            cx.on_blur(&focus, window, |s: &mut PickerState, _, cx| {
                if s.cursor.take().is_some() {
                    cx.notify();
                }
            })
            .detach();
            PickerState {
                focus,
                cursor: None,
                guard: DismissGuard::default(),
            }
        });
        let focus = state.read(cx).focus.clone();
        let cursor = state.read(cx).cursor;
        let select = {
            let state = state.clone();
            move |index: usize, cx: &mut App| {
                state.update(cx, |s, cx| {
                    s.cursor = None;
                    cx.notify();
                });
                page.update(cx, |page, cx| page.set_breakdown_tab(TABS[index], cx));
            }
        };
        let step = {
            let state = state.clone();
            move |delta: usize, cx: &mut App| {
                state.update(cx, |s, cx| {
                    s.cursor = Some((s.cursor.unwrap_or(active) + delta) % TABS.len());
                    cx.notify();
                })
            }
        };
        let labels = labels();
        let chip = filters::chip(
            "usage-cost-group",
            labels[active].clone(),
            None,
            filters::ChipState {
                open: cursor.is_some(),
                ..Default::default()
            },
            theme,
            {
                let state = state.clone();
                move |_, window, cx| {
                    state.update(cx, |s, cx| {
                        if s.guard.swallows() {
                            return;
                        }
                        s.focus.focus(window, cx);
                        s.cursor = s.cursor.is_none().then_some(active);
                        cx.notify();
                    })
                }
            },
        );
        let mut trigger = div()
            .id("usage-cost-trigger")
            .relative()
            .track_focus(&focus)
            .rounded(Radius::Large.px(&theme))
            .focus_ring_reserved(&theme)
            // The chip paints its own face, which would cover the ring's inner
            // pixel; stand it off by that pixel without taking more room.
            .p(px(1.))
            .m(px(-1.))
            .key_context("Picker")
            .on_action({
                let step = step.clone();
                move |_: &crate::PickerSelectNext, _, cx| step(1, cx)
            })
            .on_action(move |_: &crate::PickerSelectPrev, _, cx| step(TABS.len() - 1, cx))
            .on_action({
                let state = state.clone();
                let select = select.clone();
                move |_: &crate::PickerConfirm, _, cx| {
                    if let Some(index) = cursor {
                        select(index, cx);
                    } else {
                        state.update(cx, |s, cx| {
                            s.cursor = Some(active);
                            cx.notify();
                        });
                    }
                }
            })
            .on_action({
                let state = state.clone();
                move |_: &crate::PickerCancel, _, cx| {
                    if cursor.is_some() {
                        state.update(cx, |s, cx| {
                            s.cursor = None;
                            cx.notify();
                        });
                    } else {
                        cx.propagate();
                    }
                }
            })
            .child(chip);
        if let Some(cursor) = cursor {
            let floating = theme.for_floating();
            let mut menu = popover_list(div().id("usage-cost-options"), &floating)
                .w(picker::compact_width(&floating))
                .dismiss_on_outside({
                    let state = state.clone();
                    move |_, _, cx| {
                        state.update(cx, |s, cx| {
                            s.cursor = None;
                            s.guard.arm();
                            cx.notify();
                        })
                    }
                });
            for (i, label) in labels.into_iter().enumerate() {
                let select = select.clone();
                let state = state.clone();
                menu = menu.child(
                    picker_entry(div().id(("usage-cost-option", i)), &floating)
                        .cursor_pointer()
                        .lift(&floating, Lift::wash(&floating))
                        .cursor(i == cursor, floating.hover_wash())
                        .pressed_state(&floating, PressedRamp::Wash)
                        .on_hover(move |hover, _, cx| {
                            if *hover {
                                state.update(cx, |s, cx| {
                                    s.cursor = Some(i);
                                    cx.notify();
                                });
                            }
                        })
                        .on_mouse_down(MouseButton::Left, move |_, _, cx| select(i, cx))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_color(floating.text_primary)
                                .when(i == active, |label| label.font_weight(FontWeight::MEDIUM))
                                .child(label),
                        )
                        .when(i == active, |row| {
                            row.child(icon(
                                "icons/check.svg",
                                context_menu::ICON.px(&floating),
                                floating.accent_text,
                            ))
                        }),
                );
            }
            trigger = trigger.child(dropdown_below(
                DropdownAlign::End,
                DynamicSpacing::Base04.px(&theme),
                menu,
                "usage-cost-menu",
                &theme,
            ));
        }
        trigger
    }
}

pub(super) fn card(
    page: &UsagePage,
    snapshot: &UsageSnapshot,
    theme: Theme,
    cx: &mut Context<UsagePage>,
) -> AnyElement {
    let active = TABS
        .iter()
        .position(|tab| *tab == page.breakdown_tab())
        .unwrap_or(0);
    let data = [&snapshot.models, &snapshot.providers, &snapshot.workspaces][active];
    let totals = &data.totals;
    let total = totals.cost_usd;
    let parts = slices(data);
    let available = parts.is_some();
    let parts = parts.unwrap_or_default();
    let mut header = div()
        .flex()
        .items_center()
        .gap(DynamicSpacing::Base08.px(&theme))
        .child(
            div()
                .text_size(TextSize::Default.px(&theme))
                .text_color(theme.text_muted)
                .child(tr!("usage.metric_cost")),
        );
    if available && totals.priced_requests < totals.requests {
        header = header.child(
            div()
                .min_w_0()
                .truncate()
                .text_size(TextSize::XSmall.px(&theme))
                .text_color(theme.text_muted)
                .child(format!(
                    "{} {}/{}",
                    tr!("usage.priced"),
                    totals.priced_requests,
                    totals.requests
                )),
        );
    }
    header = header.child(div().flex_1()).child(Selector {
        page: cx.entity(),
        active,
        theme,
    });
    let mut legend = div()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .justify_center()
        .gap(DynamicSpacing::Base12.px(&theme));
    let mut arcs = [(0., theme.border); 4];
    let value = if available {
        format::cost(total)
    } else {
        tr!("usage.unavailable")
    };
    for (i, part) in parts.iter().enumerate() {
        let slot = if active == 0 {
            part.row
                .and_then(|row| page.model_color_slot(row.id))
                .unwrap_or(i)
        } else {
            i
        };
        // Keep the model's usual swatch unless two visible slots wrap to the same hue.
        let color = (0..=i)
            .map(|offset| theme.data_color(slot + offset))
            .find(|color| arcs[..i].iter().all(|(_, used)| used != color))
            .unwrap_or_else(|| theme.data_color(slot));
        let label = part
            .row
            .map_or_else(|| tr!("usage.class_other"), |row| row.label.clone());
        let fraction = (part.cost / total).clamp(0., 1.);
        let percent = format::percent(fraction * 100.);
        arcs[i] = (fraction as f32, color);
        // The swatch never stands alone: its name, then what it cost and
        // its share of the whole.
        legend = legend.child(
            div()
                .flex()
                .items_start()
                .gap(DynamicSpacing::Base08.px(&theme))
                .child(
                    div()
                        .flex_none()
                        .mt(theme.ui_px(5.))
                        .size(theme.ui_px(9.))
                        .rounded(px(2.))
                        .bg(color),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .child(
                            div()
                                .truncate()
                                .text_size(TextSize::Default.px(&theme))
                                .child(label),
                        )
                        .child(
                            div()
                                .flex()
                                .gap(DynamicSpacing::Base06.px(&theme))
                                .font(num_font())
                                .text_color(theme.text_muted)
                                .child(crate::ui::text::number(
                                    ("cost", i),
                                    format::cost(part.cost),
                                ))
                                .child("\u{00b7}")
                                .child(crate::ui::text::number(("share", i), percent)),
                        ),
                ),
        );
    }
    if parts.is_empty() {
        arcs[0].0 = 1.;
    }
    let ring = div()
        .relative()
        .flex_none()
        .size(px(148.))
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .child(donut(arcs, parts.len()))
        .child(
            div()
                .w(px(110.))
                .text_center()
                .truncate()
                .flex()
                .justify_center()
                .font_weight(FontWeight::SEMIBOLD)
                .text_size(if parts.is_empty() {
                    TextSize::Small.px(&theme)
                } else {
                    theme.ui_px(20.)
                })
                .child(crate::ui::text::number("donut-total", value)),
        )
        .when(!parts.is_empty(), |ring| {
            ring.child(
                div()
                    .w(px(100.))
                    .text_center()
                    .truncate()
                    .text_color(theme.text_muted)
                    .child(tr!("usage.total").to_lowercase()),
            )
        });
    div()
        .debug_selector(|| "usage-spend".into())
        .board_surface(&theme, theme.surface_elevated)
        .w_full()
        .min_w_0()
        .overflow_hidden()
        .flex()
        .flex_col()
        .p(DynamicSpacing::Base20.px(&theme))
        .gap(DynamicSpacing::Base16.px(&theme))
        .text_size(TextSize::Small.px(&theme))
        .text_color(theme.text_primary)
        .child(header)
        .child(
            div()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .gap(DynamicSpacing::Base24.px(&theme))
                .min_h(px(148.))
                .child(ring)
                .when(!parts.is_empty(), |row| row.child(legend)),
        )
        .into_any_element()
}

fn donut(arcs: [(f32, Hsla); 4], count: usize) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            let center = bounds.center();
            let radius = px(67.);
            let at = |angle: f32| {
                point(
                    center.x + radius * angle.sin(),
                    center.y - radius * angle.cos(),
                )
            };
            let mut start = 0.;
            for (share, color) in arcs {
                let sweep = share * std::f32::consts::TAU;
                let gap = if count > 1 {
                    0.024_f32.min(sweep * 0.2)
                } else {
                    0.
                };
                if sweep > 0.0001 {
                    let mut path = PathBuilder::stroke(px(14.));
                    path.move_to(at(start + gap));
                    // Two arcs also cover a full circle, where a single arc degenerates.
                    for end in [start + sweep / 2., start + sweep - gap] {
                        path.arc_to(point(radius, radius), px(0.), false, true, at(end));
                    }
                    if let Ok(path) = path.build() {
                        window.paint_path(path, Background::from(color.to_rgb()));
                    }
                }
                start += sweep;
            }
        },
    )
    .absolute()
    .inset_0()
    .size_full()
}

#[cfg(test)]
mod tests {
    use super::super::aggregate::Totals;
    use super::*;

    fn breakdown(costs: &[f64]) -> Breakdown {
        let mut data = Breakdown::default();
        for (i, &cost_usd) in costs.iter().enumerate() {
            let totals = Totals {
                requests: 1,
                priced_requests: u64::from(cost_usd > 0.),
                cost_usd,
                ..Default::default()
            };
            data.totals.add(&totals);
            data.rows.push(GroupRow {
                id: i as u16,
                label: i.to_string(),
                sub: None,
                totals,
                share: if i == 0 { 1. } else { 0. },
            });
        }
        data
    }

    #[test]
    fn four_priced_groups_keep_their_names_in_cost_order() {
        let data = breakdown(&[1., 0., 3., 3., 5.]);
        let parts = slices(&data).unwrap();
        assert_eq!(
            parts.iter().map(|p| p.row.unwrap().id).collect::<Vec<_>>(),
            [4, 2, 3, 0]
        );
        assert_eq!(parts[0].cost / data.totals.cost_usd, 5. / 12.);
    }

    #[test]
    fn other_includes_displaced_and_lower_ranked_groups() {
        let data = breakdown(&[2., 3., 4., 5., 1., 6., 7.]);
        let parts = slices(&data).unwrap();
        assert_eq!(
            parts.iter().map(|p| p.cost).collect::<Vec<_>>(),
            [7., 6., 5., 10.]
        );
        assert!(parts[3].row.is_none());
    }

    #[test]
    fn no_spend_has_no_slices() {
        assert!(slices(&breakdown(&[])).is_none());
        assert!(slices(&breakdown(&[0., 0.])).is_none());
        let mut zero = breakdown(&[0.]);
        zero.totals.priced_requests = 1;
        assert!(slices(&zero).unwrap().is_empty());
        assert!(slices(&breakdown(&[f64::MAX, f64::MAX])).is_none());
    }
}
