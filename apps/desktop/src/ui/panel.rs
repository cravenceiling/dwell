//! The menu bar's compact summary. Linux registers it for scene renders too.

use crate::app::Shared;
use crate::breaks::State;
use crate::day;
use crate::format::duration;
use crate::layout::{self, Rect};
use crate::palette::Palette;
use crate::sync::{self, SyncView, Trigger};
use crate::ui::dash_view::Page;
use crate::ui::look_away::{MAGENTA, VIOLET};
use crate::ui::treemap::{self, Look};
use crate::ui::{bg, font, kit, settings, strip};
use dwell_core::{AppUsage, DayDetail, SummaryQuery};
use jiff::Timestamp;
use jiff::civil::Date;
use rune::{Cx, El, Key, KeyEvent, TextStyle, Tx, col, el, oklch, row, text};
use std::cmp::Ordering;
use std::f32::consts::FRAC_PI_2;
use std::sync::Arc;

pub const SIZE: (f32, f32) = (300.0, 418.0);
const PAD: f32 = 14.0;
const MAP_H: f32 = 110.0;
/// The look-away card and the gap above it; the map takes this height when breaks are off.
const CARD_H: f32 = 44.0;

pub struct TodaySummary {
    pub detail: DayDetail,
    /// Ranked across devices.
    pub apps: Vec<AppUsage>,
}

pub fn summary(shared: &Shared, date: Date) -> Result<TodaySummary, String> {
    let q = day::query(date, &shared.tz);
    let detail = shared
        .store
        .day(q.clone())
        .map_err(|e| crate::format::error("load today's total", &e))?;
    let summary = shared
        .store
        .summary(SummaryQuery {
            start_ms: q.start_ms,
            end_ms: q.end_ms,
            bucket_ms: 3_600_000,
            device_id: None,
        })
        .map_err(|e| crate::format::error("load today's apps", &e))?;
    Ok(TodaySummary {
        detail,
        apps: summary.apps,
    })
}

pub struct Today {
    pub date: Date,
    pub summary: TodaySummary,
    /// The same weekday's mean up to this time of day, as the dashboard reads it.
    pub usual_ms: Option<i64>,
    pub palette: Palette,
}

/// Today, its usual total and its colours. Blocking: callers run it off the event loop.
pub fn read(shared: &Shared) -> Result<Today, String> {
    let tz = &shared.tz;
    let now = if shared.demo {
        crate::demo::now(tz)
    } else {
        Timestamp::now()
    };
    let date = now.to_zoned(tz.clone()).date();
    let summary = summary(shared, date)?;
    let history = day::usual_queries(date, now, tz)
        .into_iter()
        .map(|q| shared.store.day(q))
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| crate::format::error("read the usual day", &e))?;
    let palette = Palette::build(&summary.detail, &shared.icons, shared.demo, || {});
    Ok(Today {
        date,
        usual_ms: day::usual_total(&history),
        palette,
        summary,
    })
}

pub struct Panel {
    pub shared: Arc<Shared>,
    pub today: Option<Today>,
    pub sync: SyncView,
    pub generation: u64,
}

impl Panel {
    pub fn new(shared: Arc<Shared>) -> Panel {
        Panel {
            shared,
            today: None,
            sync: SyncView::default(),
            generation: 0,
        }
    }

    pub fn refresh(&mut self, _tx: &mut Tx) -> bool {
        let Some(ui) = self.shared.ui.get() else {
            return false;
        };
        self.generation += 1;
        let generation = self.generation;
        let shared = self.shared.clone();
        crate::jobs::spawn(
            ui.panel.clone(),
            move || read(&shared),
            move |p, result, _| {
                if generation != p.generation {
                    return false;
                }
                match result {
                    Ok(today) => {
                        p.today = Some(today);
                        true
                    }
                    Err(_) => false,
                }
            },
        );
        false
    }

    pub fn on_key(&mut self, ev: &KeyEvent, tx: &mut Tx) -> bool {
        if ev.key == Key::Escape {
            tx.close_window();
            true
        } else if ev.is_command('q') {
            eprintln!("dwell: quit requested by panel keyboard");
            tx.quit();
            true
        } else {
            false
        }
    }
}

fn open_dashboard(p: &mut Panel, tx: &mut Tx) {
    tx.close_window();
    if let Some(ui) = p.shared.ui.get() {
        ui.dash.update_if(|d, tx| d.refresh(tx));
        ui.dash.open();
    }
}

