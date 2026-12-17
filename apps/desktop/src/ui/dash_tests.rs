//! The dashboard on a bare Rune runtime (no GPU), with the demo day in New York: the tile
//! geometry, keyboard focus through drills, the hover protocol and reload stability.

use super::*;
use crate::app::Shared;
use crate::demo::Demo;
use crate::ui::cells::{self, Measure};
use crate::ui::dash_view;
use crate::ui::goals;
use dwell_core::{DayItem, Goal, GoalTarget, ItemKind, Session};
use jiff::civil::date;
use jiff::tz::TimeZone;
use rune::{Env, Mods, Runtime};
use std::sync::{Mutex, OnceLock};

const MAC: &str = "demo-mac";
const XCODE: &str = "demo-mac/app:com.apple.dt.Xcode";
const CHROME: &str = "demo-mac/app:chrome";
const GITHUB: &str = "demo-mac/app:chrome/site:github.com";
const FRAME: f64 = 1.0 / 60.0;

fn shared() -> Arc<Shared> {
    Arc::new(Shared {
        store: Arc::new(Demo::with_timezone(new_york())),
        demo: true,
        tz: new_york(),
        icons: Default::default(),
        sync: Mutex::default(),
        breaks: Mutex::default(),
        break_count: Default::default(),
        ui: OnceLock::new(),
    })
}

fn new_york() -> TimeZone {
    TimeZone::get("America/New_York").unwrap()
}

fn runtime(size: (f32, f32)) -> Runtime<Dash> {
    let mut dash = Dash::new(shared(), date(2026, 10, 28));
    dash.load_now();
    let mut rt = Runtime::new(dash, dash_view::view, size, Env::new(true, 1.0));
    rt.on_key = Some(Dash::on_key);
    rt.set_tab_visits_controls(true);
    settle(&mut rt, 0.5);
    rt
}

fn settle(rt: &mut Runtime<Dash>, seconds: f64) {
    for _ in 0..(seconds / FRAME).ceil() as usize {
        rt.frame(FRAME);
    }
}

fn key(rt: &mut Runtime<Dash>, key: Key, cmd: bool) {
    rt.key(KeyEvent {
        key,
        mods: Mods {
            cmd,
            ..Mods::default()
        },
    });
    settle(rt, 0.4);
}

fn focused(rt: &Runtime<Dash>) -> Option<String> {
    rt.elements()
        .into_iter()
        .find(|e| e.focused)
        .and_then(|e| e.key)
}

fn tile_keys(rt: &Runtime<Dash>) -> Vec<String> {
    rt.elements()
        .into_iter()
        .filter(|e| !e.exiting)
        .filter_map(|e| e.key)
        .filter(|k| k.starts_with("tile-"))
        .collect()
}

fn target(rt: &Runtime<Dash>, key: &str) -> [f32; 4] {
    let e = rt
        .elements()
        .into_iter()
        .find(|e| !e.exiting && e.key.as_deref() == Some(key));
    e.unwrap_or_else(|| panic!("no element {key}")).target
}

fn measure(t: &str, pt: f32, weight: f32) -> (f32, f32) {
    rune::text::measure(t, &[], rune::TextStyle::new(pt, weight), None)
}

/// Tab until `target` holds focus.
fn tab_to(rt: &mut Runtime<Dash>, target: &str) {
    for _ in 0..40 {
        if focused(rt).as_deref() == Some(target) {
            return;
        }
        key(rt, Key::Tab, false);
    }
    panic!("Tab never reached {target}; focus is on {:?}", focused(rt));
}

fn reload(rt: &mut Runtime<Dash>, edit: impl FnOnce(&mut DayDetail)) {
    let loaded = rt.state.loaded().unwrap();
    let mut detail = loaded.detail.clone();
    edit(&mut detail);
    let next = Loaded {
        query: loaded.query.clone(),
        usual_ms: loaded.usual_ms,
        palette: loaded.palette.clone(),
        detail,
    };
    let generation = rt.state.generation;
    rt.update(move |d, tx| {
        assert!(
            d.apply_load(generation, Ok(next), tx),
            "a changed day commits"
        );
    });
    settle(rt, 0.4);
}

/// Two short items on the MacBook, under 0.3 % of the day, so they fold into Other.
fn add_small_items(detail: &mut DayDetail) {
    let start = detail.start_ms + 17 * 3_600_000;
    let mac = detail
        .devices
        .iter_mut()
        .find(|d| d.device.id == MAC)
        .unwrap();
    for (i, name) in ["Calculator", "Preview"].into_iter().enumerate() {
        let start_ms = start + i as i64 * 600_000;
        mac.items.push(DayItem {
            key: format!("app:{name}"),
            name: name.into(),
            kind: ItemKind::App,
            app_key: name.into(),
            app_ids: vec![],
            total_ms: 60_000,
            sessions: vec![Session {
                start_ms,
                end_ms: start_ms + 60_000,
            }],
            children: Vec::new(),
        });
    }
}

#[test]
fn tiles_sit_where_the_layout_puts_them() {
    for size in [
        (720.0, 560.0),
        (1280.0, 800.0),
        (1000.0, 700.0),
        (1700.0, 1100.0),
    ] {
        let rt = runtime(size);
        let [mx, my, mw, mh] = target(&rt, "map");
        let l = rt.state.loaded().unwrap();
        let m: Measure = &measure;
        let layout = cells::layout(&l.detail, &Drill::Day, &l.palette, [mw, mh], true, m);
        let positive: Vec<_> = layout
            .cells
            .iter()
            .filter(|c| c.rect.w > 0.0 && c.rect.h > 0.0)
            .collect();
        assert_eq!(
            tile_keys(&rt).len(),
            positive.len(),
            "one tile per cell at {size:?}"
        );
        for cell in positive {
            let [x, y, w, h] = target(&rt, &format!("tile-{}", cell.id));
            let want = [
                mx + cell.rect.x as f32,
                my + cell.rect.y as f32,
                cell.rect.w as f32,
                cell.rect.h as f32,
            ];
            for (got, want) in [x, y, w, h].into_iter().zip(want) {
                assert!(
                    (got - want).abs() <= 0.5,
                    "{} at {size:?}: {got} != {want}",
                    cell.id
                );
            }
        }
    }
}

