//! The dashboard view: header, day navigation, headline, sentence, breadcrumbs, banners, the
//! treemap and the overlays (menu, About, onboarding, settings, goals, the hover card).

use crate::format::duration;
use crate::palette::{Palette, TileStyle};
use crate::platform::{self, Pref};
use crate::sync::{self, Trigger};
use crate::ui::cells::{self, MapLayout, Measure};
use crate::ui::dash::{Dash, Drill, Loaded, Mode, Overlay};
use crate::ui::treemap::{self, color};
use crate::ui::{bg, details, goals, kit, settings, strip, week_view};
use crate::{day, palette, stats, week};
use rune::{
    Chord, Color, Cx, El, Icon, Shadow, TextStyle, Transition, Tx, col, el, icon, oklch, row, text,
};
use rune_kit::{Button, ButtonVariant, Menu, MenuItem, Placement};
use std::f32::consts::PI;

/// Page colours for direction B's tiles: a faintly violet near-black or near-white.
pub struct Page {
    pub bg: Color,
    pub text: Color,
    pub sub: Color,
    pub faint: Color,
    pub track: Color,
    pub hover: Color,
    pub panel: Color,
    pub surface: Color,
    pub border: Color,
}

impl Page {
    pub fn of(dark: bool) -> Page {
        if dark {
            Page {
                bg: bg(dark),
                text: color(palette::page_ink(dark)),
                sub: color(palette::secondary_ink(dark)),
                faint: oklch(0.60, 0.01, 285.0),
                track: Color::WHITE.alpha(0.06),
                hover: Color::WHITE.alpha(0.08),
                panel: oklch(0.205, 0.013, 285.0),
                surface: oklch(0.235, 0.014, 285.0),
                border: Color::WHITE.alpha(0.08),
            }
        } else {
            Page {
                bg: bg(dark),
                text: color(palette::page_ink(dark)),
                sub: color(palette::secondary_ink(dark)),
                faint: oklch(0.56, 0.01, 285.0),
                track: Color::BLACK.alpha(0.06),
                hover: Color::BLACK.alpha(0.05),
                panel: Color::WHITE,
                surface: Color::WHITE,
                border: Color::BLACK.alpha(0.08),
            }
        }
    }
}

/// An item's icon, `size` points square: the app's own icon once found, else its first letter
/// on its colour.
pub(crate) fn item_icon(key: &str, name: &str, palette: &Palette, size: f32, dark: bool) -> El {
    match palette.icon(key) {
        Some(pixels) => el().size(size, size).pixels(pixels),
        None => letter_tile(name, palette.style(key, dark), size),
    }
}

/// Inset like an app icon's artwork, so letters and icons line up in one column.
pub(crate) fn letter_tile(name: &str, style: TileStyle, size: f32) -> El {
    let ink = if style.ink == crate::colors::Rgb::WHITE {
        Color::WHITE
    } else {
        Color::BLACK
    };
    let tile = size * 0.84;
    el().size(size, size).center().child(
        el().size(tile, tile)
            .radius(size * 0.24)
            .fill(color(style.base))
            .center()
            .child(
                text(
                    name.chars()
                        .next()
                        .map_or_else(|| "?".into(), |c| c.to_uppercase().to_string()),
                )
                .font(TextStyle::new(size * 0.46, 650.0))
                .color(ink),
            ),
    )
}

/// The accent fill (Xcode's jewel azure) for primary buttons.
pub(crate) fn accent(e: El) -> El {
    e.fill(oklch(0.53, 0.189, 262.0)).box_shadow(Shadow {
        y: 1.0,
        color: Color::WHITE.alpha(0.3),
        inset: true,
        ..Shadow::default()
    })
}

