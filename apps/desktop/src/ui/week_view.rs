//! The Week screen: headline, a seven-day chart stacked by app, then the week's apps and sites,
//! goals and devices. The body scrolls under the headline when the window is short.

use crate::day;
use crate::format::duration;
use crate::ui::dash::{Dash, WeekLoaded};
use crate::ui::dash_view::{Page, button, chip, empty_state, item_icon};
use crate::ui::goals;
use crate::ui::treemap::color;
use crate::week::{self, GoalDay, GoalProgress, WeekItem, WeekReport};
use dwell_core::GoalTarget;
use jiff::civil::Date;
use rune::{Align, Color, El, ScrollSpec, TextStyle, col, el, oklch, row, text};
use std::f32::consts::PI;

/// The tallest bar. The total above it and the goal label sit in `HEADROOM` above that.
const CHART_H: f32 = 150.0;
const HEADROOM: f32 = 20.0;
const GUTTER: f32 = 56.0;
/// Items listed under "Apps and sites". Each has its own colour in the bars, so every coloured
/// segment has a row; the rest share one neutral segment.
const ROWS: usize = 8;

/// Vivid in both appearances: the same hues, lighter on dark and deeper on light.
struct Tones {
    met: Color,
    over: Color,
    more: Color,
    less: Color,
}

fn tones(dark: bool) -> Tones {
    if dark {
        Tones {
            met: oklch(0.80, 0.21, 150.0),
            over: oklch(0.70, 0.24, 12.0),
            more: oklch(0.77, 0.18, 50.0),
            less: oklch(0.79, 0.14, 215.0),
        }
    } else {
        Tones {
            met: oklch(0.62, 0.20, 150.0),
            over: oklch(0.58, 0.24, 20.0),
            more: oklch(0.62, 0.20, 45.0),
            less: oklch(0.55, 0.14, 235.0),
        }
    }
}

pub fn body(s: &Dash, w: &WeekLoaded, page: &Page, dark: bool) -> Vec<El> {
    let r = &w.report;
    let mut out = vec![
        text(duration(r.wall_ms))
            .key("headline")
            .role("heading")
            .label(format!(
                "{} of screen time {}",
                day::accessible_duration(r.wall_ms),
                if r.current {
                    "this week".to_owned()
                } else {
                    format!(
                        "in the {}",
                        week::header(r.monday).replacen("Week", "week", 1)
                    )
                }
            ))
            .font(TextStyle::new(46.0, 720.0))
            .color(page.text)
            .mt(22.0),
    ];
    if r.wall_ms == 0 {
        out.push(empty_state(
            if r.current {
                "No screen time recorded this week"
            } else {
                "No screen time recorded that week"
            },
            if r.current {
                "Nothing recorded yet this week."
            } else {
                "Nothing was recorded between Monday and Sunday."
            },
            page,
        ));
        out.push(goals_card(w, page, &tones(dark), dark).mt(18.0));
        return out;
    }
    out.push(
        text(week::sentence(r))
            .key("sentence")
            .font(TextStyle::new(14.0, 450.0))
            .color(page.sub)
            .mt(2.0),
    );
    let t = tones(dark);
    let columns = row()
        .key("week-columns")
        .w_full()
        .flex_wrap()
        .gap(16.0)
        .items_start()
        .child(items_card(w, page, &t, dark))
        .child(
            col()
                .key("week-side")
                .w(380.0)
                .grow(1.0)
                .gap(16.0)
                .child(goals_card(w, page, &t, dark))
                .child(devices_card(r, page)),
        );
    out.push(
        col()
            .key("week-scroll")
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .mt(18.0)
            .scroll(ScrollSpec {
                stick_bottom: false,
            })
            .child(
                col()
                    .w_full()
                    .gap(18.0)
                    .child(chart(day::today(&s.shared.tz), w, page, &t, dark))
                    .child(columns),
            ),
    );
    out
}

pub fn loading(page: &Page) -> Vec<El> {
    let block = |key: &str, w: f32, h: f32| el().key(key).size(w, h).radius(8.0).fill(page.track);
    let bars = row()
        .w_full()
        .h(HEADROOM + CHART_H)
        .items_end()
        .gap(10.0)
        .children(
            [0.55, 0.8, 0.65, 1.0, 0.7, 0.4, 0.3]
                .map(|f| el().grow(1.0).h(CHART_H * f).radius(8.0).fill(page.track)),
        );
    vec![
        block("loading-headline", 190.0, 44.0).mt(24.0),
        block("loading-sentence", 380.0, 14.0).mt(12.0),
        col()
            .key("loading")
            .role("progressbar")
            .label("Loading the week")
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .mt(22.0)
            .gap(22.0)
            .child(bars)
            .child(
                row()
                    .w_full()
                    .grow(1.0)
                    .min_h(0.0)
                    .gap(16.0)
                    .child(el().grow(1.0).h_full().radius(12.0).fill(page.track))
                    .child(el().grow(1.0).h_full().radius(12.0).fill(page.track)),
            ),
    ]
}

