//! Dashboard state and its transitions. The view (`dash_view.rs`) only reads this.

use crate::app::Shared;
use crate::palette::Palette;
use crate::ui::goals::{self, Editor};
use crate::ui::settings::Prefs;
use crate::week::{self, WeekItem, WeekReport};
use crate::{day, format, jobs};
use dwell_core::{DayDetail, DayItem, DayQuery, DeviceDay, DeviceInfo, Goal, Platform};
use jiff::Timestamp;
use jiff::civil::Date;
use rune::{Chord, Key, KeyEvent, Spring, Tx};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

#[cfg(test)]
#[path = "dash_tests.rs"]
mod tests;

/// `{device}/{key}`, `{device}/other`, `{device}/{key}/{i}`.
pub type CellId = String;

/// The commit spring for drills: quick, a touch of overshoot.
pub const DRILL: Spring = Spring::new(0.42, 0.12);

pub struct Dash {
    pub shared: Arc<Shared>,
    /// The day shown, or the day whose week is shown.
    pub selected: Date,
    pub mode: Mode,
    /// Today at the last refresh, for the midnight rollover.
    pub observed_today: Date,
    pub load: Load,
    pub week: WeekLoad,
    /// Banner text, kept until a load succeeds.
    pub error: Option<String>,
    /// Bumped per refresh; results of older ones are dropped.
    pub generation: u64,
    pub drill: Drill,
    /// Survives drill round trips, reset on a day change.
    pub details_open: bool,
    /// Immediate: dims the other tiles and the strip.
    pub hovered: Option<CellId>,
    /// After 300 ms; Other and a switch while one is open come at once.
    pub popover: Option<CellId>,
    /// The pointer is on the popover card, so leaving its tile keeps it.
    pub popover_held: bool,
    /// The key the next page marks `focus_selected`, instead of its first tile: the tile or
    /// header a pop came back from.
    pub focus_after_drill: Option<String>,
    pub overlay: Overlay,
    /// The settings overlay's state, kept across opens.
    pub settings: Prefs,
    /// The saved daily goals, updated at once when the editor changes one.
    pub goals: Vec<Goal>,
    /// The goals overlay's state.
    pub goals_editor: Editor,
    /// Scenes only: `cx.reduced_motion(true)`.
    pub force_reduced: bool,
}