#[test]
fn pressing_an_app_without_websites_toggles_its_card_in_place() {
    let mut rt = runtime((1280.0, 800.0));
    let first = rt
        .elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some(&format!("tile-{XCODE}")[..]))
        .unwrap();
    assert_eq!(first.label.as_deref(), Some("Xcode, 6 hours 5 minutes"));
    assert!(
        rt.accessibility_json()
            .to_string()
            .contains("Shows sessions")
    );
    tab_to(&mut rt, &format!("tile-{XCODE}"));
    key(&mut rt, Key::Text(" ".into()), false);
    assert_eq!(rt.state.drill, Drill::Day);
    assert_eq!(rt.state.popover.as_deref(), Some(XCODE));
    key(&mut rt, Key::Text(" ".into()), false);
    assert_eq!(rt.state.popover, None, "a second press closes the card");
    key(&mut rt, Key::Enter, false);
    assert_eq!(
        rt.state.popover.as_deref(),
        Some(XCODE),
        "Return presses the focused tile"
    );
    key(&mut rt, Key::Escape, false);
    assert_eq!(rt.state.popover, None);
    assert_eq!(rt.state.drill, Drill::Day);
}

#[test]
fn browser_sites_drill_and_back_restore_the_tile_and_breadcrumbs() {
    let mut rt = runtime((1280.0, 800.0));
    assert!(!tile_keys(&rt).contains(&format!("tile-{GITHUB}")));
    press(&mut rt, &format!("tile-{CHROME}"));
    assert_eq!(
        rt.state.drill,
        Drill::Item {
            device: MAC.into(),
            key: "app:chrome".into()
        }
    );
    assert_eq!(
        tile_keys(&rt),
        [
            format!("tile-{GITHUB}"),
            format!("tile-{CHROME}/site:youtube.com"),
            format!("tile-{CHROME}/site:")
        ]
    );
    let headline = |rt: &Runtime<Dash>| {
        rt.elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some("headline"))
            .unwrap()
            .text
            .unwrap()
    };
    assert_eq!(headline(&rt), "1h 40m");
    press(&mut rt, &format!("tile-{GITHUB}"));
    assert_eq!(
        rt.state.popover.as_deref(),
        Some(GITHUB),
        "a website shows its card"
    );
    assert_eq!(headline(&rt), "1h 40m");
    let crumbs: Vec<_> = rt
        .elements()
        .into_iter()
        .filter(|e| !e.exiting && e.key.as_deref().is_some_and(|k| k.starts_with("crumb-")))
        .filter_map(|e| e.text)
        .collect();
    assert_eq!(crumbs, ["All devices", "MacBook Pro", "Chrome"]);
    key(&mut rt, Key::Escape, false);
    assert_eq!(rt.state.popover, None);
    assert_eq!(
        rt.state.drill,
        Drill::Item {
            device: MAC.into(),
            key: "app:chrome".into()
        }
    );
    key(&mut rt, Key::Escape, false);
    assert_eq!(rt.state.drill, Drill::Device(MAC.into()));
    assert_eq!(focused(&rt), Some(format!("tile-{CHROME}")));
}

#[test]
fn a_browser_reload_falls_back_through_device_and_day() {
    let mut rt = runtime((1280.0, 800.0));
    press(&mut rt, &format!("tile-{CHROME}"));
    reload(&mut rt, |d| {
        d.devices[0]
            .items
            .iter_mut()
            .find(|i| i.key == "app:chrome")
            .unwrap()
            .children
            .clear()
    });
    assert_eq!(
        rt.state.drill,
        Drill::Device(MAC.into()),
        "a browser with no websites left has nothing to drill into"
    );
    reload(&mut rt, |d| d.devices.retain(|v| v.device.id != MAC));
    assert_eq!(rt.state.drill, Drill::Day);
}

#[test]
fn hover_opens_after_300_ms_switches_at_once_and_leaves_after_90() {
    let mut rt = runtime((1280.0, 800.0));
    let (x, y) = rt.find(&format!("tile-{XCODE}")).unwrap();
    rt.pointer_move(x, y);
    rt.frame(FRAME);
    assert_eq!(rt.state.hovered.as_deref(), Some(XCODE), "dims at once");
    assert_eq!(rt.state.popover, None);
    settle(&mut rt, 0.2);
    assert_eq!(rt.state.popover, None, "not before 300 ms");
    settle(&mut rt, 0.15);
    assert_eq!(rt.state.popover.as_deref(), Some(XCODE));
    let (gx, gy) = rt.find(&format!("tile-{CHROME}")).unwrap();
    rt.pointer_move(gx, gy);
    rt.frame(FRAME);
    assert_eq!(
        rt.state.popover.as_deref(),
        Some(CHROME),
        "an open card follows at once"
    );
    rt.pointer_move(4.0, 4.0);
    settle(&mut rt, 0.05);
    assert_eq!(rt.state.popover.as_deref(), Some(CHROME), "90 ms grace");
    settle(&mut rt, 0.1);
    assert_eq!(rt.state.popover, None);
    assert_eq!(rt.state.hovered, None);

    rt.pointer_move(x, y);
    settle(&mut rt, 0.4);
    assert_eq!(rt.state.popover.as_deref(), Some(XCODE));
    let (cx, cy) = rt.find("popover").unwrap();
    rt.pointer_move(cx, cy);
    settle(&mut rt, 0.3);
    assert_eq!(
        rt.state.popover.as_deref(),
        Some(XCODE),
        "the card holds itself open"
    );
    rt.pointer_move(4.0, 4.0);
    settle(&mut rt, 0.2);
    assert_eq!(rt.state.popover, None, "leaving the card closes it");
}