fn chart(today: Date, w: &WeekLoaded, page: &Page, t: &Tones, dark: bool) -> El {
    let r = &w.report;
    let total_goal = r.goals.iter().find(|g| g.goal.target == GoalTarget::Total);
    let limit = total_goal.map(|g| g.goal.daily_limit_ms);
    let tallest = r.days.iter().map(|d| d.wall_ms).max().unwrap_or(0);
    let scale = tallest.max(limit.unwrap_or(0)).max(1) as f32;
    let gutter = if limit.is_some() { GUTTER } else { 0.0 };
    let top = &r.items[..r.items.len().min(ROWS)];

    let mut bars = row()
        .key("week-bars")
        .grow(1.0)
        .h(HEADROOM + CHART_H)
        .equal_columns(7)
        .gap(8.0);
    let mut labels = row().grow(1.0).mt(8.0).equal_columns(7).gap(8.0);
    for (i, d) in r.days.iter().enumerate() {
        let over = total_goal.is_some_and(|g| matches!(g.days[i], GoalDay::Over { .. }));
        let today = d.date == today;
        let bar_h = (d.wall_ms as f32 / scale * CHART_H).max(3.0);
        let mut stack = col()
            .w_full()
            .max_w(64.0)
            .h(bar_h)
            .clip_corners([8.0, 8.0, 2.0, 2.0]);
        let sum: i64 = r.items.iter().map(|it| it.daily_ms[i]).sum();
        if sum == 0 {
            stack = stack.fill(page.track);
        } else {
            let rest: i64 = r.items[top.len()..].iter().map(|it| it.daily_ms[i]).sum();
            let share = |ms: i64| ms as f32 / sum as f32 * bar_h;
            if rest > 0 {
                stack = stack.child(el().w_full().h(share(rest)).fill(page.faint.alpha(0.55)));
            }
            for item in top.iter().rev().filter(|it| it.daily_ms[i] > 0) {
                let style = w.palette.style(&item.key, dark);
                let [a, b] = style.gradient.map(color);
                stack = stack.child(
                    el().w_full()
                        .h(share(item.daily_ms[i]))
                        .fill(color(style.base))
                        .linear_gradient(PI, [(0.0, a), (1.0, b)]),
                );
            }
        }
        let mut cell = col()
            .key(format!("week-bar-{i}"))
            .w_full()
            .h_full()
            .justify_end()
            .items_center()
            .gap(4.0)
            .radius(10.0);
        if d.future {
            cell = cell.child(
                el().w_full()
                    .max_w(64.0)
                    .h(CHART_H)
                    .radius(8.0)
                    .fill(page.track.alpha(0.5)),
            );
        } else {
            let name = format!(
                "{}, {}",
                day::header_date(d.date),
                if d.wall_ms > 0 {
                    day::accessible_duration(d.wall_ms)
                } else {
                    "no screen time".into()
                }
            );
            let date = d.date;
            cell = cell
                .role("button")
                .label(if over {
                    format!("{name}, over the goal")
                } else {
                    name
                })
                .focusable(true)
                .hover(page.hover)
                .on_press_tx(move |dash: &mut Dash, tx| dash.open_day(date, tx));
            if d.wall_ms > 0 {
                cell = cell.child(
                    text(duration(d.wall_ms))
                        .px(3.0)
                        .radius(4.0)
                        .fill(page.bg)
                        .font(TextStyle::new(12.0, 650.0))
                        .color(if today { page.text } else { page.sub }),
                );
            }
            cell = cell.child(stack);
        }
        bars = bars.child(cell);
        let short = &day::weekday_name(d.date)[..3];
        let mut label = row().gap(5.0).center();
        if over {
            label = label.child(el().size(6.0, 6.0).radius(3.0).fill(t.over));
        }
        let name = text(short)
            .font(TextStyle::new(12.5, if today { 700.0 } else { 550.0 }))
            .color(if over {
                t.over
            } else if today {
                page.text
            } else {
                page.sub
            });
        labels = labels.child(label.child(if today {
            name.px(8.0).py(2.0).radius(999.0).fill(page.hover)
        } else {
            name
        }));
    }

    let plot = |inner: El| row().w_full().child(el().w(gutter).h(0.0)).child(inner);
    // The goal line goes first, so the bars and their totals draw over it.
    let mut chart = col()
        .key("week-chart")
        .role("group")
        .label("Screen time by day")
        .w_full();
    if let Some(limit) = limit {
        let y = HEADROOM + CHART_H - limit as f32 / scale * CHART_H;
        chart = chart
            .child(
                el().key("goal-line")
                    .a11y_hidden()
                    .pin(Some(gutter), Some(y), Some(0.0), None)
                    .h(1.5)
                    .border(1.5, page.text.alpha(0.6))
                    .border_dash(5.0, 4.0),
            )
            .child(
                text(format!("{} goal", duration(limit)))
                    .key("goal-label")
                    .font(TextStyle::new(11.5, 600.0))
                    .color(page.sub)
                    .w(gutter - 8.0)
                    .align(Align::End)
                    .absolute(0.0, y - 8.0),
            );
    }
    chart.child(plot(bars)).child(plot(labels))
}