const fn svg(name: &'static str, body: &'static str) -> Icon {
    Icon {
        name,
        view: 16.0,
        body,
    }
}
static PREV: Icon = svg(
    "dwell-prev",
    r#"<path d="M10 3.5L5.5 8L10 12.5" stroke="currentColor" stroke-width="1.6" fill="none" stroke-linecap="round" stroke-linejoin="round"/>"#,
);
static NEXT: Icon = svg(
    "dwell-next",
    r#"<path d="M6 3.5L10.5 8L6 12.5" stroke="currentColor" stroke-width="1.6" fill="none" stroke-linecap="round" stroke-linejoin="round"/>"#,
);
static MORE: Icon = svg(
    "dwell-more",
    r#"<circle cx="3.5" cy="8" r="1.4" fill="currentColor"/><circle cx="8" cy="8" r="1.4" fill="currentColor"/><circle cx="12.5" cy="8" r="1.4" fill="currentColor"/>"#,
);
pub(crate) static HOURGLASS: Icon = svg(
    "dwell-hourglass",
    r#"<path d="M4 2h8M4 14h8M5 2c0 3 3 4 3 6s-3 3-3 6M11 2c0 3-3 4-3 6s3 3 3 6" stroke="currentColor" stroke-width="1.3" fill="none" stroke-linecap="round" stroke-linejoin="round"/>"#,
);

fn measure(t: &str, pt: f32, weight: f32) -> (f32, f32) {
    rune::text::measure(t, &[], TextStyle::new(pt, weight), None)
}

pub fn view(s: &Dash, cx: &mut Cx<Dash>) -> El {
    let dark = cx.system_dark();
    let k = kit(dark);
    cx.reduced_motion(s.force_reduced || cx.system_reduced_motion());
    let page = Page::of(dark);
    let [map_w, map_h] = cx.layout_size("map").unwrap_or([1224.0, 520.0]);
    let measure: Measure = &measure;
    let day_loaded = s.loaded().filter(|_| s.mode == Mode::Day);
    let layout = day_loaded.map_or_else(MapLayout::default, |l| {
        cells::layout(
            &l.detail,
            &s.drill,
            &l.palette,
            [map_w, map_h],
            dark,
            measure,
        )
    });
    let mut layer = Vec::new();
    let mut base = col()
        .key("root")
        .w_full()
        .h_full()
        .fill(page.bg)
        .px(28.0)
        .pt(14.0)
        .pb(20.0)
        .child(header(s, &page, k, leading(cx), &mut layer));
    if let Some(e) = &s.error {
        base = base.child(banner(e, &page));
    }
    base = match s.mode {
        Mode::Day => match s.loaded() {
            None => base.children(loading(&page)),
            Some(l) => base.children(body(s, l, &layout, map_w, &page, dark)),
        },
        Mode::Week => match s.week_loaded() {
            None => base.children(week_view::loading(&page)),
            Some(w) => base.children(week_view::body(s, w, &page, dark)),
        },
    };
    let mut overlays = layer;
    if let Some(card) = treemap::popover(s, &layout, map_w, dark) {
        overlays.push(card);
    }
    match s.overlay {
        Overlay::About => overlays.push(modal("about", about(&page), &page)),
        Overlay::Onboarding => overlays.push(modal("onboarding", onboarding(&page), &page)),
        Overlay::Settings => {
            let mut popups = Vec::new();
            overlays.push(settings::view(s, k, &mut popups));
            overlays.extend(popups);
        }
        Overlay::Goals => goals::view(s, &page, k, &mut overlays),
        Overlay::None | Overlay::Menu => {}
    }
    if let Some(domain) = &s.confirm_filter {
        let domain = domain.clone();
        overlays.push(el().key("filter-scrim").w_full().h_full().absolute(0.0, 0.0).center()
            .fill(Color::BLACK.alpha(0.45)).modal(false, |d: &mut Dash| d.confirm_filter = None)
            .child(col().key("confirm-filter").role("dialog").label("Never record this site")
                .w(420.0).padding(24.0).gap(16.0).radius(14.0).fill(k.c.layer_01)
                .child(text(format!("Never record {domain}?" )).font(crate::ui::font::TITLE).color(k.c.text_base).wrap().w_full())
                .child(text("Dwell removes this site's name and its subdomains from history on all your devices, and deletes goals for them. Time still counts for the browser. This can't be undone.")
                    .font(crate::ui::font::BODY).color(page.sub).wrap().w_full())
                .child(row().w_full().gap(8.0).child(el().grow(1.0))
                    .child(Button::new("Cancel").on_press(|d: &mut Dash| d.confirm_filter = None).build(k).key("cancel-filter"))
                    .child(Button::new("Never Record").variant(ButtonVariant::Danger)
                        .disabled(s.settings.filter_busy)
                        .on_press(move |d: &mut Dash, tx: &mut Tx| settings::change_filter(d, format!("https://{domain}"), true, tx)).build(k)
                        .fill(k.c.danger.bg).border(1.0, k.c.danger.border).key("confirm-hide-site")))));
    }
    rune_kit::root(base, overlays)
}