#[test]
fn a_reload_keeps_the_card_and_focus() {
    let mut rt = runtime((1280.0, 800.0));
    tab_to(&mut rt, &format!("tile-{XCODE}"));
    key(&mut rt, Key::Right, false);
    assert_eq!(
        focused(&rt),
        Some(format!("tile-{CHROME}")),
        "arrows rove in layout order"
    );
    let (x, y) = rt.find(&format!("tile-{XCODE}")).unwrap();
    rt.pointer_move(x, y);
    settle(&mut rt, 0.4);
    assert_eq!(rt.state.popover.as_deref(), Some(XCODE));
    reload(&mut rt, |d| {
        let mac = d.devices.iter_mut().find(|v| v.device.id == MAC).unwrap();
        mac.items[0].sessions[0].end_ms -= 60_000;
        mac.items[0].total_ms -= 60_000;
    });
    assert_eq!(rt.state.popover.as_deref(), Some(XCODE));
    assert_eq!(focused(&rt), Some(format!("tile-{CHROME}")));
    let card = rt.presented("popover").unwrap();
    reload(&mut rt, |d| {
        let phone = d
            .devices
            .iter_mut()
            .find(|v| v.device.id == "demo-phone")
            .unwrap();
        phone.device.last_seen_ms += 1;
    });
    let after = rt.presented("popover").unwrap();
    assert_eq!(
        after.0, card.0,
        "a change elsewhere leaves the card where it was"
    );
    assert!(
        (after.1 - card.1).abs() < 0.01,
        "and does not fade it again"
    );
    assert_eq!(focused(&rt), Some(format!("tile-{CHROME}")));
}

#[test]
fn other_opens_on_space_and_escape_steps_back() {
    let mut rt = runtime((1280.0, 800.0));
    reload(&mut rt, add_small_items);
    rt.update(|d, tx| d.drill_to(Drill::Device(MAC.into()), tx));
    settle(&mut rt, 0.5);
    let other = format!("tile-{MAC}/other");
    assert!(tile_keys(&rt).contains(&other));
    tab_to(&mut rt, &format!("tile-{XCODE}"));
    for _ in 0..12 {
        if focused(&rt).as_deref() == Some(&other[..]) {
            break;
        }
        key(&mut rt, Key::Right, false);
    }
    assert_eq!(focused(&rt), Some(other.clone()));
    rt.key(KeyEvent {
        key: Key::Text(" ".into()),
        mods: Mods::default(),
    });
    rt.frame(FRAME);
    assert_eq!(
        rt.state.popover.as_deref(),
        Some(&other["tile-".len()..]),
        "Other opens at once"
    );
    key(&mut rt, Key::Escape, false);
    assert_eq!(rt.state.popover, None);
    assert_eq!(focused(&rt), Some(other));
    key(&mut rt, Key::Escape, false);
    assert_eq!(rt.state.drill, Drill::Day);
}

#[test]
fn a_renamed_device_relabels_its_crumb_and_focus_stays() {
    let mut rt = runtime((1280.0, 800.0));
    rt.update(|d, tx| {
        d.drill_to(
            Drill::Item {
                device: MAC.into(),
                key: "app:chrome".into(),
            },
            tx,
        )
    });
    settle(&mut rt, 0.5);
    tab_to(&mut rt, "crumb-device");
    let label = |rt: &Runtime<Dash>| {
        rt.elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some("crumb-device"))
            .and_then(|e| e.label)
    };
    assert_eq!(label(&rt).as_deref(), Some("MacBook Pro"));
    reload(&mut rt, |d| {
        d.devices
            .iter_mut()
            .find(|v| v.device.id == MAC)
            .unwrap()
            .device
            .name = "MacBook Air".into()
    });
    assert_eq!(label(&rt).as_deref(), Some("MacBook Air"));
    assert_eq!(focused(&rt).as_deref(), Some("crumb-device"));
    reload(&mut rt, |d| d.devices[0].device.last_seen_ms += 1);
    assert_eq!(focused(&rt).as_deref(), Some("crumb-device"));
}

#[test]
fn day_keys_and_escape_at_the_top() {
    let mut rt = runtime((1280.0, 800.0));
    let handled = rt.update_if(|d, tx| {
        d.on_key(
            &KeyEvent {
                key: Key::Escape,
                mods: Mods::default(),
            },
            tx,
        )
    });
    assert!(!handled, "Escape at Day goes on");
    let today = day::today(&rt.state.shared.tz);
    rt.update(move |d, _| d.selected = today);
    key(&mut rt, Key::Right, true);
    assert_eq!(rt.state.selected, today, "never past today");
    rt.update(|d, tx| {
        d.drill_to(Drill::Device(MAC.into()), tx);
        d.details_open = true;
    });
    key(&mut rt, Key::Left, true);
    assert_eq!(rt.state.selected, day::step(today, -1));
    assert_eq!(rt.state.drill, Drill::Day);
    assert!(!rt.state.details_open);
}

fn configured_runtime() -> Runtime<Dash> {
    let demo = Demo::with_timezone(new_york());
    *demo.sync.lock().unwrap() = Some(dwell_core::SyncConfig {
        server_url: Some("https://sync.example.com".into()),
        sync_code: "7KQ2-M3XP".into(),
    });
    let shared = Arc::new(Shared {
        store: Arc::new(demo),
        demo: true,
        tz: new_york(),
        icons: Default::default(),
        sync: Mutex::default(),
        breaks: Mutex::default(),
        break_count: Default::default(),
        ui: OnceLock::new(),
    });
    let mut dash = Dash::new(shared, date(2026, 10, 28));
    dash.load_now();
    let mut rt = Runtime::new(dash, dash_view::view, (1280.0, 800.0), Env::new(true, 1.0));
    rt.on_key = Some(Dash::on_key);
    settle(&mut rt, 0.5);
    rt
}

fn sync_status(rt: &Runtime<Dash>) -> Option<String> {
    let elements = rt.elements();
    let badge = elements
        .iter()
        .find(|e| e.key.as_deref() == Some("sync-status"))?;
    let prefix = format!("{}/", badge.path);
    elements
        .iter()
        .filter(|e| e.path.starts_with(&prefix))
        .find_map(|e| e.text.clone())
}