fn card(key: &str, title: &str, action: Option<El>, page: &Page) -> El {
    col()
        .key(key.to_owned())
        .role("group")
        .label(title.to_owned())
        .w_full()
        .padding(14.0)
        .gap(4.0)
        .radius(12.0)
        .fill(page.panel)
        .border(1.0, page.border)
        .child(
            row()
                .w_full()
                .h(24.0)
                .px(8.0)
                .center_y()
                .child(
                    text(title.to_owned())
                        .font(TextStyle::new(13.0, 650.0))
                        .color(page.text)
                        .grow(1.0),
                )
                .children(action.map(|a| a.mr(-8.0))),
        )
}

fn items_card(w: &WeekLoaded, page: &Page, t: &Tones, dark: bool) -> El {
    let mut card = card("week-items", "Apps and sites", None, page)
        .w(380.0)
        .grow(1.0);
    for (i, item) in w.report.items.iter().take(ROWS).enumerate() {
        card = card.child(item_row(i, item, w, page, t, dark));
    }
    card
}

fn item_row(i: usize, item: &WeekItem, w: &WeekLoaded, page: &Page, t: &Tones, dark: bool) -> El {
    let delta = item.total_ms - item.previous_ms;
    let change = (item.previous_ms > 0 && delta != 0).then(|| {
        let sign = if delta > 0 { "+" } else { "-" };
        (
            format!("{sign}{}", duration(delta.abs())),
            if delta > 0 { t.more } else { t.less },
        )
    });
    // The first of the days with the most time.
    let busiest = item
        .daily_ms
        .iter()
        .enumerate()
        .rev()
        .max_by_key(|(_, ms)| **ms)
        .map_or(0, |(d, _)| d);
    let date = day::step(w.monday, busiest as i32);
    let mut label = format!("{}, {}", item.name, day::accessible_duration(item.total_ms));
    if let Some((c, _)) = &change {
        label += &format!(", {c} from last week");
    }
    row()
        .key(format!("week-item-{i}"))
        .role("button")
        .label(label)
        .focusable(true)
        .w_full()
        .h(30.0)
        .px(8.0)
        .gap(10.0)
        .center_y()
        .radius(8.0)
        .hover(page.hover)
        .on_press_tx(move |d: &mut Dash, tx| d.open_day(date, tx))
        .child(item_icon(&item.key, &item.name, &w.palette, 18.0, dark))
        .child(
            text(item.name.clone())
                .font(TextStyle::new(13.5, 600.0))
                .color(page.text)
                .truncate()
                .grow(1.0)
                .shrink(),
        )
        .child(
            text(duration(item.total_ms))
                .font(TextStyle::new(13.0, 500.0))
                .color(page.sub),
        )
        .child(match change {
            Some((c, tone)) => text(c)
                .font(TextStyle::new(12.5, 650.0))
                .color(tone)
                .w(62.0)
                .align(Align::End),
            None => text("").w(62.0),
        })
}

fn goals_card(w: &WeekLoaded, page: &Page, t: &Tones, dark: bool) -> El {
    let r = &w.report;
    let edit =
        (!r.goals.is_empty()).then(|| chip("edit-goals", "Edit goals", page).on_press(goals::open));
    let mut card = card("week-goals", "Goals", edit, page);
    if r.goals.is_empty() {
        return card
            .child(
                text("Set a daily limit for screen time or an app.")
                    .font(TextStyle::new(13.0, 450.0))
                    .color(page.sub)
                    .wrap()
                    .px(8.0),
            )
            .child(
                row()
                    .px(8.0)
                    .mt(6.0)
                    .child(button("edit-goals", "Add a goal", false, page).on_press(goals::open)),
            );
    }
    for (i, g) in r.goals.iter().enumerate() {
        card = card.child(goal_row(i, g, w, page, t, dark));
    }
    card
}