pub(crate) fn icon_button(key: &str, glyph: &'static Icon, label: &str, page: &Page) -> El {
    el().key(key)
        .role("button")
        .label(label)
        .focusable(true)
        .size(30.0, 30.0)
        .center()
        .radius(8.0)
        .hover(page.hover)
        .press(page.track)
        .child(icon(glyph, 16.0).color(page.text))
}

/// Points the header leaves at its start for the macOS traffic lights, past the root's padding.
/// Rune's headless runs report an inset on Linux too, where the native frame holds the buttons.
fn leading(cx: &Cx<Dash>) -> f32 {
    if cfg!(target_os = "macos") {
        (cx.titlebar_inset() + 16.0 - 28.0).max(0.0)
    } else {
        0.0
    }
}

fn header(s: &Dash, page: &Page, k: &rune_kit::Kit, leading: f32, layer: &mut Vec<El>) -> El {
    let today = day::today(&s.shared.tz);
    let weekly = s.mode == Mode::Week;
    let (unit, title, at_today, back) = if weekly {
        let (this, shown) = (week::monday(today), week::monday(s.selected));
        let weeks = shown.until(this).map_or(0, |span| span.get_days() / 7);
        ("week", week::header(shown), shown >= this, weeks)
    } else {
        let days = s.selected.until(today).map_or(0, |span| span.get_days());
        (
            "day",
            day::header_date(s.selected),
            s.selected >= today,
            days,
        )
    };
    let step = move |d: &mut Dash, by: i32, tx: &mut rune::Tx| {
        if weekly {
            d.step_week(by, tx);
        } else {
            d.step_day(by, tx);
        }
    };
    let prev = icon_button(
        &format!("{unit}-prev"),
        &PREV,
        &format!("Previous {unit}"),
        page,
    )
    .help(format!("Previous {unit} ({})", chord_label("mod+left")))
    .on_press(move |d: &mut Dash, tx: &mut Tx| step(d, -1, tx));
    let mut next = icon_button(
        &format!("{unit}-next"),
        &NEXT,
        &format!("Next {unit}"),
        page,
    )
    .help(format!("Next {unit} ({})", chord_label("mod+right")));
    next = if at_today {
        next.disabled(true).opacity(0.3)
    } else {
        next.on_press(move |d: &mut Dash, tx: &mut Tx| step(d, 1, tx))
    };
    let mut bar = row()
        .key("header")
        .w_full()
        .h(36.0)
        .pl(leading)
        .center_y()
        .gap(2.0)
        .child(mode_switch(s.mode, page))
        .child(prev.ml(12.0))
        .child(
            text(title)
                .key("date")
                .font(TextStyle::new(15.0, 600.0))
                .color(page.text)
                .px(6.0),
        )
        .child(next);
    if !at_today {
        let label = if weekly { "This week" } else { "Today" };
        bar = bar.child(
            chip(&format!("{unit}-today"), label, page)
                .ml(8.0)
                .on_press(move |d: &mut Dash, tx: &mut Tx| step(d, back, tx)),
        );
    }
    bar = bar.child(el().h_full().grow(1.0).window_drag());
    if s.shared.demo {
        bar = bar.child(
            text("Demo data")
                .key("demo-badge")
                .font(TextStyle::new(11.5, 600.0))
                .color(page.sub)
                .px(8.0)
                .py(3.0)
                .radius(6.0)
                .border(1.0, page.border)
                .mr(8.0),
        );
    }
    let trigger = icon_button("menu-button", &MORE, "Main menu", page).on_press(|d: &mut Dash| {
        d.overlay = if d.overlay == Overlay::Menu {
            Overlay::None
        } else {
            Overlay::Menu
        };
    });
    let sync = &s.settings.sync;
    let menu = Menu::new("main")
        .trigger(trigger)
        .open(s.overlay == Overlay::Menu)
        .placement(Placement::BottomEnd)
        .min_width(200.0)
        .on_close(|d: &mut Dash| d.overlay = Overlay::None)
        .item(
            MenuItem::new(if sync.running {
                "Syncing…"
            } else {
                "Sync Now"
            })
            .disabled(!sync.configured || sync.running)
            .on_select(|d: &mut Dash| {
                d.overlay = Overlay::None;
                sync::run(&d.shared, Trigger::Manual);
            }),
        )
        .item(MenuItem::new("Goals…").on_select(goals::open))
        .item(
            MenuItem::new("Settings…")
                .shortcut(chord_label("mod+comma"))
                .on_select_tx(|d: &mut Dash, tx| settings::open(d, settings::Section::General, tx)),
        )
        .separator()
        .item(MenuItem::new("About Dwell").on_select(|d: &mut Dash| d.overlay = Overlay::About))
        .item(
            MenuItem::new("Quit Dwell")
                .shortcut(chord_label("mod+q"))
                .on_select_tx(|_: &mut Dash, tx| {
                    eprintln!("dwell: quit requested by dashboard menu");
                    tx.quit();
                }),
        )
        .build(k, layer);
    bar.child(menu)
}