fn assert_on(rt: &Runtime<Dash>) {
    assert_eq!(rt.state.overlay, Overlay::Settings);
    assert_eq!(sync_status(rt).as_deref(), Some("On"));
    assert!(rt.find("create-code").is_none());
    assert!(rt.find("begin-join").is_none());
    assert!(rt.find("sync-now").is_some());
    assert!(rt.state.settings.sync.configured, "Sync Now is offered");
    assert!(rt.state.shared.sync.lock().unwrap().configured);
}

#[test]
fn settings_on_a_configured_store_shows_on_and_never_offers_create() {
    let mut rt = configured_runtime();
    rt.update(|d, tx| {
        // The load is still in flight.
        d.settings.working = true;
        crate::ui::settings::open(d, crate::ui::settings::Section::General, tx);
    });
    settle(&mut rt, 0.4);
    assert_eq!(rt.state.overlay, Overlay::Settings);
    assert_eq!(sync_status(&rt), None);
    assert!(rt.find("create-code").is_none());
    assert!(rt.find("begin-join").is_none());
    assert!(rt.find("server").is_none());

    let mut rt = configured_runtime();
    key(&mut rt, Key::Command(','), true);
    assert_eq!(
        rt.state.settings.section,
        crate::ui::settings::Section::General
    );
    press(&mut rt, "settings-sync");
    assert_on(&rt);

    let mut rt = configured_runtime();
    let (x, y) = rt.find("menu-button").unwrap();
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    settle(&mut rt, 0.4);
    let item = rt
        .elements()
        .into_iter()
        .rfind(|e| e.text.as_deref() == Some("Settings…") && !e.exiting)
        .unwrap();
    let (x, y) = (
        item.rect[0] + item.rect[2] / 2.0,
        item.rect[1] + item.rect[3] / 2.0,
    );
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    settle(&mut rt, 0.4);
    assert_eq!(
        rt.state.settings.section,
        crate::ui::settings::Section::General
    );
    press(&mut rt, "settings-sync");
    assert_on(&rt);
}

fn press(rt: &mut Runtime<Dash>, key: &str) {
    let (x, y) = rt.find(key).unwrap_or_else(|| panic!("no element {key}"));
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    settle(rt, 0.4);
}

fn goal(target: GoalTarget, daily_limit_ms: i64) -> Goal {
    Goal {
        target,
        daily_limit_ms,
    }
}

fn limits(rt: &Runtime<Dash>) -> Vec<i64> {
    rt.state.goals.iter().map(|g| g.daily_limit_ms).collect()
}

/// The demo seeds three goals; these tests start from none.
fn without_goals(rt: &mut Runtime<Dash>) {
    rt.update(|d, _| {
        d.shared.store.set_goals(Vec::new()).unwrap();
        d.goals.clear();
    });
}

#[test]
fn goals_open_from_the_menu_and_close_on_escape() {
    let mut rt = runtime((1280.0, 800.0));
    without_goals(&mut rt);
    press(&mut rt, "menu-button");
    let item = rt
        .elements()
        .into_iter()
        .rfind(|e| e.text.as_deref() == Some("Goals…") && !e.exiting)
        .unwrap();
    let (x, y) = (
        item.rect[0] + item.rect[2] / 2.0,
        item.rect[1] + item.rect[3] / 2.0,
    );
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    settle(&mut rt, 0.4);
    assert_eq!(rt.state.overlay, Overlay::Goals);
    assert!(rt.find("goals-empty").is_some());
    key(&mut rt, Key::Escape, false);
    assert_eq!(rt.state.overlay, Overlay::None);
}

#[test]
fn adding_a_goal_starts_at_the_rounded_up_time_and_saves() {
    let mut rt = runtime((1280.0, 800.0));
    without_goals(&mut rt);
    rt.update(|d, _| goals::open(d));
    settle(&mut rt, 0.4);
    press(&mut rt, "goal-add-trigger");
    press(&mut rt, "option0");
    assert_eq!(
        rt.state.goals,
        vec![goal(GoalTarget::Total, 3_600_000)],
        "Screen time starts at 1h"
    );
    press(&mut rt, "goal-add-trigger");
    press(&mut rt, "option0");
    // Xcode took 6h 5m on the demo day, which rounds up to 6h 15m.
    let xcode = goal(
        GoalTarget::App {
            app_key: "com.apple.dt.Xcode".into(),
            name: "Xcode".into(),
        },
        22_500_000,
    );
    assert_eq!(rt.state.goals[1], xcode);
    assert_eq!(rt.state.shared.store.goals().unwrap(), rt.state.goals);
    assert!(rt.find("goals-empty").is_none());
}

#[test]
fn the_limit_steps_by_5_minutes_under_an_hour_and_15_above() {
    for (from, up, to) in [
        (3_300_000, true, 3_600_000),
        (3_600_000, true, 4_500_000),
        (4_500_000, false, 3_600_000),
        (3_600_000, false, 3_300_000),
        (300_000, false, 300_000),
        (86_100_000, true, 86_400_000),
        (86_400_000, true, 86_400_000),
        (60_000, true, 360_000),
    ] {
        assert_eq!(goals::stepped(from, up), to, "{from} up={up}");
    }
    let mut rt = runtime((1280.0, 800.0));
    let total = goal(GoalTarget::Total, 3_600_000);
    rt.update(move |d, _| {
        d.goals = vec![total];
        goals::open(d);
    });
    settle(&mut rt, 0.4);
    press(&mut rt, "goal-0-more");
    assert_eq!(limits(&rt), [4_500_000]);
    press(&mut rt, "goal-0-less");
    press(&mut rt, "goal-0-less");
    assert_eq!(limits(&rt), [3_300_000]);
    assert_eq!(
        rt.state.shared.store.goals().unwrap()[0].daily_limit_ms,
        3_300_000
    );
    rt.update(|d, _| d.goals[0].daily_limit_ms = 300_000);
    settle(&mut rt, 0.4);
    press(&mut rt, "goal-0-less");
    assert_eq!(limits(&rt), [300_000], "stops at 5 minutes");
}

