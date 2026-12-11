//! The goals editor: a modal over the dashboard. Every change saves at once.

use crate::format::{self, duration};
use crate::palette::Palette;
use crate::ui::dash::{Dash, Mode, Overlay};
use crate::ui::dash_view::{self, HOURGLASS, Page, accent, button, icon_button, item_icon};
use crate::week::WeekReport;
use crate::{day, jobs};
use dwell_core::{DayDetail, Goal, GoalTarget, ItemKind, MAX_GOALS, MIN_GOAL_LIMIT_MS};
use rune::{Align, Color, El, Icon, ScrollSpec, TextStyle, col, el, icon, oklch, row, text};
use rune_kit::{Kit, Select, SelectAppearance};
use std::collections::HashMap;
use std::rc::Rc;

const MINUTE: i64 = 60_000;
const HOUR: i64 = 60 * MINUTE;
const MIN_LIMIT: i64 = MIN_GOAL_LIMIT_MS;
const MAX_LIMIT: i64 = 24 * HOUR;
const MAX_CANDIDATES: usize = 12;

#[derive(Default)]
pub struct Editor {
    /// The last save or load that failed, kept until the next change.
    pub error: Option<String>,
    /// The "Add a goal" list is open.
    pub picking: bool,
    /// The list being written. Changes made meanwhile are written after it lands, so two
    /// writes never reach the store out of order.
    saving: Option<Vec<Goal>>,
    /// Bumped on every change, so a load that read the store before it is dropped.
    edits: u64,
}

/// A goal the editor can add, with the time its target has taken on the loaded day, or on a
/// day of the loaded week on average.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Candidate {
    /// The goal as it would be added, with its starting limit.
    pub goal: Goal,
    pub spent_ms: i64,
}

pub fn name(target: &GoalTarget) -> &str {
    match target {
        GoalTarget::Total => "Screen time",
        GoalTarget::App { name, .. } => name,
        GoalTarget::Site { domain } => domain,
    }
}

/// The same app is the same goal even after the app is renamed.
fn same(a: &GoalTarget, b: &GoalTarget) -> bool {
    match (a, b) {
        (GoalTarget::App { app_key: a, .. }, GoalTarget::App { app_key: b, .. }) => a == b,
        _ => a == b,
    }
}

/// "Screen time" when it has no goal yet, then the day's apps and sites across all devices, most
/// time first, without the ones that already have a goal.
pub fn candidates(goals: &[Goal], detail: &DayDetail) -> Vec<Candidate> {
    let mut merged = HashMap::new();
    for item in detail
        .devices
        .iter()
        .flat_map(|d| &d.items)
        .flat_map(|i| std::iter::once(i).chain(i.children.iter().filter(|c| c.key != "site:")))
    {
        merged.entry(&item.key).or_insert((item, 0)).1 += item.total_ms;
    }
    let mut merged: Vec<_> = merged.into_values().collect();
    merged.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.key.cmp(&b.0.key)));
    let items = merged
        .into_iter()
        .map(|(i, spent_ms)| (i.kind, i.app_key.as_str(), i.name.as_str(), spent_ms));
    from_items(goals, detail.wall_ms, items)
}

/// `candidates` for a week: each target's time is its average over the days that recorded any.
pub fn week_candidates(goals: &[Goal], report: &WeekReport) -> Vec<Candidate> {
    let recorded = report
        .days
        .iter()
        .filter(|d| !d.future && d.wall_ms > 0)
        .count()
        .max(1) as i64;
    let mut ranked: Vec<_> = report.items.iter().chain(&report.sites).collect();
    ranked.sort_by(|a, b| b.total_ms.cmp(&a.total_ms).then(a.key.cmp(&b.key)));
    let items = ranked.into_iter().map(|i| {
        (
            i.kind,
            i.app_key.as_str(),
            i.name.as_str(),
            i.total_ms / recorded,
        )
    });
    from_items(goals, report.daily_average_ms, items)
}