/// "Day | Week": a radio group, the chosen segment raised in the accent.
fn mode_switch(mode: Mode, page: &Page) -> El {
    let segment = |key: &str, label: &str, this: Mode| {
        let on = mode == this;
        let seg = text(label.to_owned())
            .key(key.to_owned())
            .role("radio")
            .label(label.to_owned())
            .checked(on)
            .focusable(true)
            .focus_selected(on)
            .font(TextStyle::new(12.5, 600.0))
            .px(12.0)
            .py(4.0)
            .radius(7.0);
        if on {
            accent(seg).color(Color::WHITE)
        } else {
            seg.color(page.sub)
                .hover(page.hover)
                .on_press(move |d: &mut Dash, tx: &mut Tx| d.set_mode(this, tx))
        }
    };
    row()
        .key("mode")
        .role("radiogroup")
        .label("View")
        .focus_group()
        .padding(2.0)
        .gap(2.0)
        .radius(9.0)
        .fill(page.track)
        .child(segment("mode-day", "Day", Mode::Day))
        .child(segment("mode-week", "Week", Mode::Week))
}

fn chord_label(s: &str) -> String {
    Chord::parse(s).map(|c| c.label()).unwrap_or_default()
}

pub(crate) fn chip(key: &str, label: &str, page: &Page) -> El {
    text(label)
        .key(key)
        .role("button")
        .focusable(true)
        .font(TextStyle::new(12.5, 600.0))
        .color(page.text)
        .px(10.0)
        .py(4.0)
        .radius(999.0)
        .fill(page.track)
        .hover(page.hover)
}

fn banner(message: &str, page: &Page) -> El {
    let warn = oklch(0.80, 0.16, 75.0);
    row()
        .key("banner")
        .role("alert")
        .label(message.to_owned())
        .w_full()
        .mt(12.0)
        .px(14.0)
        .py(10.0)
        .gap(12.0)
        .center_y()
        .radius(10.0)
        .fill(warn.alpha(0.12))
        .border(1.0, warn.alpha(0.35))
        .transition(Transition::opacity())
        .child(el().size(8.0, 8.0).radius(4.0).fill(warn))
        .child(
            text(message.to_owned())
                .font(TextStyle::new(13.0, 500.0))
                .color(page.text)
                .wrap()
                .grow(1.0),
        )
        .child(
            button("retry", "Try again", false, page).on_press(|d: &mut Dash, tx: &mut Tx| {
                d.refresh(tx);
            }),
        )
}