#[test]
fn removing_a_goal_leaves_the_others() {
    let mut rt = runtime((1280.0, 800.0));
    let (total, site) = (
        goal(GoalTarget::Total, 3_600_000),
        goal(
            GoalTarget::Site {
                domain: "youtube.com".into(),
            },
            1_800_000,
        ),
    );
    rt.update(move |d, _| {
        d.goals = vec![total, site];
        goals::open(d);
    });
    settle(&mut rt, 0.4);
    press(&mut rt, "goal-0-remove");
    assert_eq!(limits(&rt), [1_800_000]);
    assert_eq!(rt.state.shared.store.goals().unwrap(), rt.state.goals);
    press(&mut rt, "goal-0-remove");
    assert!(rt.state.goals.is_empty());
    assert!(rt.find("goals-empty").is_some());
}

#[test]
fn candidates_skip_targets_that_have_goals() {
    let rt = runtime((1280.0, 800.0));
    let detail = &rt.state.loaded().unwrap().detail;
    let names = |goals: &[Goal]| -> Vec<String> {
        goals::candidates(goals, detail)
            .iter()
            .map(|c| goals::name(&c.goal.target).to_owned())
            .collect()
    };
    let all = names(&[]);
    assert_eq!(all[0], "Screen time");
    assert_eq!(
        all,
        [
            "Screen time",
            "Xcode",
            "Chrome",
            "Instagram",
            "YouTube",
            "github.com",
            "Messages",
            "Visual Studio Code",
            "Slack",
            "youtube.com",
            "news.ycombinator.com",
            "Mail",
            "Terminal"
        ],
        "Screen time, then the top 12 apps and sites by time on all devices"
    );
    let some = names(&[
        goal(GoalTarget::Total, 3_600_000),
        goal(
            GoalTarget::App {
                app_key: "com.apple.dt.Xcode".into(),
                // An app renamed since the goal was made is still the same goal.
                name: "Xcode IDE".into(),
            },
            3_600_000,
        ),
        goal(
            GoalTarget::Site {
                domain: "github.com".into(),
            },
            3_600_000,
        ),
    ]);
    assert_eq!(&some[..3], ["Chrome", "Instagram", "YouTube"]);
    assert!(
        !some
            .iter()
            .any(|n| n == "Screen time" || n == "Xcode" || n == "github.com")
    );
}

/// A store whose goals can't be written.
struct RejectGoals(Demo);

impl crate::store::Store for RejectGoals {
    fn check_sync_code(&self, code: String) -> Result<String, dwell_core::DwellError> {
        self.0.check_sync_code(code)
    }
    fn set_relay_url(&self, url: Option<String>) -> Result<(), dwell_core::DwellError> {
        self.0.set_relay_url(url)
    }
    fn nearby_devices(&self) -> Result<Vec<dwell_core::PeerInfo>, dwell_core::DwellError> {
        Ok(vec![])
    }
    fn site_filters(&self) -> Result<Vec<String>, dwell_core::DwellError> {
        self.0.site_filters()
    }
    fn add_site_filter(&self, site: String) -> Result<String, dwell_core::DwellError> {
        self.0.add_site_filter(site)
    }
    fn remove_site_filter(&self, domain: String) -> Result<(), dwell_core::DwellError> {
        self.0.remove_site_filter(domain)
    }
    fn day(&self, q: dwell_core::DayQuery) -> Result<DayDetail, dwell_core::DwellError> {
        Ok(self.0.day(q))
    }
    fn summary(
        &self,
        q: dwell_core::SummaryQuery,
    ) -> Result<dwell_core::Summary, dwell_core::DwellError> {
        Ok(self.0.summary(q))
    }
    fn new_sync_code(&self) -> String {
        self.0.new_sync_code()
    }
    fn sync_config(&self) -> Result<Option<dwell_core::SyncConfig>, dwell_core::DwellError> {
        self.0.sync_config()
    }
    fn set_sync_config(
        &self,
        c: Option<dwell_core::SyncConfig>,
    ) -> Result<(), dwell_core::DwellError> {
        self.0.set_sync_config(c)
    }
    fn sync_now(&self) -> Result<dwell_core::SyncReport, dwell_core::DwellError> {
        self.0.sync_now()
    }
    fn break_reminder(&self) -> Result<dwell_core::BreakReminder, dwell_core::DwellError> {
        self.0.break_reminder()
    }
    fn set_break_reminder(
        &self,
        config: dwell_core::BreakReminder,
    ) -> Result<(), dwell_core::DwellError> {
        self.0.set_break_reminder(config)
    }
    fn goals(&self) -> Result<Vec<Goal>, dwell_core::DwellError> {
        self.0.goals()
    }
    fn set_goals(&self, _: Vec<Goal>) -> Result<(), dwell_core::DwellError> {
        Err(dwell_core::DwellError::Storage("read only".into()))
    }
}

#[test]
fn a_failed_save_shows_the_error_and_restores_the_saved_goals() {
    let mut shared = shared();
    let demo = Demo::with_timezone(new_york());
    demo.goals.lock().unwrap().clear();
    Arc::get_mut(&mut shared).unwrap().store = Arc::new(RejectGoals(demo));
    let mut dash = Dash::new(shared, date(2026, 10, 28));
    dash.load_now();
    let mut rt = Runtime::new(dash, dash_view::view, (1280.0, 800.0), Env::new(true, 1.0));
    rt.update(|d, _| goals::open(d));
    settle(&mut rt, 0.4);
    press(&mut rt, "goal-add-trigger");
    press(&mut rt, "option0");
    assert!(rt.state.goals.is_empty(), "the list is read back");
    assert_eq!(
        rt.state.goals_editor.error.as_deref(),
        Some("Dwell couldn't read its database. read only")
    );
    assert!(rt.find("goals-error").is_some());
}

fn week_runtime() -> Runtime<Dash> {
    let mut rt = runtime((1280.0, 800.0));
    press(&mut rt, "mode-week");
    rt
}

fn week_of(rt: &Runtime<Dash>) -> Date {
    rt.state.week_loaded().unwrap().monday
}