/// The chip beside the total, and how today compares with usual.
pub fn vs_usual(total_ms: i64, usual_ms: Option<i64>) -> Option<(String, Ordering)> {
    let delta = total_ms - usual_ms?;
    Some(if delta.abs() < 60_000 {
        ("≈ usual".into(), Ordering::Equal)
    } else if delta > 0 {
        (format!("▲ {} vs usual", duration(delta)), Ordering::Greater)
    } else {
        (format!("▼ {} vs usual", duration(-delta)), Ordering::Less)
    })
}

/// The look-away card: its words, the minutes left if counting, and how full its bar is. None
/// while breaks are off.
pub fn countdown(
    state: State,
    every_ms: i64,
    now_ms: i64,
) -> Option<(&'static str, Option<String>, f32)> {
    let filled = |since_ms: i64, at_ms: i64| {
        ((at_ms - since_ms) as f32 / every_ms.max(1) as f32).clamp(0.0, 1.0)
    };
    // Whole minutes, rounded up, so the card never says 0m: the break ticker can take a second
    // to swap Counting for Breaking.
    let minutes = |left_ms: i64| duration((left_ms.max(1) + 59_999) / 60_000 * 60_000);
    match state {
        State::Off => None,
        State::Waiting => Some(("Look away in", Some(minutes(every_ms)), 0.0)),
        State::Counting { since_ms } => Some((
            "Look away in",
            Some(minutes(every_ms - (now_ms - since_ms))),
            filled(since_ms, now_ms),
        )),
        State::Paused { since_ms, at_ms } => Some(("Breaks paused", None, filled(since_ms, at_ms))),
        State::Breaking { .. } => Some(("On a break", None, 1.0)),
    }
}

/// Up to six tiles, the smallest folded into Other past that, squarified into `w` by `h`.
fn tiles(today: &Today, w: f32, h: f32, dark: bool) -> Vec<El> {
    const GAP: f64 = 3.0;
    let apps = &today.summary.apps;
    let shown = if apps.len() > 6 { 5 } else { apps.len() };
    let mut items: Vec<(String, &str, i64)> = apps[..shown]
        .iter()
        .map(|a| {
            (
                format!("app:{}", a.app_key),
                a.app_name.as_str(),
                a.total_ms,
            )
        })
        .collect();
    if shown < apps.len() {
        items.push((
            "other".into(),
            "Other",
            apps[shown..].iter().map(|a| a.total_ms).sum(),
        ));
    }
    items.sort_by_key(|i| std::cmp::Reverse(i.2));
    let rects = layout::squarify(
        &items.iter().map(|i| i.2 as f64).collect::<Vec<_>>(),
        Rect::new(0.0, 0.0, f64::from(w), f64::from(h)).inset(-GAP),
    );
    items
        .into_iter()
        .zip(rects)
        .enumerate()
        .map(|(i, ((key, name, total_ms), rect))| {
            let r = rect.inset(GAP);
            let (x, y) = (r.x.round() as f32, r.y.round() as f32);
            let w = (r.x + r.w).round() as f32 - x;
            let h = (r.y + r.h).round() as f32 - y;
            let style = today.palette.style(&key, dark);
            let ink = treemap::color(style.ink);
            let look = Look {
                fill: style.base,
                ink: style.ink,
            };
            let tile = el()
                .key(format!("panel-tile-{i}"))
                .absolute(x, y)
                .size(w, h);
            let mut tile = treemap::paint(
                tile,
                look,
                6f32.min(w / 3.0).min(h / 3.0),
                false,
                false,
                dark,
            );
            let dur = duration(total_ms);
            // Name and duration at full then small size, else the name alone, else nothing.
            let tiers = [(7.0, 12.5, 11.5), (6.0, 11.0, 10.5)];
            let fit = [true, false].into_iter().find_map(|both| {
                tiers.into_iter().find_map(|(pad, name_pt, dur_pt)| {
                    let name_font = TextStyle::new(name_pt, 650.0);
                    let dur_font = TextStyle::new(dur_pt, 500.0);
                    let (nw, nh) = rune::text::measure(name, &[], name_font, None);
                    let (dw, dh) = rune::text::measure(&dur, &[], dur_font, None);
                    let (tw, th) = if both {
                        (nw.max(dw), nh + dh)
                    } else {
                        (nw, nh)
                    };
                    (w - 2.0 * pad >= tw && h - 2.0 * pad + 4.0 >= th).then_some((
                        pad,
                        name_font,
                        nh,
                        both.then_some(dur_font),
                    ))
                })
            });
            if let Some((pad, name_font, nh, dur_font)) = fit {
                tile = tile.child(
                    text(name)
                        .font(name_font)
                        .color(ink)
                        .absolute(pad, pad - 2.0),
                );
                if let Some(dur_font) = dur_font {
                    tile = tile.child(
                        text(dur)
                            .font(dur_font)
                            .color(ink.alpha(0.86))
                            .absolute(pad, pad - 2.0 + nh),
                    );
                }
            }
            tile
        })
        .collect()
}

