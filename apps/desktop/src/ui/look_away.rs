use crate::app::Shared;
use rune::{
    Color, Cx, Cycle, El, Key, KeyEvent, LineCap, Path, Shape, SystemMaterial, TextStyle,
    Transition, Tx, col, el, row, text,
};
use std::sync::Arc;
use std::time::Duration;

pub struct LookAway {
    pub until_ms: i64,
    pub now_ms: i64,
    /// Cleared on hide so the countdown freezes through the fade-out instead of jumping to 0:00.
    pub ticking: bool,
    pub total_ms: i64,
    pub keys: bool,
    pub force_reduced: bool,
    pub shared: Arc<Shared>,
}

impl LookAway {
    pub fn skip(&mut self) {
        let mut breaks = self.shared.breaks.lock().unwrap();
        self.shared
            .break_action(breaks.skip(crate::platform::now_ms()));
    }

    pub fn on_key(&mut self, event: &KeyEvent, _: &mut Tx) -> bool {
        if event.key != Key::Escape {
            return false;
        }
        self.skip();
        true
    }

    pub fn poll(&mut self, _: f64, tx: &mut Tx) -> bool {
        if !self.ticking {
            return false;
        }
        let now = crate::platform::now_ms();
        let changed = now / 1000 != self.now_ms / 1000;
        self.now_ms = now;
        if now < self.until_ms {
            tx.wake_after(Duration::from_secs(1));
        }
        changed
    }
}

// Linear sRGB values for #0B0820, #7B2CFF, #D21DD6, #FF3D8B and #FF8AC0.
const INK: Color = Color {
    r: 0.003346536,
    g: 0.002428216,
    b: 0.014443844,
    a: 1.0,
};
const VIOLET: Color = Color {
    r: 0.19806932,
    g: 0.02518686,
    b: 1.0,
    a: 1.0,
};
const MAGENTA: Color = Color {
    r: 0.6444797,
    g: 0.012286488,
    b: 0.67244315,
    a: 1.0,
};
const PINK: Color = Color {
    r: 1.0,
    g: 0.046665087,
    b: 0.25818285,
    a: 1.0,
};
const PINK_TEXT: Color = Color {
    r: 1.0,
    g: 0.2541521,
    b: 0.5271151,
    a: 1.0,
};
#[cfg(target_os = "macos")]
const FONT: rune::Family = rune::Family::Named("System Font");
#[cfg(not(target_os = "macos"))]
const FONT: rune::Family = rune::Family::Sans;
const RING: f32 = 300.0;
const STROKE: f32 = 10.0;
const BREATH: Cycle = Cycle {
    period: 10.0,
    phase: 0.0,
    stops: &[(0.0, 0.25), (0.4, 1.0), (0.5, 1.0), (1.0, 0.25)],
    still: 0.6,
    fps: 30.0,
};
pub const TIPS: &[&str] = &[
    "Find the farthest thing you can see and hold it.",
    "Blink slowly ten times.",
    "Drop your shoulders away from your ears.",
    "Look out a window if one is near.",
    "Unclench your jaw and relax your forehead.",
    "Let your eyes go soft. Nothing here to read.",
    "Sit back so the screen is an arm's length away.",
    "Roll your shoulders back three times.",
    "Keep the top of the screen at or below eye level.",
    "Plant both feet flat on the floor.",
];

fn circle(color: Color) -> Shape {
    let (c, r, k) = (
        RING / 2.0,
        (RING - STROKE) / 2.0,
        (RING - STROKE) / 2.0 * 0.552_284_8,
    );
    let path = Path::new()
        .move_to([c, c - r])
        .cubic_to([c + k, c - r], [c + r, c - k], [c + r, c])
        .cubic_to([c + r, c + k], [c + k, c + r], [c, c + r])
        .cubic_to([c - k, c + r], [c - r, c + k], [c - r, c])
        .cubic_to([c - r, c - k], [c - k, c - r], [c, c - r]);
    Shape::new().stroke_path(&path, STROKE, LineCap::Round, color)
}