#[test]
fn switching_modes_keeps_the_selected_day() {
    let mut rt = week_runtime();
    assert_eq!(rt.state.mode, Mode::Week);
    assert_eq!(rt.state.selected, date(2026, 10, 28));
    assert_eq!(week_of(&rt), date(2026, 10, 26));
    assert_eq!(rt.state.week_loaded().unwrap().report.wall_ms, 261_507_000);
    press(&mut rt, "mode-day");
    assert_eq!(rt.state.mode, Mode::Day);
    assert_eq!(rt.state.selected, date(2026, 10, 28));
    assert_eq!(rt.state.loaded().unwrap().detail.wall_ms, 49_800_000);
}

#[test]
fn the_week_steps_with_the_keys_and_stops_at_the_current_week() {
    let mut rt = week_runtime();
    key(&mut rt, Key::Left, true);
    assert_eq!(rt.state.selected, date(2026, 10, 21));
    assert_eq!(week_of(&rt), date(2026, 10, 19));
    key(&mut rt, Key::Left, true);
    assert_eq!(week_of(&rt), date(2026, 10, 12));
    // Only a Wednesday of that week has demo data.
    assert_eq!(rt.state.week_loaded().unwrap().report.wall_ms, 46_980_000);
    key(&mut rt, Key::Right, true);
    key(&mut rt, Key::Right, true);
    assert_eq!(rt.state.selected, date(2026, 10, 28));
    assert_eq!(week_of(&rt), date(2026, 10, 26));

    let today = day::today(&new_york());
    rt.update(move |d, _| d.selected = day::step(today, -7));
    key(&mut rt, Key::Right, true);
    assert_eq!(rt.state.selected, today, "the weekday is capped at today");
    key(&mut rt, Key::Right, true);
    assert_eq!(rt.state.selected, today, "never past the current week");
    assert!(rt.find("week-today").is_none());
    assert!(rt.find("week-next").is_some());
}

#[test]
fn pressing_a_bar_opens_that_day() {
    let mut rt = week_runtime();
    press(&mut rt, "week-bar-0");
    assert_eq!(rt.state.mode, Mode::Day);
    assert_eq!(rt.state.selected, date(2026, 10, 26));
    assert_eq!(
        rt.state.loaded().unwrap().query,
        day::query(date(2026, 10, 26), &new_york())
    );
    press(&mut rt, "mode-week");
    press(&mut rt, "week-bar-6");
    assert_eq!(rt.state.selected, date(2026, 11, 1));
    assert!(rt.find("headline").is_some());
}

#[test]
fn an_item_row_opens_its_busiest_day() {
    let mut rt = week_runtime();
    let w = rt.state.week_loaded().unwrap();
    assert_eq!(w.report.items[0].name, "Xcode");
    let busiest = w.report.items[0]
        .daily_ms
        .iter()
        .enumerate()
        .rev()
        .max_by_key(|(_, ms)| **ms)
        .unwrap()
        .0;
    press(&mut rt, "week-item-0");
    assert_eq!(rt.state.mode, Mode::Day);
    assert_eq!(
        rt.state.selected,
        day::step(date(2026, 10, 26), busiest as i32)
    );
}

#[test]
fn changing_goals_rebuilds_the_report_without_a_reload() {
    let mut rt = week_runtime();
    let generation = rt.state.generation;
    let limit = |rt: &Runtime<Dash>| -> Vec<i64> {
        let report = &rt.state.week_loaded().unwrap().report;
        report.goals.iter().map(|g| g.goal.daily_limit_ms).collect()
    };
    assert_eq!(limit(&rt), [32_400_000, 3_600_000, 1_800_000]);
    press(&mut rt, "edit-goals");
    assert_eq!(rt.state.overlay, Overlay::Goals);
    press(&mut rt, "goal-0-more");
    assert_eq!(limit(&rt), [33_300_000, 3_600_000, 1_800_000]);
    press(&mut rt, "goal-1-remove");
    assert_eq!(limit(&rt), [33_300_000, 1_800_000]);
    assert_eq!(rt.state.generation, generation, "no reload");
    key(&mut rt, Key::Escape, false);
    assert!(rt.find("week-goal-1").is_some());
    assert!(rt.find("week-goal-2").is_none());
}

#[test]
fn week_candidates_come_from_the_week() {
    let mut rt = week_runtime();
    without_goals(&mut rt);
    let report = &rt.state.week_loaded().unwrap().report;
    let list = goals::week_candidates(&[], report);
    let names: Vec<_> = list
        .iter()
        .take(4)
        .map(|c| {
            (
                goals::name(&c.goal.target),
                c.goal.daily_limit_ms,
                c.spent_ms,
            )
        })
        .collect();
    assert_eq!(
        names,
        [
            ("Screen time", 3_600_000, 37_358_142),
            ("Xcode", 15_300_000, 14_693_571),
            ("Chrome", 7_200_000, 7_172_142),
            ("Instagram", 5_400_000, 4_902_857),
        ]
    );
    rt.update(|d, _| goals::open(d));
    settle(&mut rt, 0.4);
    press(&mut rt, "goal-add-trigger");
    press(&mut rt, "option1");
    assert_eq!(rt.state.goals[0].daily_limit_ms, 15_300_000);
}

#[test]
fn an_unchanged_week_reload_updates_day_dependent_goal_progress() {
    let mut rt = week_runtime();
    rt.update(|d, tx| {
        let loaded = Dash::read_week(&d.shared, week::monday(d.selected)).unwrap();
        let WeekLoad::Ready(w) = &mut d.week else {
            panic!("week not loaded");
        };
        // Model a report left over from before the week began, with no new tracking data.
        Arc::make_mut(w).report = week::report(
            w.monday,
            day::step(w.monday, -1),
            &w.days,
            &w.previous,
            &d.goals,
        );
        assert!(d.apply_week_load(d.generation, Ok(loaded), tx));
        let w = d.week_loaded().unwrap();
        assert_eq!(
            w.report,
            week::report(
                w.monday,
                day::today(&d.shared.tz),
                &w.days,
                &w.previous,
                &d.goals,
            )
        );
    });
}

