use crate::app::Shared;
use crate::ui::dash_view::{Page, button};
use rune::{Color, Cx, El, Key, KeyEvent, TextStyle, Tx, col, el, text};
use std::sync::Arc;
use std::time::Duration;

pub struct LookAway {
    pub until_ms: i64,
    pub now_ms: i64,
    /// Cleared on hide so the countdown freezes through the fade-out instead of jumping to 0:00.
    pub ticking: bool,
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

pub fn view(s: &LookAway, cx: &mut Cx<LookAway>) -> El {
    let page = Page::of(cx.system_dark());
    let seconds = ((s.until_ms - s.now_ms).max(0) + 999) / 1000;
    el().w_full()
        .h_full()
        .center()
        .fill(Color::BLACK.alpha(0.6))
        .child(
            col()
                .key("look-away")
                .role("dialog")
                .label("Look away")
                .w(420.0)
                .padding(28.0)
                .gap(14.0)
                .items_center()
                .radius(16.0)
                .fill(page.surface)
                .border(1.0, page.border)
                .shadow(18.0, 48.0, Color::BLACK.alpha(0.35))
                .child(
                    text("Look away")
                        .font(TextStyle::new(22.0, 720.0))
                        .color(page.text),
                )
                .child(
                    text("Rest your eyes on something about 20 feet (6 m) away.")
                        .font(TextStyle::new(13.5, 450.0))
                        .color(page.sub)
                        .wrap()
                        .w_full()
                        .align(rune::Align::Center),
                )
                .child(
                    text(format!("{}:{:02}", seconds / 60, seconds % 60))
                        .key("break-countdown")
                        .font(TextStyle::new(46.0, 720.0).mono())
                        .color(page.text)
                        .py(8.0),
                )
                .child(button("skip-break", "Skip", true, &page).on_press(LookAway::skip)),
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
                .find(|e| e.key.as_deref() == Some("break-countdown"))
                .unwrap()
                .text
                .as_deref(),
            Some("0:15")
        );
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