fn goal_row(i: usize, g: &GoalProgress, w: &WeekLoaded, page: &Page, t: &Tones, dark: bool) -> El {
    let name = goals::name(&g.goal.target);
    let limit = format!("{} a day", duration(g.goal.daily_limit_ms));
    let result = match g.judged {
        0 if w.report.current => "No days yet".to_owned(),
        0 => "No days recorded".to_owned(),
        1 => format!("Met {} of 1 day", g.met),
        n => format!("Met {} of {n} days", g.met),
    };
    let dots = row()
        .gap(6.0)
        .center_y()
        .children(g.days.iter().enumerate().map(|(day_index, d)| {
            let dot = el().size(10.0, 10.0).radius(5.0);
            let dot = match d {
                GoalDay::Met { .. } => dot.fill(t.met),
                GoalDay::Over { .. } => dot.fill(t.over),
                GoalDay::Today { .. } => dot.border(1.5, page.sub),
                GoalDay::Future | GoalDay::Untracked => dot.fill(page.track),
            };
            let weekday = day::weekday_name(day::step(w.monday, day_index as i32));
            let status = match d {
                GoalDay::Met { .. } => "met",
                GoalDay::Over { .. } => "over the limit",
                GoalDay::Today { .. } => "today, within the limit",
                GoalDay::Future => "upcoming",
                GoalDay::Untracked => "no screen time recorded",
            };
            col()
                .key(format!("week-goal-{i}-day-{day_index}"))
                .role("img")
                .label(format!("{weekday}, {status}"))
                .items_center()
                .gap(3.0)
                .child(dot.a11y_hidden())
                .child(
                    text(&weekday[..1])
                        .a11y_hidden()
                        .font(TextStyle::new(9.0, 450.0))
                        .color(page.faint),
                )
        }));
    col()
        .key(format!("week-goal-{i}"))
        .role("group")
        .label(format!("{name}, {limit}, {result}"))
        .w_full()
        .px(8.0)
        .py(4.0)
        .gap(6.0)
        .child(
            row()
                .gap(8.0)
                .center_y()
                .child(goals::swatch(&g.goal.target, Some(&w.palette), 18.0, dark))
                .child(
                    text(name.to_owned())
                        .font(TextStyle::new(13.5, 600.0))
                        .color(page.text)
                        .truncate()
                        .shrink(),
                )
                .child(el().grow(1.0))
                .child(
                    text(limit)
                        .font(TextStyle::new(12.5, 500.0))
                        .color(page.sub),
                ),
        )
        .child(
            row()
                .gap(8.0)
                .center_y()
                .child(dots)
                .child(el().grow(1.0))
                .child(
                    text(result)
                        .a11y_hidden()
                        .font(TextStyle::new(12.5, 550.0))
                        .color(page.sub),
                ),
        )
}

fn devices_card(r: &WeekReport, page: &Page) -> El {
    let most = r.devices.first().map_or(1, |d| d.total_ms).max(1);
    let mut card = card("week-devices", "Devices", None, page);
    for (i, d) in r.devices.iter().enumerate() {
        let hue = [258.0, 330.0, 185.0, 75.0][i % 4];
        card = card.child(
            col()
                .key(format!("week-device-{i}"))
                .role("group")
                .label(format!(
                    "{}, {}",
                    d.device.name,
                    day::accessible_duration(d.total_ms)
                ))
                .w_full()
                .px(8.0)
                .py(4.0)
                .gap(6.0)
                .child(
                    row()
                        .a11y_hidden()
                        .child(
                            text(d.device.name.clone())
                                .font(TextStyle::new(13.5, 600.0))
                                .color(page.text)
                                .truncate()
                                .grow(1.0)
                                .shrink(),
                        )
                        .child(
                            text(duration(d.total_ms))
                                .font(TextStyle::new(13.0, 500.0))
                                .color(page.sub),
                        ),
                )
                .child(
                    el().a11y_hidden()
                        .w_full()
                        .h(4.0)
                        .radius(2.0)
                        .fill(page.track)
                        .child(
                            el().w_frac(d.total_ms as f32 / most as f32)
                                .h(4.0)
                                .radius(2.0)
                                .fill(oklch(0.70, 0.19, hue)),
                        ),
                ),
        );
    }
    card
}