pub fn view(s: &LookAway, cx: &mut Cx<LookAway>) -> El {
    cx.reduced_motion(s.force_reduced || cx.system_reduced_motion());
    let seconds = ((s.until_ms - s.now_ms).max(0) + 999) / 1000;
    let long = seconds >= 60;
    let count = if long {
        format!("{}:{:02}", seconds / 60, seconds % 60)
    } else {
        seconds.to_string()
    };
    let unit = if long {
        "LEFT"
    } else if seconds == 1 {
        "SECOND"
    } else {
        "SECONDS"
    };
    // Full-screen native materials make per-frame redraws expensive, so trim with the countdown.
    let arc = el()
        .key("break-ring")
        .absolute(0.0, 0.0)
        .size(RING, RING)
        .shape(circle(PINK).trimmed(
            0.0,
            (seconds as f32 * 1000.0 / s.total_ms.max(1) as f32).clamp(0.0, 1.0),
        ));
    let transition = if cx.is_reduced_motion() {
        Transition::opacity()
    } else {
        Transition::scale(0.96).combined(Transition::opacity())
    };
    let root = el()
        .w_full()
        .h_full()
        .system_material(SystemMaterial::Popover)
        .fill(INK)
        .role("dialog")
        .label(format!("Look away. {seconds} seconds left."));
    #[cfg(target_os = "macos")]
    let root = root.child(
        el().pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
            .fill(INK.alpha(if cx.system_dark() { 0.66 } else { 0.78 })),
    );
    let mut skip = row()
        .key("skip-break")
        .role("button")
        .label("Skip break")
        .h(40.0)
        .pl(18.0)
        .pr(8.0)
        .gap(12.0)
        .items_center()
        .radius(20.0)
        .fill(Color::WHITE.alpha(0.10))
        .border(1.0, Color::WHITE.alpha(0.16))
        .hover(Color::WHITE.alpha(0.16))
        .press_scale(0.97)
        .on_press(LookAway::skip)
        .child(
            text("Skip")
                .font(TextStyle::new(15.0, 600.0).family(FONT))
                .color(Color::WHITE),
        );
    if s.keys {
        skip = skip.child(
            text("ESC")
                .key("break-escape")
                .font(TextStyle::new(11.0, 600.0).family(FONT).tracking(0.6))
                .color(Color::WHITE.alpha(0.70))
                .py(4.0)
                .px(7.0)
                .radius(8.0)
                .fill(Color::WHITE.alpha(0.12)),
        );
    }
    root.child(
        el().pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
            .radial_gradient(
                [0.5, 0.42],
                [1100.0, 800.0],
                [
                    (0.0, VIOLET.alpha(0.50)),
                    (0.45, MAGENTA.alpha(0.20)),
                    (1.0, MAGENTA.alpha(0.0)),
                ],
            ),
    )
    .child(
        el().pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
            .linear_gradient(
                std::f32::consts::PI,
                [(0.55, PINK.alpha(0.0)), (1.0, PINK.alpha(0.22))],
            ),
    )
    .child(
        el().pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
            .radial_gradient(
                [0.5, 0.48],
                520.0,
                [(0.0, INK.alpha(0.38)), (1.0, INK.alpha(0.0))],
            ),
    )
    .child(
        col()
            .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
            .center()
            .child(
                col()
                    .key(format!("break-{}", s.until_ms))
                    .items_center()
                    .transition(transition)
                    .child(
                        text("EYE BREAK")
                            .font(TextStyle::new(13.0, 650.0).family(FONT).tracking(2.4))
                            .color(PINK_TEXT)
                            .mb(28.0),
                    )
                    .child(
                        el().size(RING, RING)
                            .child(
                                el().absolute(-90.0, -90.0)
                                    .size(480.0, 480.0)
                                    .radial_gradient(
                                        [0.5, 0.5],
                                        240.0,
                                        [
                                            (0.0, PINK.alpha(0.0)),
                                            (0.52, PINK.alpha(0.0)),
                                            (0.62, PINK.alpha(0.34)),
                                            (0.78, VIOLET.alpha(0.16)),
                                            (1.0, VIOLET.alpha(0.0)),
                                        ],
                                    )
                                    .cycle(BREATH),
                            )
                            .child(
                                el().absolute(0.0, 0.0)
                                    .size(RING, RING)
                                    .shape(circle(Color::WHITE))
                                    .opacity(0.14),
                            )
                            .child(arc)
                            .child(
                                col()
                                    .absolute(0.0, 0.0)
                                    .size(RING, RING)
                                    .center()
                                    .child(
                                        text(count)
                                            .key("break-countdown")
                                            .font(
                                                TextStyle::new(
                                                    if long { 96.0 } else { 120.0 },
                                                    250.0,
                                                )
                                                .family(FONT)
                                                .lh(if long { 96.0 } else { 120.0 })
                                                .tracking(-3.0)
                                                .features("'tnum' 1"),
                                            )
                                            .color(Color::WHITE),
                                    )
                                    .child(
                                        text(unit)
                                            .key("break-unit")
                                            .font(
                                                TextStyle::new(13.0, 600.0)
                                                    .family(FONT)
                                                    .tracking(1.6),
                                            )
                                            .color(Color::WHITE.alpha(0.70))
                                            .mt(6.0),
                                    ),
                            ),
                    )
                    .child(
                        text(if s.total_ms >= 60_000 {
                            "Step away from the screen"
                        } else {
                            "Look 20 feet away"
                        })
                        .key("break-title")
                        .font(TextStyle::new(34.0, 680.0).family(FONT).tracking(-0.4))
                        .color(Color::WHITE)
                        .mt(36.0),
                    )
                    .child(
                        text(TIPS[(s.until_ms / 1000) as usize % TIPS.len()])
                            .key("break-tip")
                            .font(TextStyle::new(17.0, 500.0).family(FONT))
                            .color(Color::WHITE.alpha(0.80))
                            .mt(12.0),
                    ),
            ),
    )
    .child(
        row()
            .pin(Some(0.0), None, Some(0.0), Some(56.0))
            .justify_center()
            .child(skip),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        app::Shared,
        breaks::{Action, Breaks},
        demo::Demo,
        platform::Seen,
    };
    use rune::{Env, Runtime};

    #[test]
    fn countdown_skip_and_escape() {
        let shared = Arc::new(Shared {
            store: Arc::new(Demo::new()),
            demo: true,
            tz: jiff::tz::TimeZone::UTC,
            icons: Default::default(),
            sync: Default::default(),
            breaks: Default::default(),
            ui: Default::default(),
        });
        let mut rt = Runtime::new(
            LookAway {
                until_ms: 15_000,
                now_ms: 0,
                ticking: true,
                total_ms: 20_000,
                keys: true,
                force_reduced: false,
                shared: shared.clone(),
            },
            view,
            (960.0, 600.0),
            Env::new(true, 1.0),
        );
        rt.on_key = Some(LookAway::on_key);
        rt.frame(0.0);
        assert_eq!(
            rt.elements()
                .iter()
                .find(|e| !e.exiting && e.key.as_deref() == Some("break-countdown"))
                .unwrap()
                .text
                .as_deref(),
            Some("15")
        );
        assert_eq!(
            rt.elements()
                .iter()
                .find(|e| !e.exiting && e.key.as_deref() == Some("break-tip"))
                .unwrap()
                .text
                .as_deref(),
            Some(TIPS[15 % TIPS.len()])
        );
        rt.update(|s, _| {
            s.now_ms = 1_000;
        });
        rt.frame(0.1);
        assert_eq!(
            rt.elements()
                .iter()
                .find(|e| !e.exiting && e.key.as_deref() == Some("break-tip"))
                .unwrap()
                .text
                .as_deref(),
            Some(TIPS[15 % TIPS.len()])
        );
        rt.update(|s, _| {
            s.until_ms = 90_000;
            s.now_ms = 0;
            s.total_ms = 300_000;
        });
        rt.frame(0.1);
        assert_eq!(
            rt.elements()
                .iter()
                .find(|e| !e.exiting && e.key.as_deref() == Some("break-countdown"))
                .unwrap()
                .text
                .as_deref(),
            Some("1:30")
        );
        assert_eq!(
            rt.elements()
                .iter()
                .find(|e| !e.exiting && e.key.as_deref() == Some("break-title"))
                .unwrap()
                .text
                .as_deref(),
            Some("Step away from the screen")
        );
        rt.update(|s, _| {
            s.now_ms = 89_001;
            s.force_reduced = true;
            s.keys = false;
        });
        rt.frame(1.0);
        assert_eq!(
            rt.elements()
                .iter()
                .find(|e| !e.exiting && e.key.as_deref() == Some("break-unit"))
                .unwrap()
                .text
                .as_deref(),
            Some("SECOND")
        );
        assert_eq!(
            rt.elements()
                .iter()
                .find(|e| !e.exiting && e.key.as_deref() == Some("break-ring"))
                .unwrap()
                .live_intent,
            0
        );
        assert!(rt.find("break-escape").is_none());
        let start = || {
            let mut breaks = Breaks::new(dwell_core::BreakReminder {
                enabled: true,
                ..Default::default()
            });
            for now in (0..=1_200_000).step_by(5_000) {
                breaks.seen(now, Seen::Present);
            }
            assert_eq!(
                breaks.tick(1_200_000),
                Some(Action::Show {
                    until_ms: 1_220_000
                })
            );
            *shared.breaks.lock().unwrap() = breaks;
        };
        start();
        for _ in 0..30 {
            rt.frame(1.0 / 60.0);
        }
        let (x, y) = rt.find("skip-break").unwrap();
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.1);
        assert_eq!(shared.breaks.lock().unwrap().skip(1_205_000), None);
        start();
        rt.key(KeyEvent {
            key: Key::Escape,
            mods: Default::default(),
        });
        rt.frame(0.1);
        assert_eq!(shared.breaks.lock().unwrap().skip(1_205_000), None);
        rt.state.ticking = false;
        rt.state.now_ms = 0;
        assert!(!rt.state.poll(0.0, &mut Tx::default()));
        assert_eq!(rt.state.now_ms, 0);
    }
}
