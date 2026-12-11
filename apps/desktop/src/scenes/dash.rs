//! Dashboard scenes, on the demo day (2026-10-28). Each loads in place: a headless render has no
//! event loop to deliver a background load.

use crate::palette::Palette;
use crate::ui::dash::{Dash, Drill, Load, Loaded, Mode, Overlay, WeekLoad};
use dwell_core::{DayItem, Goal, GoalTarget, ItemKind, Session};
use jiff::civil::date;
use std::sync::Arc;

const MAC: &str = "demo-mac";
const XCODE: &str = "demo-mac/app:com.apple.dt.Xcode";

fn demo_day(s: &mut Dash) {
    s.selected = date(2026, 10, 28);
    s.load_now();
}

pub fn day(s: &mut Dash) {
    demo_day(s);
}
pub fn hover(s: &mut Dash) {
    demo_day(s);
    s.hovered = Some(XCODE.into());
    s.popover = Some(XCODE.into());
}
/// Two short apps on the MacBook fold into Other, and its card lists them.
pub fn other_popover(s: &mut Dash) {
    demo_day(s);
    let Load::Ready(l) = &s.load else { return };
    let mut detail = l.detail.clone();
    let start = detail.start_ms + 17 * 3_600_000;
    let mac = detail
        .devices
        .iter_mut()
        .find(|d| d.device.id == MAC)
        .unwrap();
    for (i, (name, minutes)) in [("Calculator", 1), ("Preview", 2)].into_iter().enumerate() {
        let start_ms = start + i as i64 * 600_000;
        let end_ms = start_ms + minutes * 60_000;
        mac.items.push(DayItem {
            key: format!("app:{name}"),
            name: name.into(),
            kind: ItemKind::App,
            app_key: name.into(),
            app_ids: vec![],
            total_ms: end_ms - start_ms,
            sessions: vec![Session { start_ms, end_ms }],
            children: Vec::new(),
        });
        mac.total_ms += end_ms - start_ms;
        detail.device_ms += end_ms - start_ms;
        detail.wall_ms += end_ms - start_ms;
    }
    s.load = Load::Ready(Arc::new(Loaded {
        query: l.query.clone(),
        usual_ms: l.usual_ms,
        palette: Palette::build(&detail, &s.shared.icons, true, || {}),
        detail,
    }));
    let other = format!("{MAC}/other");
    s.hovered = Some(other.clone());
    s.popover = Some(other);
}
pub fn device(s: &mut Dash) {
    demo_day(s);
    s.drill = Drill::Device(MAC.into());
}
pub fn browser(s: &mut Dash) {
    demo_day(s);
    s.drill = Drill::Item {
        device: MAC.into(),
        key: "app:chrome".into(),
    };
}
pub fn site(s: &mut Dash) {
    demo_day(s);
    s.drill = Drill::Site {
        device: MAC.into(),
        browser: "app:chrome".into(),
        key: "site:youtube.com".into(),
    };
}
pub fn sessions(s: &mut Dash) {
    demo_day(s);
    s.drill = Drill::Item {
        device: MAC.into(),
        key: "app:com.apple.dt.Xcode".into(),
    };
}
pub fn empty(s: &mut Dash) {
    s.selected = date(2026, 10, 12);
    s.load_now();
}
pub fn loading(s: &mut Dash) {
    s.selected = date(2026, 10, 28);
    s.load = Load::Loading;
}
pub fn error(s: &mut Dash) {
    demo_day(s);
    s.error = Some(crate::format::user_message(
        &dwell_core::DwellError::Storage("The database file could not be opened.".into()),
    ));
}
pub fn details(s: &mut Dash) {
    demo_day(s);
    s.details_open = true;
}
pub fn reduced(s: &mut Dash) {
    demo_day(s);
    s.force_reduced = true;
}
pub fn menu(s: &mut Dash) {
    demo_day(s);
    s.overlay = Overlay::Menu;
}
pub fn about(s: &mut Dash) {
    demo_day(s);
    s.overlay = Overlay::About;
}
pub fn onboarding(s: &mut Dash) {
    demo_day(s);
    s.overlay = Overlay::Onboarding;
}

fn goals_open(s: &mut Dash, goals: Vec<Goal>) {
    s.shared.store.set_goals(goals).unwrap();
    demo_day(s);
    s.overlay = Overlay::Goals;
}
pub fn goals(s: &mut Dash) {
    let goal = |target, daily_limit_ms| Goal {
        target,
        daily_limit_ms,
    };
    goals_open(
        s,
        vec![
            goal(GoalTarget::Total, 9 * 3_600_000),
            goal(
                GoalTarget::App {
                    app_key: "instagram".into(),
                    name: "Instagram".into(),
                },
                3_600_000,
            ),
            goal(
                GoalTarget::Site {
                    domain: "youtube.com".into(),
                },
                30 * 60_000,
            ),
        ],
    );
}
pub fn goals_empty(s: &mut Dash) {
    goals_open(s, Vec::new());
}

/// The week of 26 October, loaded in place.
fn demo_week(s: &mut Dash) {
    s.mode = Mode::Week;
    demo_day(s);
}
pub fn week(s: &mut Dash) {
    demo_week(s);
}
pub fn week_no_goals(s: &mut Dash) {
    s.shared.store.set_goals(Vec::new()).unwrap();
    demo_week(s);
}
pub fn week_empty(s: &mut Dash) {
    s.mode = Mode::Week;
    s.selected = date(2026, 9, 21);
    s.load_now();
}
pub fn week_loading(s: &mut Dash) {
    s.mode = Mode::Week;
    s.selected = date(2026, 10, 28);
    s.week = WeekLoad::Loading;
}