#[test]
fn empty_weeks_keep_goals_and_describe_the_selected_week() {
    for current in [false, true] {
        let mut rt = week_runtime();
        let today = day::today(&new_york());
        let monday = if current {
            week::monday(today)
        } else {
            date(2026, 9, 21)
        };
        rt.update(move |d, tx| {
            d.selected = monday;
            let mut loaded = Dash::read_week(&d.shared, monday).unwrap();
            if !current {
                assert_eq!(
                    loaded.report.wall_ms, 0,
                    "the empty-week scene has no demo time"
                );
            }
            for day in &mut loaded.days {
                day.wall_ms = 0;
                day.device_ms = 0;
                day.devices.clear();
            }
            assert!(d.apply_week_load(d.generation, Ok(loaded), tx));
        });
        settle(&mut rt, 0.4);
        assert_eq!(rt.state.week_loaded().unwrap().report.wall_ms, 0);
        assert!(rt.find("week-goals").is_some());
        let elements = rt.elements();
        assert!(elements.iter().any(|e| e.text.as_deref()
            == Some(if current {
                "Nothing recorded yet this week."
            } else {
                "Nothing was recorded between Monday and Sunday."
            })));
        assert!(elements.iter().any(|e| e.text.as_deref()
            == Some(if current {
                "No screen time recorded this week"
            } else {
                "No screen time recorded that week"
            })));
        assert!(elements.iter().any(|e| e.text.as_deref()
            == Some(if current {
                "No days yet"
            } else {
                "No days recorded"
            })));
        let headline = elements
            .iter()
            .find(|e| e.key.as_deref() == Some("headline"))
            .unwrap();
        assert_eq!(
            headline.label.as_deref(),
            Some(if current {
                "0 minutes of screen time this week"
            } else {
                "0 minutes of screen time in the week of 21 September"
            })
        );
        press(&mut rt, "edit-goals");
        assert_eq!(rt.state.overlay, Overlay::Goals);
    }
}

#[test]
fn a_week_rollover_shows_loading_until_the_new_report_arrives() {
    use crate::app::Handles;
    use crate::ui::{fatal, panel};
    use rune::{App, AppSpec};

    let mut rt = week_runtime();
    let today = day::today(&new_york());
    let sunday = day::step(week::monday(today), -1);
    rt.update(move |d, _| {
        d.selected = sunday;
        d.load_now();
        d.observed_today = sunday;
    });
    let dash_app = App::new(AppSpec::new(
        "Dwell",
        (1280.0, 800.0),
        || unreachable!(),
        dash_view::view,
    ));
    let panel_app = App::new(AppSpec::new(
        "Dwell",
        panel::SIZE,
        || unreachable!(),
        panel::view,
    ));
    let fatal_app = App::new(AppSpec::new(
        "Dwell",
        fatal::SIZE,
        fatal::Fatal::default,
        fatal::view,
    ));
    assert!(
        rt.state
            .shared
            .ui
            .set(Handles {
                look_away: OnceLock::new(),
                dash: dash_app.handle(),
                panel: panel_app.handle(),
                fatal: fatal_app.handle(),
            })
            .is_ok()
    );
    assert!(rt.update_if(|d, tx| d.refresh(tx)));
    assert_eq!(rt.state.selected, today);
    assert!(matches!(rt.state.week, WeekLoad::Loading));
    settle(&mut rt, 0.4);
    assert!(rt.find("loading-headline").is_some());
    assert!(rt.find("headline").is_none());
    rt.update(|d, tx| {
        let next = Dash::read_week(&d.shared, week::monday(d.selected)).unwrap();
        assert!(d.apply_week_load(d.generation, Ok(next), tx));
    });
    assert_eq!(week_of(&rt), week::monday(today));
}

#[test]
fn advancing_comparison_bounds_does_not_recommit_but_changed_totals_do() {
    let mut rt = week_runtime();
    rt.update(|d, tx| {
        let WeekLoad::Ready(current) = &d.week else {
            panic!("no week")
        };
        let before = current.clone();
        let mut loaded = (**current).clone();
        loaded.previous[2].end_ms += 12_345;
        assert!(!d.apply_week_load(d.generation, Ok(loaded.clone()), tx));
        let WeekLoad::Ready(after) = &d.week else {
            panic!("no week")
        };
        assert!(
            Arc::ptr_eq(&before, after),
            "unchanged display keeps the loaded report"
        );
        let previous_wall = before.report.previous_wall_ms.unwrap();
        let item_previous = before.report.items[0].previous_ms;
        loaded.previous[0].wall_ms += 60_000;
        let key = &before.report.items[0].key;
        let item = loaded
            .previous
            .iter_mut()
            .flat_map(|day| &mut day.devices)
            .flat_map(|device| &mut device.items)
            .find(|item| &item.key == key)
            .unwrap();
        item.total_ms += 30_000;
        assert!(d.apply_week_load(d.generation, Ok(loaded), tx));
        let report = &d.week_loaded().unwrap().report;
        assert_eq!(report.previous_wall_ms, Some(previous_wall + 60_000));
        assert_eq!(report.items[0].previous_ms, item_previous + 30_000);
    });
}

#[test]
fn the_goal_picker_stops_at_fifty_and_returns_after_removing_one() {
    let mut rt = runtime((1280.0, 800.0));
    rt.update(|d, _| {
        d.goals = (0..49)
            .map(|n| {
                goal(
                    GoalTarget::Site {
                        domain: format!("{n}.example"),
                    },
                    300_000,
                )
            })
            .collect();
        d.shared.store.set_goals(d.goals.clone()).unwrap();
        goals::open(d);
    });
    settle(&mut rt, 0.4);
    press(&mut rt, "goal-add-trigger");
    press(&mut rt, "option0");
    assert_eq!(rt.state.goals.len(), 50);
    assert_eq!(rt.state.shared.store.goals().unwrap().len(), 50);
    assert!(rt.state.goals_editor.error.is_none());
    press(&mut rt, "goal-add-trigger");
    assert!(!rt.state.goals_editor.picking);
    assert!(rt.find("option0").is_none());
    press(&mut rt, "goal-0-remove");
    assert_eq!(rt.state.goals.len(), 49);
    press(&mut rt, "goal-add-trigger");
    assert!(rt.state.goals_editor.picking);
    assert!(rt.find("option0").is_some());
}