/// `items` come most time first.
fn from_items<'a>(
    goals: &[Goal],
    total_ms: i64,
    items: impl Iterator<Item = (ItemKind, &'a str, &'a str, i64)>,
) -> Vec<Candidate> {
    let total = (!goals.iter().any(|g| g.target == GoalTarget::Total)).then_some(Candidate {
        goal: Goal {
            target: GoalTarget::Total,
            daily_limit_ms: HOUR,
        },
        spent_ms: total_ms,
    });
    let items = items
        .filter_map(|(kind, app_key, name, spent_ms)| {
            let target = match kind {
                ItemKind::App => GoalTarget::App {
                    app_key: app_key.to_owned(),
                    name: name.to_owned(),
                },
                ItemKind::Site => GoalTarget::Site {
                    domain: name.to_owned(),
                },
            };
            (!goals.iter().any(|g| same(&g.target, &target))).then(|| Candidate {
                goal: Goal {
                    target,
                    daily_limit_ms: starting_limit(spent_ms),
                },
                spent_ms,
            })
        })
        .take(MAX_CANDIDATES);
    total.into_iter().chain(items).collect()
}

/// The time rounded up to the next step, so a new goal begins on the time already spent.
fn starting_limit(spent_ms: i64) -> i64 {
    let step = if spent_ms <= HOUR {
        5 * MINUTE
    } else {
        15 * MINUTE
    };
    ((spent_ms + step - 1) / step * step).clamp(MIN_LIMIT, MAX_LIMIT)
}

/// 5 minutes while the smaller of the two limits is under an hour, else 15, so a minus undoes a
/// plus.
pub fn stepped(limit_ms: i64, up: bool) -> i64 {
    let small = if up {
        limit_ms < HOUR
    } else {
        limit_ms <= HOUR
    };
    let by = if small { 5 * MINUTE } else { 15 * MINUTE };
    (if up { limit_ms + by } else { limit_ms - by }).clamp(MIN_LIMIT, MAX_LIMIT)
}

pub fn open(d: &mut Dash) {
    d.overlay = Overlay::Goals;
    d.goals_editor.error = None;
    d.goals_editor.picking = false;
}

/// Reads the saved goals off the UI thread. True when it finished in place and changed `d.goals`.
pub fn load(d: &mut Dash) -> bool {
    let shared = d.shared.clone();
    let edits = d.goals_editor.edits;
    let read = move || {
        shared
            .store
            .goals()
            .map_err(|e| format::error("load goals", &e))
    };
    match d.shared.ui.get() {
        Some(ui) => {
            jobs::spawn(ui.dash.clone(), read, move |d: &mut Dash, r, _| {
                loaded(d, edits, r)
            });
            false
        }
        // No windows (tests, scenes): load in place.
        None => loaded(d, edits, read()),
    }
}

fn loaded(d: &mut Dash, edits: u64, result: Result<Vec<Goal>, String>) -> bool {
    // A load that started before a change, or during a save, would put an old list back.
    if d.goals_editor.saving.is_some() || d.goals_editor.edits != edits {
        return false;
    }
    match result {
        Ok(goals) => {
            let changed = std::mem::replace(&mut d.goals, goals) != d.goals;
            // The report also depends on today, which a midnight refresh may have moved.
            d.rebuild_report() || changed
        }
        Err(e) => {
            d.goals_editor.error = Some(e);
            true
        }
    }
}

fn save(d: &mut Dash) {
    if d.goals_editor.saving.is_some() {
        return;
    }
    let goals = d.goals.clone();
    d.goals_editor.saving = Some(goals.clone());
    let shared = d.shared.clone();
    let write = move || {
        shared
            .store
            .set_goals(goals)
            .map_err(|e| format::error("save goals", &e))
    };
    match d.shared.ui.get() {
        Some(ui) => jobs::spawn(ui.dash.clone(), write, |d: &mut Dash, r, _| saved(d, r)),
        None => {
            saved(d, write());
        }
    }
}

fn saved(d: &mut Dash, result: Result<(), String>) -> bool {
    let written = d.goals_editor.saving.take();
    let pending = written.as_ref() != Some(&d.goals);
    match result {
        // A newer list replaces the one that failed; only its own failure is reported.
        Err(_) if pending => save(d),
        Err(e) => {
            d.goals_editor.error = Some(e);
            load(d);
        }
        Ok(()) if pending => save(d),
        Ok(()) => {}
    }
    true
}

fn change(d: &mut Dash, edit: impl FnOnce(&mut Vec<Goal>)) {
    d.goals_editor.error = None;
    d.goals_editor.edits += 1;
    edit(&mut d.goals);
    d.rebuild_report();
    save(d);
}