pub fn view(s: &Panel, cx: &mut Cx<Panel>) -> El {
    let dark = cx.system_dark();
    let k = kit(dark);
    let page = Page::of(dark);
    let tz = &s.shared.tz;
    let width = SIZE.0 - 2.0 * PAD;
    let now_ms = if s.shared.demo {
        crate::demo::now(tz).as_millisecond()
    } else {
        cx.unix_ms()
    };
    let today = s.today.as_ref();

    let label = today.map_or_else(
        || "Today".to_owned(),
        |t| {
            format!(
                "Today · {} {} {}",
                &day::weekday_name(t.date)[..3],
                t.date.day(),
                &day::month_name(t.date)[..3]
            )
        },
    );
    let total_ms = today.map_or(0, |t| t.summary.detail.wall_ms);
    let chip = today
        .and_then(|t| vs_usual(total_ms, t.usual_ms))
        .map(|(words, order)| {
            let ink = match (order, dark) {
                (Ordering::Greater, true) => oklch(0.80, 0.15, 55.0),
                (Ordering::Greater, false) => oklch(0.55, 0.17, 45.0),
                (Ordering::Less, true) => oklch(0.82, 0.17, 150.0),
                (Ordering::Less, false) => oklch(0.50, 0.14, 150.0),
                (Ordering::Equal, _) => k.c.text_muted,
            };
            row()
                .key("panel-usual")
                .h(22.0)
                .px(8.0)
                .center_y()
                .radius(6.0)
                .fill(if order.is_eq() {
                    k.c.layer_02
                } else {
                    ink.alpha(0.16)
                })
                .child(text(words).font(TextStyle::new(11.5, 600.0)).color(ink))
        });
    let header = col()
        .w_full()
        .gap(2.0)
        .child(
            text(label)
                .key("panel-date")
                .font(font::LABEL)
                .color(k.c.text_muted),
        )
        .child(
            row()
                .w_full()
                .gap(10.0)
                .center_y()
                .child(
                    text(duration(total_ms))
                        .key("total")
                        .font(TextStyle::new(30.0, 650.0))
                        .color(k.c.text_base),
                )
                .children(chip),
        );

    let breaks = s.shared.breaks.lock().unwrap();
    let card = countdown(breaks.state, breaks.every_ms(), now_ms);
    if !s.shared.demo {
        match breaks.state {
            State::Off => {}
            State::Counting { since_ms } => {
                // Wake when the rounded-up minutes left next drop.
                let left_ms = breaks.every_ms() - (now_ms - since_ms);
                cx.wake_at_unix(now_ms + (left_ms - 1).rem_euclid(60_000) + 1);
            }
            // Leaving these states sends the panel nothing, so poll at the collector's 5s tick.
            _ => cx.wake_at_unix(now_ms + 5_000),
        }
    }
    drop(breaks);
    let card = card.map(|(words, minutes, filled)| {
        row()
            .key("panel-breaks")
            .w_full()
            .h(CARD_H - 10.0)
            .px(12.0)
            .gap(12.0)
            .center_y()
            .radius(8.0)
            .fill(k.c.layer_02)
            .child(
                row()
                    .gap(4.0)
                    .child(text(words).font(font::LABEL).color(k.c.text_muted))
                    .children(minutes.map(|m| {
                        text(m)
                            .key("panel-breaks-left")
                            .font(TextStyle::new(12.0, 700.0))
                            .color(k.c.text_base)
                    })),
            )
            .child(
                el().grow(1.0)
                    .h(4.0)
                    .radius(2.0)
                    .fill(k.c.text_base.alpha(0.1))
                    .child(
                        el().w_frac(filled)
                            .h(4.0)
                            .radius(2.0)
                            .linear_gradient(FRAC_PI_2, [(0.0, VIOLET), (1.0, MAGENTA)]),
                    ),
            )
    });
    let map_h = if card.is_some() {
        MAP_H
    } else {
        MAP_H + CARD_H
    };
    let map = el()
        .key("panel-map")
        .role("button")
        .label("Today's apps")
        .description("Opens the dashboard")
        .focusable(true)
        .w_full()
        .h(map_h)
        .press_scale(0.985)
        .on_press(open_dashboard);
    let map = match today {
        Some(t) if !t.summary.apps.is_empty() => map.children(tiles(t, width, map_h, dark)),
        _ => map.radius(6.0).fill(page.track),
    };

    let menu = |label: &str| {
        row()
            .w_full()
            .h(28.0)
            .px(8.0)
            .center_y()
            .radius(5.0)
            .role("button")
            .label(label)
            .focusable(true)
            .hover(k.c.hover)
            .press(k.c.pressed)
            .child(text(label).font(font::BODY).color(k.c.text_base))
    };
    let configured = s.sync.configured;
    let mut sync_row = menu(if s.sync.running {
        "Syncing…"
    } else {
        "Sync Now"
    })
    .key("panel-sync")
    .disabled(!configured || s.sync.running)
    .on_press(|p: &mut Panel| sync::run(&p.shared, Trigger::Manual));
    if !configured {
        sync_row = sync_row.help("Set up sync in the dashboard's settings");
    }
    if s.sync.running {
        sync_row = sync_row
            .child(el().grow(1.0))
            .child(rune_kit::Loader::new().size(12.0).build(k));
    }
    let quit = if cfg!(target_os = "macos") {
        "⌘Q"
    } else {
        "Ctrl+Q"
    };
    col()
        .key("panel")
        .w_full()
        .h_full()
        .fill(bg(dark))
        .radius(12.0)
        .child(
            col()
                .w_full()
                .px(PAD)
                .pt(PAD)
                .pb(12.0)
                .gap(10.0)
                .child(header.mb(2.0))
                .child(map)
                .child(match today {
                    Some(t) => strip::today(&t.summary.detail, &t.palette, now_ms, width, tz, dark),
                    None => el().h(26.0),
                })
                .children(card),
        )
        .child(el().w_full().h(1.0).fill(k.c.border_weak))
        .child(
            col()
                .w_full()
                .padding(6.0)
                .child(
                    menu("Open Dashboard")
                        .key("panel-open")
                        .on_press(open_dashboard),
                )
                .child(sync_row)
                .child(menu("Settings…").key("panel-settings").on_press(
                    |p: &mut Panel, tx: &mut Tx| {
                        tx.close_window();
                        if let Some(ui) = p.shared.ui.get() {
                            ui.dash
                                .update(|d, tx| settings::open(d, settings::Section::General, tx));
                            ui.dash.open();
                        }
                    },
                ))
                .child(el().w_full().h(1.0).my(4.0).fill(k.c.border_weak))
                .child(
                    menu("Quit Dwell")
                        .key("panel-quit")
                        .child(el().grow(1.0))
                        .child(text(quit).font(font::LABEL).color(k.c.text_faint))
                        .on_press(|_: &mut Panel, tx: &mut Tx| {
                            eprintln!("dwell: quit requested by panel Quit button");
                            tx.quit();
                        }),
                ),
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{demo::Demo, icons};
    use rune::{Color, Env, Runtime};
    use std::sync::{Mutex, OnceLock};

    fn scene(name: &str) -> fn(&mut Panel) {
        crate::scenes::PANEL
            .iter()
            .find(|(n, _)| *n == name)
            .unwrap()
            .1
    }

    fn shared() -> Arc<Shared> {
        let tz = jiff::tz::TimeZone::UTC;
        Arc::new(Shared {
            store: Arc::new(Demo::with_timezone(tz.clone())),
            demo: true,
            tz,
            icons: icons::Seeds::default(),
            sync: Mutex::default(),
            breaks: Mutex::default(),
            break_count: Default::default(),
            ui: OnceLock::new(),
        })
    }

    #[test]
    fn demo_read_ranks_every_app_and_compares_with_the_usual_wednesday() {
        let today = read(&shared()).unwrap();
        assert_eq!(today.date, jiff::civil::date(2026, 10, 28));
        assert_eq!(today.summary.detail.wall_ms, 49_800_000);
        assert_eq!(today.usual_ms, Some(46_980_000));
        assert_eq!(
            today
                .summary
                .apps
                .iter()
                .map(|app| app.app_name.as_str())
                .collect::<Vec<_>>(),
            [
                "Xcode",
                "Chrome",
                "Instagram",
                "YouTube",
                "Messages",
                "Visual Studio Code",
                "Slack",
                "Mail",
                "Terminal"
            ]
        );
    }

    #[test]
    fn usual_chip_says_which_way_and_by_how_much() {
        assert_eq!(
            vs_usual(49_800_000, Some(46_980_000)),
            Some(("▲ 47m vs usual".into(), Ordering::Greater))
        );
        assert_eq!(
            vs_usual(10_800_000, Some(12_000_000)),
            Some(("▼ 20m vs usual".into(), Ordering::Less))
        );
        assert_eq!(
            vs_usual(10_859_999, Some(10_800_000)),
            Some(("≈ usual".into(), Ordering::Equal))
        );
        assert_eq!(vs_usual(10_800_000, None), None);
    }

    #[test]
    fn countdown_rounds_minutes_up_and_fills_toward_the_break() {
        let every = 1_200_000;
        let now = 10_000_000;
        let counting = |left_ms: i64| State::Counting {
            since_ms: now - (every - left_ms),
        };
        assert_eq!(
            countdown(counting(720_000), every, now),
            Some(("Look away in", Some("12m".into()), 0.4))
        );
        assert_eq!(
            countdown(counting(690_000), every, now).unwrap().1,
            Some("12m".into())
        );
        assert_eq!(
            countdown(counting(30_000), every, now).unwrap().1,
            Some("1m".into())
        );
        assert_eq!(
            countdown(counting(0), every, now).unwrap().1,
            Some("1m".into())
        );
        assert_eq!(
            countdown(State::Waiting, every, now),
            Some(("Look away in", Some("20m".into()), 0.0))
        );
        assert_eq!(
            countdown(
                State::Paused {
                    since_ms: 0,
                    at_ms: 300_000
                },
                every,
                now
            ),
            Some(("Breaks paused", None, 0.25))
        );
        assert_eq!(
            countdown(State::Breaking { until_ms: now }, every, now),
            Some(("On a break", None, 1.0))
        );
        assert_eq!(countdown(State::Off, every, now), None);
    }

    fn texts(rt: &Runtime<Panel>) -> Vec<String> {
        rt.elements()
            .iter()
            .filter_map(|e| e.text.clone())
            .collect()
    }

    fn rect(rt: &Runtime<Panel>, key: &str) -> Option<[f32; 4]> {
        rt.elements()
            .iter()
            .find(|e| e.key.as_deref() == Some(key))
            .map(|e| e.rect)
    }

    #[test]
    fn scene_shows_chip_tiles_strip_and_countdown_in_both_themes() {
        for dark in [true, false] {
            let mut panel = Panel::new(shared());
            scene("panel")(&mut panel);
            let mut rt = Runtime::new(panel, view, SIZE, Env::new(dark, 2.0));
            rt.frame(0.0);
            let texts = texts(&rt);
            assert_eq!(
                &texts[..3],
                ["Today · Wed 28 Oct", "13h 50m", "▲ 47m vs usual"]
            );
            // Tiles past these three depend on the platform's font widths.
            assert_eq!(
                &texts[3..9],
                ["Xcode", "6h 5m", "Chrome", "2h 29m", "Other", "2h 1m"]
            );
            let quit = if cfg!(target_os = "macos") {
                "⌘Q"
            } else {
                "Ctrl+Q"
            };
            assert_eq!(
                &texts[texts.len() - 7..],
                [
                    "Look away in",
                    "12m",
                    "Open Dashboard",
                    "Sync Now",
                    "Settings…",
                    "Quit Dwell",
                    quit
                ]
            );
            let elements = rt.elements();
            let ink = |name: &str| {
                elements
                    .iter()
                    .find(|e| e.text.as_deref() == Some(name))
                    .unwrap()
                    .text_color
            };
            assert_eq!(ink("Xcode"), Some(Color::WHITE));
            assert_eq!(ink("Chrome"), Some(Color::BLACK));
            let map = rect(&rt, "panel-map").unwrap();
            assert_eq!(map[3], MAP_H);
            assert!(rect(&rt, "panel-now").is_some());
            let quit = rect(&rt, "panel-quit").unwrap();
            assert!(quit[1] + quit[3] <= SIZE.1 - 6.0, "{quit:?}");
        }
    }

    #[test]
    fn breaks_off_hides_the_card_and_grows_the_map() {
        let mut panel = Panel::new(shared());
        scene("panel-no-breaks")(&mut panel);
        let mut rt = Runtime::new(panel, view, SIZE, Env::new(true, 2.0));
        rt.frame(0.0);
        assert!(rect(&rt, "panel-breaks").is_none());
        assert_eq!(rect(&rt, "panel-map").unwrap()[3], MAP_H + CARD_H);
    }
}