#[test]
fn goal_names_follow_the_week_and_dots_name_their_days() {
    let mut rt = week_runtime();
    rt.update(|d, _| {
        d.goals = vec![
            goal(
                GoalTarget::App {
                    app_key: "com.apple.dt.Xcode".into(),
                    name: "Old Xcode".into(),
                },
                3_600_000,
            ),
            goal(
                GoalTarget::App {
                    app_key: "gone".into(),
                    name: "Stored name".into(),
                },
                300_000,
            ),
        ];
        d.rebuild_report();
    });
    settle(&mut rt, 0.4);
    let report = &rt.state.week_loaded().unwrap().report;
    assert_eq!(goals::name(&report.goals[0].goal.target), "Xcode");
    assert_eq!(goals::name(&report.goals[1].goal.target), "Stored name");
    let labels: Vec<_> = rt
        .elements()
        .into_iter()
        .filter(|e| {
            e.key
                .as_deref()
                .is_some_and(|k| k.starts_with("week-goal-1-day-"))
        })
        .filter_map(|e| e.label)
        .collect();
    assert_eq!(
        labels,
        [
            "Monday, met",
            "Tuesday, met",
            "Wednesday, met",
            "Thursday, met",
            "Friday, met",
            "Saturday, met",
            "Sunday, met"
        ]
    );
    let accessibility = rt.accessibility_json().to_string();
    assert!(accessibility.contains("Monday, met"));
    assert!(accessibility.contains("Sunday, met"));
    assert!(accessibility.contains("Monday, over the limit"));
    press(&mut rt, "edit-goals");
    let label = rt
        .elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some("goal-0"))
        .unwrap()
        .label;
    assert_eq!(label.as_deref(), Some("Xcode, 1 hour 0 minutes"));
}

#[test]
fn never_record_action_only_appears_on_named_site_cards() {
    let mut rt = runtime((1280.0, 800.0));
    rt.update(|d, _| {
        d.popover = Some(XCODE.into());
    });
    settle(&mut rt, 0.4);
    assert!(rt.find("hide-site").is_none());
    rt.update(|d, _| {
        d.drill = Drill::Item {
            device: MAC.into(),
            key: "app:chrome".into(),
        };
        d.popover = Some(GITHUB.into());
    });
    settle(&mut rt, 0.4);
    assert!(rt.find("hide-site").is_some());
    press(&mut rt, "hide-site");
    assert_eq!(rt.state.confirm_filter.as_deref(), Some("github.com"));
    assert!(rt.find("confirm-filter").is_some());
    press(&mut rt, "cancel-filter");
    assert_eq!(rt.state.confirm_filter, None);
    rt.pointer_move(4.0, 4.0);
    settle(&mut rt, 0.4);
    rt.update(|d, _| d.popover = Some("demo-mac/app:chrome/site:".into()));
    settle(&mut rt, 0.4);
    assert!(rt.find("popover").is_some());
    assert!(rt.find("hide-site").is_none());
    reload(&mut rt, |detail| {
        let browser = detail
            .devices
            .iter_mut()
            .find(|d| d.device.id == MAC)
            .unwrap()
            .items
            .iter_mut()
            .find(|i| i.key == "app:chrome")
            .unwrap();
        for n in 0..20 {
            let mut tiny = browser.children[0].clone();
            tiny.key = format!("site:tiny{n}.example");
            tiny.name = format!("tiny{n}.example");
            tiny.total_ms = 17_000;
            browser.children.push(tiny);
        }
    });
    rt.update(|d, _| d.popover = Some("demo-mac/app:chrome/other".into()));
    settle(&mut rt, 0.4);
    assert!(rt.find("popover").is_some());
    assert!(rt.find("hide-site").is_none());
}

#[test]
fn never_record_accepts_a_single_label_host_from_a_site_card() {
    let mut rt = runtime((1280.0, 800.0));
    reload(&mut rt, |detail| {
        let browser = detail
            .devices
            .iter_mut()
            .find(|d| d.device.id == MAC)
            .unwrap()
            .items
            .iter_mut()
            .find(|i| i.key == "app:chrome")
            .unwrap();
        let site = browser
            .children
            .iter_mut()
            .find(|i| i.key == "site:github.com")
            .unwrap();
        site.key = "site:intranet".into();
        site.name = "intranet".into();
    });
    rt.update(|d, _| {
        d.drill = Drill::Item {
            device: MAC.into(),
            key: "app:chrome".into(),
        };
        d.popover = Some("demo-mac/app:chrome/site:intranet".into());
    });
    settle(&mut rt, 0.4);
    press(&mut rt, "hide-site");
    rt.update(|d, _| d.settings.filter_busy = true);
    settle(&mut rt, 0.4);
    press(&mut rt, "confirm-hide-site");
    assert_eq!(rt.state.confirm_filter.as_deref(), Some("intranet"));
    assert_eq!(
        rt.state.shared.store.site_filters().unwrap(),
        Vec::<String>::new()
    );
    rt.update(|d, _| d.settings.filter_busy = false);
    settle(&mut rt, 0.4);
    press(&mut rt, "confirm-hide-site");
    assert_eq!(rt.state.shared.store.site_filters().unwrap(), ["intranet"]);
    assert_eq!(rt.state.confirm_filter, None);
}

#[test]
fn never_record_closes_confirmation_when_a_filter_change_is_running() {
    let mut rt = runtime((1280.0, 800.0));
    rt.update(|d, _| {
        d.settings.filter_busy = true;
        d.confirm_filter = Some("github.com".into());
    });
    settle(&mut rt, 0.4);
    rt.update(|d, tx| crate::ui::settings::change_filter(d, "https://github.com".into(), true, tx));
    settle(&mut rt, 0.4);
    assert_eq!(rt.state.confirm_filter, None);
    assert!(rt.find("confirm-filter").is_none());
}
