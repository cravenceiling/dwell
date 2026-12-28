//! Solid jewel fills, whole-day Oklab separation and uniform hover depth.

use crate::colors::{self, Lch, Rgb, cusp, lch, max_chroma};
use crate::icons::{Icon, Seeds};
use dwell_core::{DayDetail, ItemKind};
use std::collections::HashMap;
use std::sync::OnceLock;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TileStyle {
    pub base: Rgb,
    pub ink: Rgb,
    pub dim_fill: Rgb,
    pub dim_ink: Rgb,
}

impl TileStyle {
    pub fn from_base(base: Lch, dark: bool) -> Self {
        let (dim_fill, dim_ink) = dim(base, dark);
        Self {
            base: base.rgb(),
            ink: base.rgb().ink(),
            dim_fill,
            dim_ink,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Palette {
    /// Per item key, `[dark, light]`. Normal fills match; dimmed fills and ink follow the page.
    pub styles: HashMap<String, [TileStyle; 2]>,
    /// Per item key, the apps whose icon was found. Demo data has none, so its screenshots don't
    /// depend on the apps installed.
    pub icons: HashMap<String, Icon>,
}

impl Palette {
    /// `on_seed` runs on a lookup worker when an icon colour this build lacked arrives.
    pub fn build(
        detail: &DayDetail,
        seeds: &Seeds,
        demo: bool,
        on_seed: impl Fn() + Clone + Send + 'static,
    ) -> Palette {
        let mut ranked = HashMap::new();
        for item in detail
            .devices
            .iter()
            .flat_map(|d| &d.items)
            .flat_map(|i| std::iter::once(i).chain(&i.children))
        {
            let entry = ranked.entry(item.key.clone()).or_insert((0, item));
            entry.0 += item.total_ms;
        }
        let mut ranked: Vec<_> = ranked.into_iter().collect();
        ranked.sort_by(|a, b| b.1.0.cmp(&a.1.0).then(a.0.cmp(&b.0)));
        let mut icons = HashMap::new();
        let candidates: Vec<_> = ranked
            .into_iter()
            .map(|(key, (_, item))| {
                let seed = if demo {
                    crate::demo::color_seed(item)
                } else if item.kind == ItemKind::Site {
                    colors::hashed(&key)
                } else {
                    match seeds.get_or_spawn(&item.app_key, &item.app_ids, on_seed.clone()) {
                        Some(found) => {
                            if let Some(icon) = found.icon {
                                icons.insert(key.clone(), icon);
                            }
                            found.seed
                        }
                        None => colors::hashed(&key),
                    }
                };
                (key, candidates(seed))
            })
            // Other is synthesized by layout; precompute it so views never search its gamut.
            .chain(std::iter::once((
                "other".into(),
                candidates(colors::hashed("other")),
            )))
            .collect();
        Palette {
            styles: colors::separate(candidates)
                .into_iter()
                .map(|(key, base)| {
                    (
                        key,
                        [
                            TileStyle::from_base(base, true),
                            TileStyle::from_base(base, false),
                        ],
                    )
                })
                .collect(),
            icons,
        }
    }

    pub fn icon(&self, key: &str) -> Option<&rune::Pixels> {
        self.icons.get(key).map(|i| &*i.0)
    }

    pub fn style(&self, key: &str, dark: bool) -> TileStyle {
        self.styles.get(key).map_or_else(
            || TileStyle::from_base(candidates(colors::hashed(key))[0], dark),
            |styles| styles[usize::from(!dark)],
        )
    }

    pub fn fill(&self, key: &str, dark: bool) -> Rgb {
        self.style(key, dark).base
    }
}

pub fn page(dark: bool) -> Rgb {
    if dark {
        lch(0.17, 0.012, 285.)
    } else {
        lch(0.97, 0.006, 285.)
    }
    .rgb()
}

pub fn page_ink(dark: bool) -> Rgb {
    if dark {
        lch(0.96, 0.005, 285.)
    } else {
        lch(0.18, 0.01, 285.)
    }
    .rgb()
}

pub fn secondary_ink(dark: bool) -> Rgb {
    if dark {
        lch(0.72, 0.01, 285.)
    } else {
        lch(0.48, 0.01, 285.)
    }
    .rgb()
}

const ANCHORS: [f64; 12] = [
    22., 45., 78., 132., 158., 192., 232., 258., 280., 304., 330., 354.,
];

fn b_deep(h: f64) -> Option<Lch> {
    // Deep orange through olive reads as brown, so those hues always use the bright variant.
    if (35.0..115.0).contains(&h.rem_euclid(360.)) {
        return None;
    }
    let mut l = 0.60_f64.min(cusp(h).0);
    while l > 0.40 {
        let c = (max_chroma(l, h) * 0.96).min(0.26);
        if lch(l, c, h).rgb().contrast(Rgb::WHITE) >= 4.6 {
            return (c >= 0.16).then_some(lch(l, c, h));
        }
        l -= 0.01;
    }
    None
}

fn b_bright(h: f64) -> Lch {
    let mut l = cusp(h).0.clamp(0.74, 0.82);
    loop {
        let c = (max_chroma(l, h) * 0.95).min(0.24);
        if lch(l, c, h).rgb().contrast(Rgb::BLACK) >= 4.6 || l > 0.95 {
            return lch(l, c, h);
        }
        l += 0.01;
    }
}

pub fn candidates(seed: Lch) -> Vec<Lch> {
    if seed.c < 0.03 {
        return vec![
            lch(0.50, 0.08, 268.),
            lch(0.50, 0.075, 205.),
            lch(0.74, 0.07, 268.),
        ];
    }
    let h = seed.h.rem_euclid(360.);
    let distance = |a: f64| ((a - h + 540.) % 360. - 180.).abs();
    let i = (0..ANCHORS.len())
        .min_by(|&i, &j| distance(ANCHORS[i]).total_cmp(&distance(ANCHORS[j])))
        .unwrap();
    let clockwise = ((h - ANCHORS[i] + 540.) % 360. - 180.) >= 0.;
    static CACHE: [[OnceLock<Vec<Lch>>; 2]; ANCHORS.len()] =
        [const { [const { OnceLock::new() }; 2] }; ANCHORS.len()];
    CACHE[i][usize::from(clockwise)]
        .get_or_init(|| {
            let toward = if clockwise { 1 } else { 11 };
            let order = [i, (i + toward) % 12, (i + 12 - toward) % 12];
            let primary = |k: usize| b_deep(ANCHORS[k]).unwrap_or_else(|| b_bright(ANCHORS[k]));
            let alt = |k: usize| b_deep(ANCHORS[k]).map(|_| b_bright(ANCHORS[k]));
            let mut out = vec![primary(order[0])];
            out.extend(alt(order[0]));
            out.extend([primary(order[1]), primary(order[2])]);
            out.extend(alt(order[1]));
            out.extend(alt(order[2]));
            out
        })
        .clone()
}

/// Non-hovered tiles keep their hue but switch to the page's ink at a shared depth.
pub fn dim(color: Lch, dark: bool) -> (Rgb, Rgb) {
    if dark {
        (
            lch(
                0.30 + (color.l - 0.6) * 0.08,
                (color.c * 0.35).min(0.06),
                color.h,
            )
            .rgb(),
            Rgb::WHITE,
        )
    } else {
        (
            lch(
                0.92 + (color.l - 0.6) * 0.05,
                (color.c * 0.30).min(0.045),
                color.h,
            )
            .rgb(),
            Rgb::BLACK,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::icons::Found;
    use crate::{day, demo::Demo};
    use dwell_core::DayItem;
    use jiff::{civil::date, tz::TimeZone};

    fn hex(rgb: Rgb) -> u32 {
        let [r, g, b] = [rgb.r, rgb.g, rgb.b].map(|v| (v * 255.).round() as u32);
        r << 16 | g << 8 | b
    }

    #[test]
    fn exact_jewel_demo_fills_and_ink_in_both_themes() {
        let tz = TimeZone::UTC;
        let detail = Demo::with_timezone(tz.clone()).day(day::query(date(2026, 10, 28), &tz));
        let palette = Palette::build(&detail, &Seeds::default(), true, || {});
        for (key, fill, ink) in [
            ("app:com.apple.dt.Xcode", 0x0f6ee6, Rgb::WHITE),
            ("app:instagram", 0xdb1787, Rgb::WHITE),
            ("app:youtube", 0xe61939, Rgb::WHITE),
            ("site:github.com", 0x506191, Rgb::WHITE),
            ("app:com.apple.MobileSMS", 0x77acfb, Rgb::BLACK),
            ("app:vscode", 0x2ddfda, Rgb::BLACK),
            ("app:slack", 0xca18c3, Rgb::WHITE),
            ("site:youtube.com", 0xfb807f, Rgb::BLACK),
            ("site:news.ycombinator.com", 0xfb864d, Rgb::BLACK),
            ("app:com.apple.mail", 0x532dec, Rgb::WHITE),
            ("app:com.apple.Terminal", 0x206f78, Rgb::WHITE),
            ("app:chrome", 0xf9b225, Rgb::BLACK),
        ] {
            for dark in [true, false] {
                let style = palette.style(key, dark);
                assert_eq!(hex(style.base), fill, "{key}, dark={dark}");
                assert_eq!(style.ink, ink);
                assert_eq!(style.dim_ink, if dark { Rgb::WHITE } else { Rgb::BLACK });
                assert!(style.base.contrast(style.ink) >= 4.6, "{key}");
                assert!(style.dim_fill.contrast(style.dim_ink) >= 10.9, "{key}");
            }
        }
        assert_eq!(palette.styles.len(), 14);
        let github = palette.style("site:github.com", true).base.lch();
        let terminal = palette.style("app:com.apple.Terminal", true).base.lch();
        assert!((colors::ok_distance(github, terminal) - 0.0811).abs() < 0.0001);
    }

    /// `candidates` and `separate` as they were before memoizing and pre-fitting.
    fn original(seeds: Vec<(String, Lch)>) -> HashMap<String, Lch> {
        let old_candidates = |seed: Lch| {
            if seed.c < 0.03 {
                return candidates(seed);
            }
            let h = seed.h.rem_euclid(360.);
            let distance = |a: f64| ((a - h + 540.) % 360. - 180.).abs();
            let i = (0..ANCHORS.len())
                .min_by(|&i, &j| distance(ANCHORS[i]).total_cmp(&distance(ANCHORS[j])))
                .unwrap();
            let toward = if ((h - ANCHORS[i] + 540.) % 360. - 180.) >= 0. {
                1
            } else {
                11
            };
            let order = [i, (i + toward) % 12, (i + 12 - toward) % 12];
            let primary = |k: usize| b_deep(ANCHORS[k]).unwrap_or_else(|| b_bright(ANCHORS[k]));
            let alt = |k: usize| b_deep(ANCHORS[k]).map(|_| b_bright(ANCHORS[k]));
            let mut out = vec![primary(order[0])];
            out.extend(alt(order[0]));
            out.extend([primary(order[1]), primary(order[2])]);
            out.extend(alt(order[1]));
            out.extend(alt(order[2]));
            out
        };
        let mut placed: Vec<Lch> = Vec::new();
        let mut result = HashMap::new();
        for (key, seed) in seeds {
            let candidates = old_candidates(seed);
            let score = |candidate: &Lch| {
                placed
                    .iter()
                    .map(|p| colors::ok_distance(*candidate, *p))
                    .fold(9., f64::min)
            };
            let pick = candidates
                .iter()
                .find(|c| score(c) >= 0.10)
                .copied()
                .unwrap_or_else(|| {
                    *candidates
                        .iter()
                        .max_by(|a, b| score(a).total_cmp(&score(b)))
                        .unwrap()
                });
            placed.push(pick);
            result.insert(key, pick);
        }
        result
    }

    #[test]
    fn large_palette_matches_original_algorithm() {
        let tz = TimeZone::UTC;
        let mut detail = Demo::with_timezone(tz.clone()).day(day::query(date(2026, 10, 28), &tz));
        detail.devices.truncate(1);
        let items = &mut detail.devices[0].items;
        let mut browser = items.iter().find(|i| i.name == "Chrome").unwrap().clone();
        let site = browser.children[0].clone();
        let app = items
            .iter()
            .find(|i| i.children.is_empty())
            .unwrap()
            .clone();
        // Every 37th item takes a grey demo seed, so the neutral candidates are exercised too.
        let item = |template: &DayItem, kind: &str, i: i64| DayItem {
            key: format!("{kind}:{i}.example"),
            name: if i % 37 == 0 {
                "Terminal".into()
            } else {
                format!("{i}")
            },
            total_ms: 10_000 - i,
            children: Vec::new(),
            ..template.clone()
        };
        browser.total_ms = 20_000;
        browser.children = (1..100).map(|i| item(&site, "site", i)).collect();
        *items = std::iter::once(browser)
            .chain((100..200).map(|i| item(&app, "app", i)))
            .collect();
        let palette = Palette::build(&detail, &Seeds::default(), true, || {});

        let ranked = detail.devices[0]
            .items
            .iter()
            .flat_map(|i| std::iter::once(i).chain(&i.children))
            .map(|i| (i.key.clone(), crate::demo::color_seed(i)))
            .chain(std::iter::once(("other".into(), colors::hashed("other"))));
        let expected = original(ranked.collect());
        let distinct: std::collections::HashSet<_> =
            expected.values().map(|c| hex(c.rgb())).collect();
        assert!(distinct.len() > 20, "{}", distinct.len());
        let expected: HashMap<_, _> = expected
            .into_iter()
            .map(|(key, base)| {
                let styles = [
                    TileStyle::from_base(base, true),
                    TileStyle::from_base(base, false),
                ];
                (key, styles)
            })
            .collect();
        assert_eq!(palette.styles, expected);
    }

    #[test]
    fn palette_is_stable_across_device_and_item_order() {
        let tz = TimeZone::UTC;
        let mut detail = Demo::with_timezone(tz.clone()).day(day::query(date(2026, 10, 28), &tz));
        let seeds = Seeds::default();
        let palette = Palette::build(&detail, &seeds, true, || {});
        detail.devices.reverse();
        for device in &mut detail.devices {
            device.items.reverse();
            for item in &mut device.items {
                item.children.reverse();
            }
        }
        assert_eq!(palette, Palette::build(&detail, &seeds, true, || {}));
    }

    #[test]
    fn cached_app_seed_replaces_hash_and_sites_keep_hash() {
        let tz = TimeZone::UTC;
        let detail = Demo::with_timezone(tz.clone()).day(day::query(date(2026, 10, 28), &tz));
        let seeds = Seeds::default();
        let red = Rgb::hex(0xff0000).lch();
        let icon = Icon(std::sync::Arc::new(rune::Pixels::new()));
        for item in detail
            .devices
            .iter()
            .flat_map(|d| &d.items)
            .filter(|i| i.kind == ItemKind::App)
        {
            seeds.0.lock().unwrap().insert(
                item.app_key.clone(),
                Some(Found {
                    seed: red,
                    icon: Some(icon.clone()),
                }),
            );
        }
        let palette = Palette::build(&detail, &seeds, false, || {});
        assert_eq!(palette.icons.get("app:com.apple.dt.Xcode"), Some(&icon));
        assert_eq!(palette.icons.get("site:github.com"), None);
        assert_eq!(
            palette.style("app:com.apple.dt.Xcode", true),
            TileStyle::from_base(candidates(red)[0], true)
        );
        assert!(
            seeds
                .0
                .lock()
                .unwrap()
                .keys()
                .all(|k| !k.starts_with("site:"))
        );
    }

    #[test]
    fn literal_dim_and_page_colors() {
        assert!(b_deep(45.).is_none() && b_deep(78.).is_none());
        assert_eq!(candidates(lch(0.8, 0.029, 120.))[0], lch(0.50, 0.08, 268.));
        let (dark, dark_ink) = dim(lch(0.6, 0.2, 258.), true);
        let (light, light_ink) = dim(lch(0.6, 0.2, 258.), false);
        let expected_dark = lch(0.30, 0.06, 258.).rgb();
        let expected_light = lch(0.92, 0.045, 258.).rgb();
        assert_eq!(dark, expected_dark);
        assert_eq!(light, expected_light);
        assert_eq!((dark_ink, light_ink), (Rgb::WHITE, Rgb::BLACK));
        for dark in [true, false] {
            assert!(page(dark).contrast(page_ink(dark)) >= 14.);
            assert!(page(dark).contrast(secondary_ink(dark)) >= 4.5);
        }
    }

    #[test]
    fn all_labels_pass_at_rest_and_dimmed() {
        for hue in (0..360).step_by(3) {
            for base in candidates(lch(0.6, 0.2, f64::from(hue))) {
                for dark in [true, false] {
                    let style = TileStyle::from_base(base, dark);
                    assert!(
                        style.base.contrast(style.ink) >= 4.6 - 1e-6,
                        "hue {hue}, {base:?}"
                    );
                    assert!(
                        style.dim_fill.contrast(style.dim_ink) >= 10.9,
                        "hue {hue}, dark {dark}"
                    );
                }
            }
        }
    }
}
