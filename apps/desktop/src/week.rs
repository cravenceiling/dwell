//! The weekly report: Monday to Sunday in local time, built from seven `day()` reads, compared
//! with the week before and checked against the user's daily goals.

use std::cmp::{Ordering, Reverse};
use std::collections::BTreeMap;

use dwell_core::{DayDetail, DayQuery, DeviceInfo, Goal, GoalTarget, ItemKind};
use jiff::Timestamp;
use jiff::civil::Date;
use jiff::tz::TimeZone;

use crate::day::{month_name, query, step, weekday_name};
use crate::format::duration;

/// The Monday on or before `date`.
pub fn monday(date: Date) -> Date {
    step(date, -i32::from(date.weekday().to_monday_zero_offset()))
}

/// Seven local-midnight day queries, Monday first. Short and long DST days keep their length.
pub fn queries(monday: Date, tz: &TimeZone) -> Vec<DayQuery> {
    (0..7).map(|i| query(step(monday, i), tz)).collect()
}

/// The week before `monday`, Monday first. When `now` falls inside `monday`'s week, it covers
/// only the same stretch: whole days before today's weekday, today's weekday up to the current
/// local clock, and nothing after. Otherwise it is seven whole days.
pub fn previous_queries(monday: Date, now: Timestamp, tz: &TimeZone) -> Vec<DayQuery> {
    let now = now.to_zoned(tz.clone());
    let today = (monday..=step(monday, 6))
        .contains(&now.date())
        .then(|| i32::from(now.date().weekday().to_monday_zero_offset()));
    (0..7)
        .map(|i| {
            let day = step(monday, i - 7);
            let mut q = query(day, tz);
            match today {
                Some(t) if i == t => {
                    q.end_ms = day
                        .to_datetime(now.time())
                        .to_zoned(tz.clone())
                        .expect("historic local clock")
                        .timestamp()
                        .as_millisecond();
                }
                Some(t) if i > t => q.end_ms = q.start_ms,
                _ => {}
            }
            q
        })
        .collect()
}