pub fn add(d: &mut Dash, candidate: &Candidate) {
    d.goals_editor.picking = false;
    change(d, |goals| goals.push(candidate.goal.clone()));
}

pub fn step(d: &mut Dash, index: usize, up: bool) {
    change(d, |goals| {
        if let Some(goal) = goals.get_mut(index) {
            goal.daily_limit_ms = stepped(goal.daily_limit_ms, up);
        }
    });
}

pub fn remove(d: &mut Dash, index: usize) {
    change(d, |goals| {
        if index < goals.len() {
            goals.remove(index);
        }
    });
}

const fn glyph(name: &'static str, body: &'static str) -> Icon {
    Icon {
        name,
        view: 16.0,
        body,
    }
}
static MINUS: Icon = glyph(
    "dwell-minus",
    r#"<path d="M3.5 8h9" stroke="currentColor" stroke-width="1.6" fill="none" stroke-linecap="round"/>"#,
);
static PLUS: Icon = glyph(
    "dwell-plus",
    r#"<path d="M3.5 8h9M8 3.5v9" stroke="currentColor" stroke-width="1.6" fill="none" stroke-linecap="round"/>"#,
);
static CLOSE: Icon = glyph(
    "dwell-close",
    r#"<path d="M4.5 4.5l7 7M11.5 4.5l-7 7" stroke="currentColor" stroke-width="1.6" fill="none" stroke-linecap="round"/>"#,
);

pub fn view(d: &Dash, page: &Page, k: &Kit, overlays: &mut Vec<El>) {
    let candidates = match d.mode {
        Mode::Day => d.loaded().map(|l| candidates(&d.goals, &l.detail)),
        Mode::Week => d
            .week_loaded()
            .map(|w| week_candidates(&d.goals, &w.report)),
    }
    .unwrap_or_default();
    let mut popup = Vec::new();
    let card = card(d, page, k, candidates, &mut popup);
    overlays.push(dash_view::modal("goals", card, page));
    overlays.extend(popup);
}

fn card(d: &Dash, page: &Page, k: &Kit, candidates: Vec<Candidate>, popup: &mut Vec<El>) -> El {
    let mut list = col().key("goal-list").w_full().gap(8.0);
    for (i, goal) in d.goals.iter().enumerate() {
        list = list.child(goal_row(d, i, goal, page, k));
    }
    if d.goals.is_empty() {
        list = list.child(
            text("No goals yet.")
                .key("goals-empty")
                .font(TextStyle::new(13.5, 450.0))
                .color(page.sub)
                .py(10.0),
        );
    }
    // The picker reports the chosen label, so two apps sharing a name get their key added.
    let labels: Vec<_> = candidates
        .iter()
        .map(|c| {
            let label = name(&c.goal.target);
            let shared = candidates
                .iter()
                .filter(|o| name(&o.goal.target) == label)
                .count()
                > 1;
            match &c.goal.target {
                GoalTarget::App { app_key, .. } if shared => format!("{label} ({app_key})"),
                _ => label.to_owned(),
            }
        })
        .collect();
    let spent: Vec<_> = candidates
        .iter()
        .map(|c| Some(duration(c.spent_ms)))
        .collect();
    let candidates = Rc::new(candidates);
    let chosen = labels.clone();
    let picker = Select::new("goal-add", &labels)
        .details(&spent)
        .label("Add a goal")
        .placeholder("Add a goal")
        .appearance(SelectAppearance::Field)
        .width(464.0)
        .placement(rune_kit::Placement::BottomStart)
        .disabled(labels.is_empty() || d.goals.len() >= MAX_GOALS)
        .open(d.goals_editor.picking)
        .on_toggle(|d: &mut Dash| d.goals_editor.picking = !d.goals_editor.picking)
        .on_close(|d: &mut Dash| d.goals_editor.picking = false)
        .on_choose(move |d: &mut Dash, label, _| {
            if let Some(i) = chosen.iter().position(|l| l == label) {
                add(d, &candidates[i]);
            }
        })
        .build(k, popup);
    let mut card = col()
        .label("Goals")
        .w(520.0)
        .child(
            text("Goals")
                .font(TextStyle::new(22.0, 720.0))
                .color(page.text),
        )
        .child(
            text("Daily limits. A day meets a goal when its time stays at or under the limit.")
                .font(TextStyle::new(13.5, 450.0))
                .color(page.sub)
                .wrap()
                .w_full(),
        )
        .child(
            col()
                .key("goal-scroll")
                .w_full()
                .max_h(280.0)
                .mt(6.0)
                .scroll(ScrollSpec {
                    stick_bottom: false,
                })
                .child(list),
        )
        .child(picker.mt(6.0));
    if let Some(error) = &d.goals_editor.error {
        let warn = oklch(0.80, 0.16, 75.0);
        card = card.child(
            row()
                .key("goals-error")
                .role("alert")
                .label(error.clone())
                .w_full()
                .mt(4.0)
                .px(14.0)
                .py(10.0)
                .gap(12.0)
                .center_y()
                .radius(10.0)
                .fill(warn.alpha(0.12))
                .border(1.0, warn.alpha(0.35))
                .child(el().size(8.0, 8.0).radius(4.0).fill(warn))
                .child(
                    text(error.clone())
                        .font(TextStyle::new(13.0, 500.0))
                        .color(page.text)
                        .wrap()
                        .grow(1.0),
                ),
        );
    }
    card.child(
        row().w_full().mt(6.0).child(el().grow(1.0)).child(
            button("goals-done", "Done", true, page)
                .default_button()
                .on_press(|d: &mut Dash| d.overlay = Overlay::None),
        ),
    )
}