pub(crate) fn button(key: &str, label: &str, primary: bool, page: &Page) -> El {
    let e = text(label)
        .key(key)
        .role("button")
        .focusable(true)
        .font(TextStyle::new(13.0, 600.0))
        .px(14.0)
        .py(7.0)
        .radius(8.0)
        .press_scale(0.97);
    if primary {
        accent(e).color(Color::WHITE)
    } else {
        e.color(page.text).fill(page.track).hover(page.hover)
    }
}

/// What the headline, sentence and breadcrumbs read for the current drill.
struct Focus<'a> {
    total_ms: i64,
    sentence: String,
    crumbs: Vec<(&'static str, String, Option<Drill>)>,
    loaded: &'a Loaded,
}

fn focus<'a>(s: &Dash, l: &'a Loaded) -> Focus<'a> {
    let d = &l.detail;
    let tz = &s.shared.tz;
    let device = |id: &str| d.devices.iter().find(|v| v.device.id == id);
    let day_focus = |crumbs| Focus {
        total_ms: d.wall_ms,
        sentence: stats::day_sentence(d, l.usual_ms, day::weekday_name(s.selected), tz),
        crumbs,
        loaded: l,
    };
    match &s.drill {
        Drill::Day => day_focus(Vec::new()),
        Drill::Device(id) => match device(id) {
            Some(v) => Focus {
                total_ms: v.total_ms,
                sentence: stats::device_sentence(v, d.end_ms, tz),
                crumbs: vec![
                    ("crumb-day", "All devices".into(), Some(Drill::Day)),
                    ("crumb-device", v.device.name.clone(), None),
                ],
                loaded: l,
            },
            None => day_focus(Vec::new()),
        },
        Drill::Item { device: id, key } => {
            match device(id).and_then(|v| day::item(v, key).map(|i| (v, i))) {
                Some((v, item)) => {
                    let crumbs = vec![
                        ("crumb-day", "All devices".into(), Some(Drill::Day)),
                        (
                            "crumb-device",
                            v.device.name.clone(),
                            Some(Drill::Device(id.clone())),
                        ),
                        ("crumb-item", item.name.clone(), None),
                    ];
                    Focus {
                        total_ms: item.total_ms,
                        sentence: stats::item_sentence(item, &v.device.name, d.end_ms, tz),
                        crumbs,
                        loaded: l,
                    }
                }
                None => day_focus(Vec::new()),
            }
        }
    }
}