#[derive(Clone, Debug, PartialEq)]
pub struct WeekReport {
    pub monday: Date,
    /// Today falls in this week, so the comparison week stops at the same local time.
    pub current: bool,
    /// Seven entries, Monday first.
    pub days: Vec<WeekDay>,
    /// Sum of each day's `wall_ms`.
    pub wall_ms: i64,
    /// Sum of each day's `device_ms`.
    pub device_ms: i64,
    /// `wall_ms` of the comparison week, `None` when it recorded nothing.
    pub previous_wall_ms: Option<i64>,
    /// `wall_ms` divided by the days so far that recorded any time. 0 with no such day.
    pub daily_average_ms: i64,
    /// Apps across every device, most time first, ties by key.
    pub items: Vec<WeekItem>,
    /// Sites across browsers, for goal progress and the goal picker.
    pub sites: Vec<WeekItem>,
    /// Devices with any time, most time first, ties by id.
    pub devices: Vec<WeekDevice>,
    /// One per goal, in the goals' order.
    pub goals: Vec<GoalProgress>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct WeekDay {
    pub date: Date,
    pub wall_ms: i64,
    /// After today: nothing can be recorded yet.
    pub future: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct WeekItem {
    /// `DayItem::key`: `app:{app_key}` for apps, `site:{domain}` for goal candidates, the same on every device.
    pub key: String,
    pub name: String,
    pub kind: ItemKind,
    /// Empty for sites.
    pub app_key: String,
    pub app_ids: Vec<String>,
    /// Sum of `DayItem::total_ms` over every device and day.
    pub total_ms: i64,
    /// The same sum over the comparison week. 0 when it was absent.
    pub previous_ms: i64,
    /// Seven entries, Monday first.
    pub daily_ms: Vec<i64>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct WeekDevice {
    pub device: DeviceInfo,
    pub total_ms: i64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct GoalProgress {
    pub goal: Goal,
    /// Seven entries, Monday first.
    pub days: Vec<GoalDay>,
    /// Days that reached `Met`.
    pub met: usize,
    /// Days that are `Met` or `Over`.
    pub judged: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GoalDay {
    /// After today.
    Future,
    /// A past day with no screen time on any device: nothing was tracked, so it isn't judged.
    Untracked,
    /// Today, still at or under the limit.
    Today { used_ms: i64 },
    /// A past day at or under the limit.
    Met { used_ms: i64 },
    /// Over the limit, today included.
    Over { used_ms: i64 },
}

/// `days` and `previous` are the results of `queries` and `previous_queries`, in order.
pub fn report(
    monday: Date,
    today: Date,
    days: &[DayDetail],
    previous: &[DayDetail],
    goals: &[Goal],
) -> WeekReport {
    let mut devices: BTreeMap<&str, WeekDevice> = BTreeMap::new();
    for d in days.iter().flat_map(|day| &day.devices) {
        let entry = devices.entry(&d.device.id).or_insert_with(|| WeekDevice {
            device: d.device.clone(),
            total_ms: 0,
        });
        entry.device = d.device.clone();
        entry.total_ms += d.total_ms;
    }
    let mut devices: Vec<_> = devices.into_values().filter(|d| d.total_ms > 0).collect();
    devices.sort_by(|a, b| {
        (Reverse(a.total_ms), &a.device.id).cmp(&(Reverse(b.total_ms), &b.device.id))
    });

    let before = merge(previous, false);
    let mut items: Vec<_> = merge(days, false)
        .into_iter()
        .map(|(key, m)| {
            let mut ids: Vec<_> = m.ids.into_iter().collect();
            ids.sort_by(|a, b| (Reverse(a.1), &a.0).cmp(&(Reverse(b.1), &b.0)));
            WeekItem {
                previous_ms: before.get(&key).map_or(0, |p| p.total_ms),
                key,
                name: m.name,
                kind: m.kind,
                app_key: m.app_key,
                app_ids: ids.into_iter().map(|(id, _)| id).collect(),
                total_ms: m.total_ms,
                daily_ms: m.daily_ms,
            }
        })
        .collect();
    items.sort_by(|a, b| (Reverse(a.total_ms), &a.key).cmp(&(Reverse(b.total_ms), &b.key)));

    let sites = merge(days, true)
        .into_iter()
        .map(|(key, m)| WeekItem {
            key,
            name: m.name,
            kind: m.kind,
            app_key: m.app_key,
            app_ids: Vec::new(),
            total_ms: m.total_ms,
            previous_ms: 0,
            daily_ms: m.daily_ms,
        })
        .collect();

    let goals = goals
        .iter()
        .map(|goal| {
            let days: Vec<_> = days
                .iter()
                .enumerate()
                .map(|(i, day)| {
                    let date = step(monday, i as i32);
                    let items = day.devices.iter().flat_map(|d| &d.items);
                    let used_ms = match &goal.target {
                        GoalTarget::Total => day.wall_ms,
                        GoalTarget::App { app_key, .. } => items
                            .filter(|it| it.kind == ItemKind::App && it.app_key == *app_key)
                            .map(|it| it.total_ms)
                            .sum(),
                        GoalTarget::Site { domain } => {
                            let key = format!("site:{domain}");
                            items
                                .flat_map(|it| &it.children)
                                .filter(|it| it.key == key)
                                .map(|it| it.total_ms)
                                .sum()
                        }
                    };
                    let over = used_ms > goal.daily_limit_ms;
                    match (date.cmp(&today), over) {
                        (Ordering::Greater, _) => GoalDay::Future,
                        (Ordering::Less, _) if day.wall_ms == 0 => GoalDay::Untracked,
                        (Ordering::Equal, false) => GoalDay::Today { used_ms },
                        (_, false) => GoalDay::Met { used_ms },
                        (_, true) => GoalDay::Over { used_ms },
                    }
                })
                .collect();
            let count = |f: fn(&GoalDay) -> bool| days.iter().filter(|d| f(d)).count();
            let mut goal = goal.clone();
            if let GoalTarget::App { app_key, name } = &mut goal.target
                && let Some(item) = items
                    .iter()
                    .find(|item| item.kind == ItemKind::App && item.app_key == *app_key)
            {
                name.clone_from(&item.name);
            }
            GoalProgress {
                goal,
                met: count(|d| matches!(d, GoalDay::Met { .. })),
                judged: count(|d| matches!(d, GoalDay::Met { .. } | GoalDay::Over { .. })),
                days,
            }
        })
        .collect();

    let week: Vec<_> = days
        .iter()
        .enumerate()
        .map(|(i, d)| WeekDay {
            date: step(monday, i as i32),
            wall_ms: d.wall_ms,
            future: step(monday, i as i32) > today,
        })
        .collect();
    let wall_ms = days.iter().map(|d| d.wall_ms).sum();
    let recorded = week.iter().filter(|d| !d.future && d.wall_ms > 0).count() as i64;
    let previous_wall_ms = previous.iter().map(|d| d.wall_ms).sum();
    WeekReport {
        monday,
        current: (monday..=step(monday, 6)).contains(&today),
        daily_average_ms: if recorded == 0 { 0 } else { wall_ms / recorded },
        days: week,
        wall_ms,
        device_ms: days.iter().map(|d| d.device_ms).sum(),
        previous_wall_ms: (previous_wall_ms > 0).then_some(previous_wall_ms),
        items,
        sites,
        devices,
        goals,
    }
}

struct Merged {
    name: String,
    kind: ItemKind,
    app_key: String,
    /// Platform id to the time of the entries that list it.
    ids: BTreeMap<String, i64>,
    total_ms: i64,
    daily_ms: Vec<i64>,
}

/// Items by key, summed over every device and day. A later day's name wins.
fn merge(days: &[DayDetail], sites: bool) -> BTreeMap<String, Merged> {
    let mut merged: BTreeMap<String, Merged> = BTreeMap::new();
    for (i, day) in days.iter().enumerate() {
        for item in day.devices.iter().flat_map(|d| &d.items).flat_map(|i| {
            let items = if sites {
                i.children.as_slice()
            } else {
                std::slice::from_ref(i)
            };
            items.iter().filter(move |c| !sites || c.key != "site:")
        }) {
            let m = merged.entry(item.key.clone()).or_insert_with(|| Merged {
                name: String::new(),
                kind: item.kind,
                app_key: item.app_key.clone(),
                ids: BTreeMap::new(),
                total_ms: 0,
                daily_ms: vec![0; days.len()],
            });
            m.name.clone_from(&item.name);
            for id in &item.app_ids {
                *m.ids.entry(id.clone()).or_default() += item.total_ms;
            }
            m.total_ms += item.total_ms;
            m.daily_ms[i] += item.total_ms;
        }
    }
    merged
}

/// "Week of 26 October".
pub fn header(monday: Date) -> String {
    format!("Week of {} {}", monday.day(), month_name(monday))
}

/// The sentence under the headline, such as "6h 12m a day on average. 1h 5m more than last
/// week. Most on Wednesday." Empty for a week with no time.
pub fn sentence(report: &WeekReport) -> String {
    if report.wall_ms == 0 {
        return String::new();
    }
    let mut text = format!("{} a day on average.", duration(report.daily_average_ms));
    if let Some(previous) = report.previous_wall_ms {
        let delta = report.wall_ms - previous;
        let than = if report.current {
            "this time last week"
        } else {
            "last week"
        };
        if delta.abs() < 60_000 {
            text += &format!(" About the same as {than}.");
        } else {
            let more = if delta > 0 { "more" } else { "less" };
            text += &format!(" {} {more} than {than}.", duration(delta.abs()));
        }
    }
    if report.days.iter().filter(|d| d.wall_ms > 0).count() >= 2 {
        let (_, busiest) = report
            .days
            .iter()
            .enumerate()
            .max_by_key(|(i, d)| (d.wall_ms, Reverse(*i)))
            .expect("seven days");
        text += &format!(" Most on {}.", weekday_name(busiest.date));
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;
    use dwell_core::{DayItem, DeviceDay, Platform};
    use jiff::civil::date;

    fn ny() -> TimeZone {
        TimeZone::get("America/New_York").unwrap()
    }

    fn at(date: Date, h: i8, m: i8) -> Timestamp {
        date.at(h, m, 0, 0).to_zoned(ny()).unwrap().timestamp()
    }

    fn bounds(queries: &[DayQuery]) -> Vec<i64> {
        let mut edges: Vec<_> = queries.iter().map(|q| q.start_ms).collect();
        edges.push(queries.last().unwrap().end_ms);
        edges
    }

    #[test]
    fn monday_of_every_weekday_and_across_boundaries() {
        for day in 9..=15 {
            assert_eq!(monday(date(2026, 11, day)), date(2026, 11, 9));
        }
        assert_eq!(monday(date(2026, 3, 1)), date(2026, 2, 23));
        assert_eq!(monday(date(2027, 1, 1)), date(2026, 12, 28));
        assert_eq!(monday(date(2026, 5, 3)), date(2026, 4, 27));
    }

    #[test]
    fn queries_keep_short_and_long_days() {
        let spring = queries(date(2026, 3, 2), &ny());
        assert_eq!(
            bounds(&spring),
            [
                1772427600000,
                1772514000000,
                1772600400000,
                1772686800000,
                1772773200000,
                1772859600000,
                1772946000000,
                1773028800000
            ]
        );
        assert_eq!(spring[6].end_ms - spring[6].start_ms, 82_800_000);
        let autumn = queries(date(2026, 10, 26), &ny());
        assert_eq!(
            bounds(&autumn),
            [
                1792987200000,
                1793073600000,
                1793160000000,
                1793246400000,
                1793332800000,
                1793419200000,
                1793505600000,
                1793595600000
            ]
        );
        assert_eq!(autumn[6].end_ms - autumn[6].start_ms, 90_000_000);
    }

    #[test]
    fn previous_week_of_a_past_week_is_whole() {
        let now = at(date(2026, 12, 1), 9, 0);
        assert_eq!(
            previous_queries(date(2026, 11, 9), now, &ny()),
            queries(date(2026, 11, 2), &ny())
        );
    }

    #[test]
    fn previous_week_of_the_current_week_stops_at_the_clock() {
        let starts = [
            1792987200000,
            1793073600000,
            1793160000000,
            1793246400000,
            1793332800000,
            1793419200000,
            1793505600000,
        ];
        let wednesday = previous_queries(date(2026, 11, 2), at(date(2026, 11, 4), 14, 30), &ny());
        let ends = [
            1793073600000,
            1793160000000,
            1793212200000,
            starts[3],
            starts[4],
            starts[5],
            starts[6],
        ];
        for (i, q) in wednesday.iter().enumerate() {
            assert_eq!((q.start_ms, q.end_ms), (starts[i], ends[i]), "day {i}");
        }
        // Sunday 14:30 EST maps onto the 25-hour day, which started in EDT.
        let sunday = previous_queries(date(2026, 11, 2), at(date(2026, 11, 8), 14, 30), &ny());
        assert_eq!(sunday[5].end_ms, 1793505600000);
        assert_eq!(
            (sunday[6].start_ms, sunday[6].end_ms),
            (1793505600000, 1793561400000)
        );
    }

    fn item(key: &str, name: &str, ids: &[&str], total_ms: i64) -> DayItem {
        let (kind, app_key) = match key.split_once(':').unwrap() {
            ("app", k) => (ItemKind::App, k),
            _ => (ItemKind::Site, ""),
        };
        DayItem {
            key: key.into(),
            name: name.into(),
            kind,
            app_key: app_key.into(),
            app_ids: ids.iter().map(|s| s.to_string()).collect(),
            total_ms,
            sessions: vec![],
            children: Vec::new(),
        }
    }

    fn device(id: &str, name: &str, last_seen_ms: i64, items: Vec<DayItem>) -> DeviceDay {
        DeviceDay {
            device: DeviceInfo {
                id: id.into(),
                name: name.into(),
                platform: Platform::Macos,
                last_seen_ms,
            },
            total_ms: items.iter().map(|i| i.total_ms).sum(),
            items,
        }
    }

    fn day(wall_ms: i64, devices: Vec<DeviceDay>) -> DayDetail {
        DayDetail {
            start_ms: 0,
            end_ms: 0,
            wall_ms,
            device_ms: devices.iter().map(|d| d.total_ms).sum(),
            devices,
        }
    }

    fn sample() -> (Vec<DayDetail>, Vec<DayDetail>) {
        let empty = || day(0, vec![]);
        let days = vec![
            day(
                5_400_000,
                vec![
                    device(
                        "a",
                        "Old Mac",
                        1,
                        vec![
                            DayItem {
                                children: vec![item(
                                    "site:github.com",
                                    "github.com",
                                    &[],
                                    1_200_000,
                                )],
                                ..item("app:chrome", "Chrome", &["com.google.Chrome"], 4_800_000)
                            },
                            item("app:code", "Code", &["z.code", "a.code"], 60_000),
                        ],
                    ),
                    device(
                        "b",
                        "Desk",
                        5,
                        vec![
                            item("app:chrome", "Chrome", &["chrome.exe"], 1_800_000),
                            item("app:zed", "Zed", &[], 60_000),
                        ],
                    ),
                ],
            ),
            empty(),
            day(
                3_000_000,
                vec![device(
                    "a",
                    "Mac",
                    9,
                    vec![DayItem {
                        children: vec![item("site:github.com", "github.com", &[], 2_400_000)],
                        ..item(
                            "app:chrome",
                            "Google Chrome",
                            &["com.google.Chrome"],
                            3_000_000,
                        )
                    }],
                )],
            ),
            empty(),
            empty(),
            empty(),
            empty(),
        ];
        let previous = vec![
            day(
                1_800_000,
                vec![device(
                    "a",
                    "Mac",
                    1,
                    vec![DayItem {
                        children: vec![item("site:github.com", "github.com", &[], 600_000)],
                        ..item("app:chrome", "Chrome", &[], 1_800_000)
                    }],
                )],
            ),
            day(
                3_600_000,
                vec![device(
                    "a",
                    "Mac",
                    2,
                    vec![
                        item("app:chrome", "Chrome", &[], 600_000),
                        item("app:gone", "Gone", &[], 3_000_000),
                    ],
                )],
            ),
            empty(),
            empty(),
            empty(),
            empty(),
            empty(),
        ];
        (days, previous)
    }

    fn goal(target: GoalTarget, daily_limit_ms: i64) -> Goal {
        Goal {
            target,
            daily_limit_ms,
        }
    }

    #[test]
    fn report_merges_devices_days_and_the_previous_week() {
        let (days, previous) = sample();
        let r = report(date(2026, 11, 9), date(2026, 11, 11), &days, &previous, &[]);
        assert_eq!(r.monday, date(2026, 11, 9));
        assert_eq!(
            r.days.iter().map(|d| d.future).collect::<Vec<_>>(),
            [false, false, false, true, true, true, true]
        );
        assert_eq!(r.days[2].date, date(2026, 11, 11));
        assert_eq!(r.days[2].wall_ms, 3_000_000);
        assert_eq!(r.wall_ms, 8_400_000);
        assert_eq!(r.device_ms, 9_720_000);
        assert_eq!(r.previous_wall_ms, Some(5_400_000));
        // Tuesday has no time and the rest of the week is ahead: two days count.
        assert_eq!(r.daily_average_ms, 4_200_000);

        let items: Vec<_> = r
            .items
            .iter()
            .map(|i| (i.key.as_str(), i.name.as_str(), i.total_ms, i.previous_ms))
            .collect();
        assert_eq!(
            items,
            [
                ("app:chrome", "Google Chrome", 9_600_000, 2_400_000),
                ("app:code", "Code", 60_000, 0),
                ("app:zed", "Zed", 60_000, 0),
            ]
        );
        assert_eq!(r.items[0].app_ids, ["com.google.Chrome", "chrome.exe"]);
        assert_eq!(r.items[0].daily_ms, [6_600_000, 0, 3_000_000, 0, 0, 0, 0]);
        assert!(r.items.iter().all(|i| i.kind == ItemKind::App));
        assert_eq!(r.items[1].app_ids, ["a.code", "z.code"]);
        assert_eq!(r.sites[0].total_ms, 3_600_000);

        let devices: Vec<_> = r
            .devices
            .iter()
            .map(|d| {
                (
                    d.device.id.as_str(),
                    d.device.name.as_str(),
                    d.device.last_seen_ms,
                    d.total_ms,
                )
            })
            .collect();
        assert_eq!(
            devices,
            [("a", "Mac", 9, 7_860_000), ("b", "Desk", 5, 1_860_000)]
        );
    }

    #[test]
    fn report_without_a_comparison_week() {
        let (days, _) = sample();
        let none = vec![day(0, vec![]); 7];
        let r = report(date(2026, 11, 9), date(2026, 11, 15), &days, &none, &[]);
        assert_eq!(r.previous_wall_ms, None);
        assert!(r.days.iter().all(|d| !d.future));
        assert_eq!(r.items[0].previous_ms, 0);
        assert_eq!(
            report(date(2026, 11, 9), date(2026, 11, 15), &none, &none, &[]).daily_average_ms,
            0
        );
    }

    #[test]
    fn goals_are_judged_per_day() {
        let (days, previous) = sample();
        let goals = [
            goal(GoalTarget::Total, 4_000_000),
            goal(
                GoalTarget::App {
                    app_key: "chrome".into(),
                    name: "Chrome".into(),
                },
                3_600_000,
            ),
            goal(
                GoalTarget::Site {
                    domain: "github.com".into(),
                },
                2_000_000,
            ),
            goal(
                GoalTarget::App {
                    app_key: "code".into(),
                    name: "Code".into(),
                },
                60_000,
            ),
        ];
        let r = report(
            date(2026, 11, 9),
            date(2026, 11, 11),
            &days,
            &previous,
            &goals,
        );
        let future = [GoalDay::Future; 4];
        let expect = |head: [GoalDay; 3]| [&head[..], &future[..]].concat();
        assert_eq!(
            r.goals[0].days,
            expect([
                GoalDay::Over { used_ms: 5_400_000 },
                GoalDay::Untracked,
                GoalDay::Today { used_ms: 3_000_000 },
            ])
        );
        assert_eq!((r.goals[0].met, r.goals[0].judged), (0, 1));
        assert_eq!(
            r.goals[1].days,
            expect([
                GoalDay::Over { used_ms: 6_600_000 },
                GoalDay::Untracked,
                GoalDay::Today { used_ms: 3_000_000 },
            ])
        );
        assert_eq!((r.goals[1].met, r.goals[1].judged), (0, 1));
        assert_eq!(
            r.goals[2].days,
            expect([
                GoalDay::Met { used_ms: 1_200_000 },
                GoalDay::Untracked,
                GoalDay::Over { used_ms: 2_400_000 },
            ])
        );
        assert_eq!((r.goals[2].met, r.goals[2].judged), (1, 2));
        assert_eq!(
            r.goals[3].days,
            expect([
                GoalDay::Met { used_ms: 60_000 },
                GoalDay::Untracked,
                GoalDay::Today { used_ms: 0 },
            ])
        );
        assert_eq!(r.goals[3].goal, goals[3]);
        assert_eq!((r.goals[3].met, r.goals[3].judged), (1, 1));
    }

    #[test]
    fn site_goals_and_candidates_sum_children_across_browsers_and_devices() {
        let mut chrome = item("app:chrome", "Chrome", &[], 120_000);
        chrome.children = vec![
            item("site:example.org", "example.org", &[], 90_000),
            item("site:", "Other", &[], 30_000),
        ];
        let mut firefox = item("app:firefox", "Firefox", &[], 80_000);
        firefox.children = vec![item("site:example.org", "example.org", &[], 80_000)];
        let mut phone = chrome.clone();
        phone.total_ms = 20_000;
        phone.children.truncate(1);
        phone.children[0].total_ms = 20_000;
        let days = vec![day(
            200_000,
            vec![
                device("a", "Mac", 0, vec![chrome, firefox]),
                device("b", "Phone", 0, vec![phone]),
            ],
        )];
        let goals = [
            goal(
                GoalTarget::Site {
                    domain: "example.org".into(),
                },
                180_000,
            ),
            goal(
                GoalTarget::App {
                    app_key: "chrome".into(),
                    name: "Chrome".into(),
                },
                150_000,
            ),
        ];
        let r = report(date(2026, 11, 9), date(2026, 11, 10), &days, &[], &goals);
        assert_eq!(
            r.items
                .iter()
                .map(|i| (&*i.key, i.total_ms))
                .collect::<Vec<_>>(),
            [("app:chrome", 140_000), ("app:firefox", 80_000)]
        );
        assert_eq!(r.goals[0].days, [GoalDay::Over { used_ms: 190_000 }]);
        assert_eq!(r.goals[1].days, [GoalDay::Met { used_ms: 140_000 }]);
        assert_eq!(r.sites.len(), 1);
        assert_eq!(
            (&*r.sites[0].key, r.sites[0].total_ms),
            ("site:example.org", 190_000)
        );
        for candidates in [
            crate::ui::goals::candidates(&[], &days[0]),
            crate::ui::goals::week_candidates(&[], &r),
        ] {
            let site = candidates.iter().find(|c| matches!(&c.goal.target, GoalTarget::Site { domain } if domain == "example.org")).unwrap();
            assert_eq!(site.spent_ms, 190_000);
            assert!(!candidates.iter().any(|c| matches!(&c.goal.target, GoalTarget::Site { domain } if domain.is_empty() || domain == "Other")));
        }
    }

    #[test]
    fn header_names_the_monday() {
        assert_eq!(header(date(2026, 10, 26)), "Week of 26 October");
        assert_eq!(header(date(2026, 3, 2)), "Week of 2 March");
    }

    fn week(walls: [i64; 7], future_from: usize, previous: Option<i64>) -> WeekReport {
        let monday = date(2026, 11, 9);
        WeekReport {
            monday,
            current: future_from < 7,
            days: walls
                .iter()
                .enumerate()
                .map(|(i, &wall_ms)| WeekDay {
                    date: step(monday, i as i32),
                    wall_ms,
                    future: i >= future_from,
                })
                .collect(),
            wall_ms: walls.iter().sum(),
            device_ms: 0,
            previous_wall_ms: previous,
            daily_average_ms: walls.iter().filter(|w| **w > 0).sum::<i64>()
                / walls.iter().filter(|w| **w > 0).count().max(1) as i64,
            items: vec![],
            sites: vec![],
            devices: vec![],
            goals: vec![],
        }
    }

    #[test]
    fn sentence_reads_like_the_design() {
        let (days, previous) = sample();
        let r = report(date(2026, 11, 9), date(2026, 11, 11), &days, &previous, &[]);
        assert_eq!(
            sentence(&r),
            "1h 10m a day on average. 50m more than this time last week. Most on Monday."
        );
        let sunday = report(date(2026, 11, 9), date(2026, 11, 15), &days, &previous, &[]);
        assert!(sunday.current, "Sunday is still inside the week");
        assert!(sentence(&sunday).contains("than this time last week."));
        let h = 3_600_000;
        assert_eq!(sentence(&week([0; 7], 7, Some(h))), "");
        assert_eq!(
            sentence(&week([h, 0, 0, 0, 0, 0, 0], 7, None)),
            "1h a day on average."
        );
        assert_eq!(
            sentence(&week([h, h, 0, 0, 0, 0, 0], 7, Some(2 * h + 30_000))),
            "1h a day on average. About the same as last week. Most on Monday."
        );
        assert_eq!(
            sentence(&week([h, h, 0, 0, 0, 0, 0], 7, Some(3 * h))),
            "1h a day on average. 1h less than last week. Most on Monday."
        );
        assert_eq!(
            sentence(&week([h, h, 0, 0, 0, 0, 0], 3, Some(2 * h))),
            "1h a day on average. About the same as this time last week. Most on Monday."
        );
        assert_eq!(
            sentence(&week([0, h, 2 * h, 0, 0, 0, 0], 7, None)),
            "1h 30m a day on average. Most on Wednesday."
        );
    }
}