/// The goal's icon: an hourglass on the accent for screen time, else the item's icon.
pub fn swatch(target: &GoalTarget, palette: Option<&Palette>, size: f32, dark: bool) -> El {
    let key = match target {
        GoalTarget::Total => {
            let tile = size * 0.84;
            return el().size(size, size).center().child(
                accent(el())
                    .size(tile, tile)
                    .radius(size * 0.24)
                    .center()
                    .child(icon(&HOURGLASS, size * 0.56).color(Color::WHITE)),
            );
        }
        GoalTarget::App { app_key, .. } => format!("app:{app_key}"),
        GoalTarget::Site { domain } => format!("site:{domain}"),
    };
    let fallback = Palette::default();
    item_icon(&key, name(target), palette.unwrap_or(&fallback), size, dark)
}

fn goal_row(d: &Dash, i: usize, goal: &Goal, page: &Page, k: &Kit) -> El {
    let target = if d.mode == Mode::Week {
        d.week_loaded()
            .and_then(|w| w.report.goals.get(i))
            .map_or(&goal.target, |g| &g.goal.target)
    } else {
        &goal.target
    };
    let label = name(target);
    let limit = goal.daily_limit_ms;
    let swatch = swatch(target, d.active_palette(), 22.0, k.dark);
    let stepper = |key: &str, glyph, verb: &str, up: bool, off: bool| {
        let b = icon_button(
            &format!("goal-{i}-{key}"),
            glyph,
            &format!("{verb} limit for {label}"),
            page,
        );
        if off {
            b.disabled(true).opacity(0.3)
        } else {
            b.on_press(move |d: &mut Dash| step(d, i, up))
        }
    };
    row()
        .key(format!("goal-{i}"))
        .role("group")
        .label(format!("{label}, {}", day::accessible_duration(limit)))
        .w_full()
        .h(48.0)
        .px(14.0)
        .gap(6.0)
        .center_y()
        .radius(12.0)
        .fill(page.track)
        .child(swatch.mr(4.0))
        .child(
            text(label.to_owned())
                .font(TextStyle::new(14.0, 600.0))
                .color(page.text)
                .truncate()
                .grow(1.0)
                .shrink(),
        )
        .child(
            text(duration(limit))
                .key(format!("goal-{i}-limit"))
                .a11y_hidden()
                .font(TextStyle::new(14.0, 650.0))
                .color(page.text)
                .w(64.0)
                .align(Align::End)
                .mr(4.0),
        )
        .child(stepper(
            "less",
            &MINUS,
            "Decrease",
            false,
            limit <= MIN_LIMIT,
        ))
        .child(stepper("more", &PLUS, "Increase", true, limit >= MAX_LIMIT))
        .child(
            icon_button(
                &format!("goal-{i}-remove"),
                &CLOSE,
                &format!("Remove goal for {label}"),
                page,
            )
            .on_press(move |d: &mut Dash| remove(d, i)),
        )
}