pub enum Load {
    Loading,
    Ready(Arc<Loaded>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Day,
    Week,
}

pub enum WeekLoad {
    Loading,
    Ready(Arc<WeekLoaded>),
}

#[derive(Clone)]
pub struct WeekLoaded {
    pub monday: Date,
    /// Seven entries each, Monday first. Kept so a goal change rebuilds `report` without a read.
    pub days: Vec<DayDetail>,
    pub previous: Vec<DayDetail>,
    pub report: WeekReport,
    pub palette: Palette,
}

pub struct Loaded {
    pub query: DayQuery,
    pub detail: DayDetail,
    /// Mean of positive totals, with at least 2 samples.
    pub usual_ms: Option<i64>,
    pub palette: Palette,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Drill {
    Day,
    Device(String),
    Item {
        device: String,
        key: String,
    },
    Site {
        device: String,
        browser: String,
        key: String,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Overlay {
    None,
    Menu,
    About,
    Onboarding,
    Settings,
    Goals,
}

impl Dash {
    pub fn new(shared: Arc<Shared>, selected: Date) -> Dash {
        let today = day::today(&shared.tz);
        let onboarding = !shared.demo
            && crate::platform::read_pref(crate::platform::Pref::OnboardingDone) == Some(false);
        Dash {
            shared,
            selected,
            mode: Mode::Day,
            observed_today: today,
            load: Load::Loading,
            week: WeekLoad::Loading,
            error: None,
            generation: 0,
            drill: Drill::Day,
            details_open: false,
            hovered: None,
            popover: None,
            popover_held: false,
            focus_after_drill: None,
            overlay: if onboarding {
                Overlay::Onboarding
            } else {
                Overlay::None
            },
            settings: Prefs::new(),
            goals: Vec::new(),
            goals_editor: Editor::default(),
            force_reduced: false,
        }
    }

    pub fn loaded(&self) -> Option<&Loaded> {
        match &self.load {
            Load::Ready(l) => Some(l),
            Load::Loading => None,
        }
    }

    pub fn week_loaded(&self) -> Option<&WeekLoaded> {
        match &self.week {
            WeekLoad::Ready(w) => Some(w),
            WeekLoad::Loading => None,
        }
    }

    /// The colours of whichever mode is showing.
    pub fn active_palette(&self) -> Option<&Palette> {
        match self.mode {
            Mode::Day => self.loaded().map(|l| &l.palette),
            Mode::Week => self.week_loaded().map(|w| &w.palette),
        }
    }

    /// Reads `selected` and its 4 usual days. Blocking: callers run it off the event loop.
    pub fn read(shared: &Shared, selected: Date) -> Result<Loaded, String> {
        let tz = &shared.tz;
        let read = |q: DayQuery| {
            shared
                .store
                .day(q)
                .map_err(|e| format::error("read the day", &e))
        };
        let query = day::query(selected, tz);
        let detail = read(query.clone())?;
        let history = day::usual_queries(selected, Timestamp::now(), tz)
            .into_iter()
            .map(read)
            .collect::<Result<Vec<_>, _>>()?;
        Ok(Loaded {
            usual_ms: day::usual_total(&history),
            palette: palette(shared, &detail),
            query,
            detail,
        })
    }

    /// Reads the week of `monday` and the week before it. Blocking, like `read`. The report has
    /// no goals yet: `apply_week_load` adds them.
    pub fn read_week(shared: &Shared, monday: Date) -> Result<WeekLoaded, String> {
        let tz = &shared.tz;
        let read = |queries: Vec<DayQuery>| {
            queries
                .into_iter()
                .map(|q| {
                    shared
                        .store
                        .day(q)
                        .map_err(|e| format::error("read the week", &e))
                })
                .collect::<Result<Vec<_>, _>>()
        };
        let days = read(week::queries(monday, tz))?;
        let previous = read(week::previous_queries(monday, Timestamp::now(), tz))?;
        let report = week::report(monday, day::today(tz), &days, &previous, &[]);
        Ok(WeekLoaded {
            monday,
            palette: week_palette(shared, &report.items, &report.sites),
            days,
            previous,
            report,
        })
    }

    /// Rebuilds the palettes once an icon's colour arrives. False when nothing changed.
    pub fn repaint(&mut self) -> bool {
        let mut changed = false;
        if let Load::Ready(current) = &self.load {
            let palette = palette(&self.shared, &current.detail);
            if palette != current.palette {
                self.load = Load::Ready(Arc::new(Loaded {
                    query: current.query.clone(),
                    detail: current.detail.clone(),
                    usual_ms: current.usual_ms,
                    palette,
                }));
                changed = true;
            }
        }
        if let WeekLoad::Ready(w) = &mut self.week {
            let palette = week_palette(&self.shared, &w.report.items, &w.report.sites);
            if palette != w.palette {
                Arc::make_mut(w).palette = palette;
                changed = true;
            }
        }
        changed
    }

    /// Recomputes the report from the stored days for the current goals and today. False when
    /// nothing changed.
    pub fn rebuild_report(&mut self) -> bool {
        let WeekLoad::Ready(w) = &mut self.week else {
            return false;
        };
        let today = day::today(&self.shared.tz);
        let report = week::report(w.monday, today, &w.days, &w.previous, &self.goals);
        if report == w.report {
            return false;
        }
        Arc::make_mut(w).report = report;
        true
    }

    /// Scenes: load on the spot, with no event loop to deliver a background result.
    pub fn load_now(&mut self) {
        goals::load(self);
        match self.mode {
            Mode::Day => match Dash::read(&self.shared, self.selected) {
                Ok(l) => self.load = Load::Ready(Arc::new(l)),
                Err(e) => self.error = Some(e),
            },
            Mode::Week => match Dash::read_week(&self.shared, week::monday(self.selected)) {
                Ok(w) => self.commit_week(w),
                Err(e) => self.error = Some(e),
            },
        }
    }

    /// Rolls over at midnight, bumps `generation` and loads the selected day plus 4 usual days.
    pub fn refresh(&mut self, tx: &mut Tx) -> bool {
        let today = day::today(&self.shared.tz);
        let mut changed = false;
        if today != self.observed_today {
            if self.selected == self.observed_today {
                if week::monday(self.selected) != week::monday(today) {
                    self.week = WeekLoad::Loading;
                }
                self.selected = today;
                self.reset_day();
                changed = true;
            }
            self.observed_today = today;
        }
        self.generation += 1;
        let generation = self.generation;
        changed |= goals::load(self);
        let (shared, selected) = (self.shared.clone(), self.selected);
        let Some(ui) = self.shared.ui.get() else {
            // No windows (tests): load in place.
            return match self.mode {
                Mode::Day => {
                    let result = Dash::read(&shared, selected);
                    self.apply_load(generation, result, tx)
                }
                Mode::Week => {
                    let result = Dash::read_week(&shared, week::monday(selected));
                    self.apply_week_load(generation, result, tx)
                }
            } || changed;
        };
        match self.mode {
            Mode::Day => jobs::spawn(
                ui.dash.clone(),
                move || Dash::read(&shared, selected),
                move |d: &mut Dash, result, tx| d.apply_load(generation, result, tx),
            ),
            Mode::Week => jobs::spawn(
                ui.dash.clone(),
                move || Dash::read_week(&shared, week::monday(selected)),
                move |d: &mut Dash, result, tx| d.apply_week_load(generation, result, tx),
            ),
        }
        changed
    }

    /// Drops a stale `generation`. Returns false when nothing visible changed.
    pub fn apply_load(
        &mut self,
        generation: u64,
        result: Result<Loaded, String>,
        tx: &mut Tx,
    ) -> bool {
        if generation != self.generation {
            return false;
        }
        let loaded = match result {
            Err(e) => return self.fail(e),
            Ok(l) => l,
        };
        let had_error = self.error.take().is_some();
        if let Load::Ready(current) = &self.load
            && current.query == loaded.query
            && current.detail == loaded.detail
            && current.usual_ms == loaded.usual_ms
            && current.palette == loaded.palette
        {
            // Same data, but today may have moved past midnight.
            return self.rebuild_report() || had_error;
        }
        let detail = &loaded.detail;
        let device = |id: &str| detail.devices.iter().find(|d| d.device.id == id);
        self.drill = match std::mem::replace(&mut self.drill, Drill::Day) {
            Drill::Device(d) if device(&d).is_some() => Drill::Device(d),
            Drill::Site {
                device: d,
                browser,
                key,
            } => match device(&d) {
                Some(v) if day::item(v, &format!("{browser}/{key}")).is_some() => Drill::Site {
                    device: d,
                    browser,
                    key,
                },
                Some(v) if day::item(v, &browser).is_some() => Drill::Item {
                    device: d,
                    key: browser,
                },
                Some(_) => Drill::Device(d),
                None => Drill::Day,
            },
            Drill::Item { device: d, key } => match device(&d) {
                Some(v) if v.items.iter().any(|i| i.key == key) => Drill::Item { device: d, key },
                Some(_) => Drill::Device(d),
                None => Drill::Day,
            },
            _ => Drill::Day,
        };
        let exists = |id: &CellId| cell_exists(detail, id);
        if !self.hovered.as_ref().is_none_or(exists) {
            self.hovered = None;
        }
        if !self.popover.as_ref().is_none_or(exists) {
            self.popover = None;
            self.popover_held = false;
        }
        if matches!(self.load, Load::Loading) {
            // The first data of a day appears in place rather than flying in.
            tx.instant();
        }
        self.load = Load::Ready(Arc::new(loaded));
        true
    }

    /// The week mirror of `apply_load`.
    pub fn apply_week_load(
        &mut self,
        generation: u64,
        result: Result<WeekLoaded, String>,
        tx: &mut Tx,
    ) -> bool {
        if generation != self.generation {
            return false;
        }
        let loaded = match result {
            Err(e) => return self.fail(e),
            Ok(mut w) => {
                w.report = week::report(
                    w.monday,
                    day::today(&self.shared.tz),
                    &w.days,
                    &w.previous,
                    &self.goals,
                );
                w
            }
        };
        let had_error = self.error.take().is_some();
        if let WeekLoad::Ready(current) = &self.week
            && current.monday == loaded.monday
            && current.days == loaded.days
            // Comparison query bounds advance with the clock; only report data is displayed.
            && current.report == loaded.report
            && current.palette == loaded.palette
        {
            return self.rebuild_report() || had_error;
        }
        if matches!(self.week, WeekLoad::Loading) {
            tx.instant();
        }
        self.commit_week(loaded);
        true
    }

    fn commit_week(&mut self, loaded: WeekLoaded) {
        self.week = WeekLoad::Ready(Arc::new(loaded));
        self.rebuild_report();
    }

    fn fail(&mut self, e: String) -> bool {
        let changed = self.error.as_ref() != Some(&e);
        self.error = Some(e);
        changed
    }

    fn reset_day(&mut self) {
        self.drill = Drill::Day;
        self.hovered = None;
        self.popover = None;
        self.popover_held = false;
        self.focus_after_drill = None;
        self.details_open = false;
    }

    /// One calendar day back or forward, never past today.
    pub fn step_day(&mut self, by: i32, tx: &mut Tx) -> bool {
        let next = day::step(self.selected, by);
        if next > day::today(&self.shared.tz) || next == self.selected {
            return false;
        }
        self.selected = next;
        self.reset_day();
        self.load = Load::Loading;
        self.refresh(tx);
        true
    }

    /// `by` weeks, keeping the weekday, never past today. False when the week doesn't change.
    pub fn step_week(&mut self, by: i32, tx: &mut Tx) -> bool {
        let today = day::today(&self.shared.tz);
        let next = day::step(self.selected, 7 * by).min(today);
        if week::monday(next) == week::monday(self.selected) {
            return false;
        }
        self.selected = next;
        self.reset_day();
        self.week = WeekLoad::Loading;
        self.refresh(tx);
        true
    }

    /// Day and Week show the same `selected`; the load that no longer matches it is dropped.
    pub fn set_mode(&mut self, mode: Mode, tx: &mut Tx) {
        self.mode = mode;
        self.reset_day();
        let tz = &self.shared.tz;
        if self
            .loaded()
            .is_some_and(|l| l.query != day::query(self.selected, tz))
        {
            self.load = Load::Loading;
        }
        if self
            .week_loaded()
            .is_some_and(|w| w.monday != week::monday(self.selected))
        {
            self.week = WeekLoad::Loading;
        }
        self.refresh(tx);
    }

    /// Week mode: opens `date` in Day mode.
    pub fn open_day(&mut self, date: Date, tx: &mut Tx) {
        self.selected = date;
        self.set_mode(Mode::Day, tx);
    }

    pub fn drill_to(&mut self, drill: Drill, tx: &mut Tx) {
        if drill == self.drill {
            return;
        }
        self.hovered = None;
        self.popover = None;
        self.popover_held = false;
        self.focus_after_drill = None;
        // Rune snaps spatial travel itself under reduced motion.
        tx.motion(DRILL);
        self.drill = drill;
    }

    /// Escape: closes an overlay or the popover, else pops one drill level. False at `Day`, so
    /// the key goes on.
    pub fn back(&mut self, tx: &mut Tx) -> bool {
        if self.overlay != Overlay::None {
            self.overlay = Overlay::None;
            return true;
        }
        if self.popover.take().is_some() {
            self.popover_held = false;
            return true;
        }
        let (drill, focus) = match &self.drill {
            Drill::Day => return false,
            Drill::Device(d) => (Drill::Day, format!("hdr-{d}")),
            Drill::Site {
                device,
                browser,
                key,
            } => (
                Drill::Item {
                    device: device.clone(),
                    key: browser.clone(),
                },
                format!("tile-{device}/{browser}/{key}"),
            ),
            Drill::Item { device, key } => (
                Drill::Device(device.clone()),
                format!("tile-{device}/{key}"),
            ),
        };
        self.drill_to(drill, tx);
        self.focus_after_drill = Some(focus);
        true
    }

    /// The pointer entered a tile: dim the rest at once; an open popover follows it.
    pub fn hover_enter(&mut self, id: CellId) {
        if self.popover.is_some() {
            self.popover = Some(id.clone());
        }
        self.hovered = Some(id);
    }

    /// The pointer left a tile 90 ms ago and didn't come back.
    pub fn hover_leave(&mut self, id: CellId, tx: &mut Tx) {
        let _ = tx;
        if self.hovered.as_ref() == Some(&id) {
            self.hovered = None;
        }
        if self.popover.as_ref() == Some(&id) && !self.popover_held {
            self.popover = None;
        }
    }

    /// The pointer rested 300 ms on a tile (at once for Other), or the tile was pressed.
    pub fn popover_open(&mut self, id: CellId, tx: &mut Tx) {
        let _ = tx;
        self.hovered = Some(id.clone());
        self.popover = Some(id);
    }

    /// The pointer entered (true) or left the popover card.
    pub fn popover_hold(&mut self, inside: bool, tx: &mut Tx) {
        let _ = tx;
        self.popover_held = inside;
        if !inside && self.hovered != self.popover {
            self.popover = None;
        }
    }

    /// Escape, mod+left/right, mod+comma, mod+w, mod+q. Return on a tile is the map's own key.
    pub fn on_key(&mut self, ev: &KeyEvent, tx: &mut Tx) -> bool {
        if ev.key == Key::Escape {
            return self.back(tx);
        }
        let chord = |s: &str| Chord::parse(s).is_ok_and(|c| c.matches_tx(ev, tx));
        if chord("mod+left") || chord("mod+right") {
            let by = if chord("mod+left") { -1 } else { 1 };
            match self.mode {
                Mode::Day => self.step_day(by, tx),
                Mode::Week => self.step_week(by, tx),
            };
        } else if chord("mod+comma") {
            crate::ui::settings::open(self, tx);
        } else if chord("mod+w") {
            tx.close_window();
        } else if chord("mod+q") {
            tx.quit();
        } else {
            return false;
        }
        true
    }
}

/// Icon lookups run on workers and land in a burst after a load. Arrivals while a repaint is
/// queued share it, so the palette isn't rebuilt on the UI thread once per icon.
fn palette(shared: &Shared, detail: &DayDetail) -> Palette {
    let dash = shared.ui.get().map(|ui| ui.dash.clone());
    let queued = Arc::new(AtomicBool::new(false));
    Palette::build(detail, &shared.icons, shared.demo, move || {
        if let Some(dash) = &dash
            && !queued.swap(true, Ordering::AcqRel)
        {
            let queued = queued.clone();
            dash.update_if(move |d, _| {
                queued.store(false, Ordering::Release);
                d.repaint()
            });
        }
    })
}

/// Colours for the week's items, from one merged day: the same keys and seeds as the day's
/// treemap, so an item keeps its colour unless the week has a different set to separate it from.
fn week_palette(shared: &Shared, items: &[WeekItem], sites: &[WeekItem]) -> Palette {
    let items = items
        .iter()
        .chain(sites)
        .map(|i| DayItem {
            key: i.key.clone(),
            name: i.name.clone(),
            kind: i.kind,
            app_key: i.app_key.clone(),
            app_ids: i.app_ids.clone(),
            total_ms: i.total_ms,
            sessions: Vec::new(),
            children: Vec::new(),
        })
        .collect();
    palette(
        shared,
        &DayDetail {
            start_ms: 0,
            end_ms: 0,
            wall_ms: 0,
            device_ms: 0,
            devices: vec![DeviceDay {
                device: DeviceInfo {
                    id: "week".into(),
                    name: "Week".into(),
                    platform: Platform::Macos,
                    last_seen_ms: 0,
                },
                total_ms: 0,
                items,
            }],
        },
    )
}

/// Whether a tile with this id can still be drawn from `detail`.
fn cell_exists(detail: &DayDetail, id: &str) -> bool {
    detail.devices.iter().any(|d| {
        let Some(rest) = id
            .strip_prefix(d.device.id.as_str())
            .and_then(|r| r.strip_prefix('/'))
        else {
            return false;
        };
        if rest == "other" || day::item(d, rest).is_some() {
            return true;
        }
        rest.rsplit_once('/').is_some_and(|(path, index)| {
            if index == "other" {
                return day::item(d, path).is_some_and(|i| !i.children.is_empty());
            }
            day::item(d, path)
                .is_some_and(|i| index.parse::<usize>().is_ok_and(|n| n < i.sessions.len()))
        })
    })
}