fn crumbs(list: Vec<(&'static str, String, Option<Drill>)>, page: &Page) -> El {
    let mut r = row()
        .key("crumbs")
        .role("navigation")
        .label("Breadcrumbs")
        .gap(4.0)
        .center_y()
        .mt(14.0)
        .ml(-6.0);
    let last = list.len().saturating_sub(1);
    for (i, (key, name, target)) in list.into_iter().enumerate() {
        let t = text(name.clone())
            .key(key)
            .font(TextStyle::new(13.0, 600.0))
            .px(6.0)
            .py(3.0)
            .radius(6.0);
        r = r.child(match target {
            Some(drill) => t
                .role("link")
                .label(name)
                .focusable(true)
                .focus_return("map")
                .color(page.sub)
                .hover(page.hover)
                .on_press(move |d: &mut Dash, tx: &mut Tx| d.drill_to(drill.clone(), tx)),
            None => t.key(format!("{key}-current")).color(page.text),
        });
        if i < last {
            r = r.child(icon(&NEXT, 11.0).color(page.faint));
        }
    }
    r
}

fn body(s: &Dash, l: &Loaded, layout: &MapLayout, map_w: f32, page: &Page, dark: bool) -> Vec<El> {
    let f = focus(s, l);
    let mut out = Vec::new();
    let drilled = !f.crumbs.is_empty();
    if drilled {
        out.push(crumbs(f.crumbs, page));
    }
    out.push(
        text(duration(f.total_ms))
            .key("headline")
            .role("heading")
            .label(format!(
                "{} of screen time",
                day::accessible_duration(f.total_ms)
            ))
            .font(TextStyle::new(46.0, 720.0))
            .color(page.text)
            .mt(if drilled { 6.0 } else { 22.0 }),
    );
    let empty = f.loaded.detail.wall_ms == 0;
    let mut line = row()
        .key("sentence-row")
        .gap(10.0)
        .center_y()
        .mt(2.0)
        .child(
            text(f.sentence)
                .key("sentence")
                .font(TextStyle::new(14.0, 450.0))
                .color(page.sub),
        );
    if s.drill == Drill::Day && !empty {
        line = line.child(
            row()
                .key("details-toggle")
                .role("button")
                .label("Details")
                .focusable(true)
                .expanded(s.details_open)
                .gap(3.0)
                .center_y()
                .px(6.0)
                .py(2.0)
                .radius(6.0)
                .hover(page.hover)
                .on_press(|d: &mut Dash| d.details_open = !d.details_open)
                .child(
                    icon(&NEXT, 12.0)
                        .color(page.text)
                        .rotate(if s.details_open { PI / 2.0 } else { 0.0 }),
                )
                .child(
                    text("Details")
                        .font(TextStyle::new(13.5, 600.0))
                        .color(page.text),
                ),
        );
    }
    out.push(line);
    if s.details_open && s.drill == Drill::Day && !empty {
        out.push(
            el().mt(12.0)
                .w_full()
                .child(details::details(l, &s.shared.tz, dark)),
        );
    }
    if empty {
        out.push(empty_state(
            "No screen time recorded",
            "Nothing was recorded for this day.",
            page,
        ));
        return out;
    }
    out.push(
        el().key("map-area")
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .mt(if drilled { 16.0 } else { 22.0 })
            .child(treemap::map(s, layout, dark)),
    );
    let hot = treemap::hot(s).and_then(|id| layout.cells.iter().find(|c| &c.id == id));
    out.push(el().mt(14.0).w_full().child(strip::strip(
        l,
        &s.drill,
        hot,
        map_w,
        &s.shared.tz,
        dark,
    )));
    out
}

pub(crate) fn empty_state(title: &str, detail: &str, page: &Page) -> El {
    col()
        .key("empty")
        .role("group")
        .label(title.to_owned())
        .w_full()
        .grow(1.0)
        .center()
        .gap(8.0)
        .child(
            el().size(64.0, 64.0)
                .radius(18.0)
                .center()
                .fill(page.track)
                .child(icon(&HOURGLASS, 30.0).color(page.sub)),
        )
        .child(
            text(title.to_owned())
                .font(TextStyle::new(18.0, 650.0))
                .color(page.text)
                .mt(6.0),
        )
        .child(
            text(detail.to_owned())
                .font(TextStyle::new(13.5, 450.0))
                .color(page.sub),
        )
}

fn loading(page: &Page) -> Vec<El> {
    let block = |key: &str, w: f32, h: f32| el().key(key).size(w, h).radius(8.0).fill(page.track);
    vec![
        block("loading-headline", 190.0, 44.0).mt(24.0),
        block("loading-sentence", 380.0, 14.0).mt(12.0),
        row()
            .key("loading")
            .role("progressbar")
            .label("Loading the day")
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .mt(22.0)
            .gap(8.0)
            .child(el().grow(3.0).h_full().radius(10.0).fill(page.track))
            .child(
                col()
                    .grow(2.0)
                    .h_full()
                    .gap(8.0)
                    .child(el().w_full().grow(3.0).radius(10.0).fill(page.track))
                    .child(el().w_full().grow(2.0).radius(10.0).fill(page.track)),
            ),
    ]
}

/// A dimmed scrim with a centred card; a click outside or Escape closes it.
pub(crate) fn modal(key: &str, card: El, page: &Page) -> El {
    el().key(format!("{key}-scrim"))
        .w_full()
        .h_full()
        .absolute(0.0, 0.0)
        .center()
        .fill(Color::BLACK.alpha(0.4))
        .transition(Transition::opacity())
        .modal(true, |d: &mut Dash| d.overlay = Overlay::None)
        .child(
            card.key(key.to_owned())
                .role("dialog")
                .padding(28.0)
                .gap(10.0)
                .radius(16.0)
                .fill(page.surface)
                .border(1.0, page.border)
                .shadow(18.0, 48.0, Color::BLACK.alpha(0.35))
                .transition(Transition::opacity().combined(Transition::scale(0.96))),
        )
}

fn glyph() -> El {
    static IMAGE: std::sync::LazyLock<rune::Image> = std::sync::LazyLock::new(|| {
        let image = rune::ImageCache::new(std::sync::Arc::new(|| {})).svg(
            include_bytes!("../../icon/dwell.svg").as_slice(),
            56.0,
            2.0,
        );
        image.wait().expect("embedded app icon");
        image
    });
    el().size(56.0, 56.0).radius(14.0).pixels(IMAGE.pixels())
}

fn about(page: &Page) -> El {
    col()
        .label("About Dwell")
        .w(380.0)
        .items_center()
        .child(glyph())
        .child(
            text("Dwell")
                .font(TextStyle::new(22.0, 720.0))
                .color(page.text)
                .mt(6.0),
        )
        .child(
            text(format!("Version {}", env!("CARGO_PKG_VERSION")))
                .font(TextStyle::new(13.0, 500.0))
                .color(page.sub),
        )
        .child(
            text("Screen time across all your devices, synced end-to-end encrypted.")
                .font(TextStyle::new(13.5, 450.0))
                .color(page.text)
                .wrap()
                .align(rune::Align::Center)
                .mt(6.0),
        )
        .child(
            text("MIT License · The Dwell contributors")
                .font(TextStyle::new(12.0, 450.0))
                .color(page.faint),
        )
        .child(
            button("about-close", "Close", true, page)
                .default_button()
                .mt(10.0)
                .on_press(|d: &mut Dash| d.overlay = Overlay::None),
        )
}

fn onboarding(page: &Page) -> El {
    let noun = platform::DEVICE_NOUN;
    let step = |title: &str, detail: String, hue: f32| {
        row()
            .gap(12.0)
            .items_start()
            .child(
                el().size(10.0, 10.0)
                    .radius(5.0)
                    .mt(5.0)
                    .fill(oklch(0.7, 0.17, hue)),
            )
            .child(
                col()
                    .grow(1.0)
                    .gap(2.0)
                    .child(
                        text(title.to_owned())
                            .font(TextStyle::new(14.0, 650.0))
                            .color(page.text),
                    )
                    .child(
                        text(detail)
                            .font(TextStyle::new(13.0, 450.0))
                            .color(page.sub)
                            .wrap(),
                    ),
            )
    };
    col()
        .label("Welcome to Dwell")
        .w(480.0)
        .gap(14.0)
        .child(glyph())
        .child(text("Welcome to Dwell").font(TextStyle::new(22.0, 720.0)).color(page.text))
        .child(
            text(format!(
                "Dwell records which app and website are in front of you, on this {noun} and your other devices. It stores app names, website domains, times and this {noun}'s name. It never stores page addresses, page titles or window titles."
            ))
            .font(TextStyle::new(13.5, 450.0))
            .color(page.text)
            .wrap(),
        )
        .child(step(
            "Websites",
            format!("The system asks once per browser the first time you use Chrome or another Chromium browser on this {noun}. Safari sites are off until you turn them on in Settings. Firefox needs the Dwell extension."),
            258.0,
        ))
        .children(cfg!(target_os = "macos").then(|| step(
            "Breaks",
            "Turn on look-away reminders in Settings: every 20 minutes Dwell dims your screens for 20 seconds so your eyes can rest.".into(),
            150.0,
        )))
        .child(step(
            "Sync",
            "End-to-end encrypted. Set it up later from Settings in the dashboard.".into(),
            330.0,
        ))
        .child(
            row().w_full().mt(6.0).child(el().grow(1.0)).child(
                button("onboarding-done", "Get Started", true, page)
                    .default_button()
                    .on_press(|d: &mut Dash| {
                        platform::write_pref(Pref::OnboardingDone, true);
                        d.overlay = Overlay::None;
                    }),
            ),
        )
}
