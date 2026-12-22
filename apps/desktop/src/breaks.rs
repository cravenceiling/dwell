//! Presence-driven reminder timing. All times and readings come from the caller.

use crate::busy::Busy;
use crate::platform::Seen;
use dwell_core::BreakReminder;

pub const STALE_MS: i64 = 30_000;
/// A break waits until the user has been free of calls, sharing and a pause this long, so it
/// never lands the moment a call ends or while detection flickers.
const FREE_MS: i64 = 60_000;
const PAUSE_MS: i64 = 3_600_000;
/// Calls and shares are read from this long before a break is due: the free minute it waits for,
/// and before that the longest an app needs on the microphone to count as a call.
const LOOKAHEAD_MS: i64 = FREE_MS + crate::busy::OTHER_APP_MS;

/// `Held` is a break that came due while the user was busy.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Off,
    Waiting,
    Counting { since_ms: i64 },
    Paused { since_ms: i64, at_ms: i64 },
    Held,
    Breaking { until_ms: i64 },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Show { until_ms: i64, break_ms: i64 },
    Hide,
}

pub struct Breaks {
    config: BreakReminder,
    cutoff_ms: i64,
    pub state: State,
    last_seen: Option<i64>,
    /// The latest reading, which the panel explains.
    pub busy: Busy,
    /// The last tick that was busy or paused by hand.
    busy_at: Option<i64>,
    /// Breaks are paused by hand until then.
    pub paused_until: Option<i64>,
}

impl Default for Breaks {
    fn default() -> Self {
        Self::new(BreakReminder::default())
    }
}

impl Breaks {
    pub fn new(config: BreakReminder) -> Self {
        Self {
            config,
            #[cfg(target_os = "macos")]
            cutoff_ms: 180_000,
            #[cfg(target_os = "linux")]
            cutoff_ms: crate::platform::away_after_ms() as i64,
            state: if config.enabled {
                State::Waiting
            } else {
                State::Off
            },
            last_seen: None,
            busy: Busy::Free,
            busy_at: None,
            paused_until: None,
        }
    }

    pub fn every_ms(&self) -> i64 {
        self.config.every_ms
    }

    /// Restarts the interval; a pause and the busy reading carry over.
    pub fn configure(&mut self, config: BreakReminder) -> Option<Action> {
        let hide = matches!(self.state, State::Breaking { .. }).then_some(Action::Hide);
        *self = Self {
            busy: std::mem::take(&mut self.busy),
            busy_at: self.busy_at,
            paused_until: self.paused_until,
            ..Self::new(config)
        };
        hide
    }

    pub fn pause(&mut self, now: i64) {
        self.paused_until = Some(now + PAUSE_MS);
    }

    pub fn resume(&mut self) {
        self.paused_until = None;
    }

    /// Whether a call or share could change what breaks do now, so the devices are worth reading.
    pub fn watches_busy(&self, now: i64) -> bool {
        let due_soon = |since_ms: i64| now - since_ms >= self.config.every_ms - LOOKAHEAD_MS;
        match self.state {
            State::Held | State::Breaking { .. } => true,
            State::Counting { since_ms } => due_soon(since_ms),
            // Coming back before the cutoff resumes this count.
            State::Paused { since_ms, at_ms } => due_soon(since_ms) && now - at_ms < self.cutoff_ms,
            State::Off | State::Waiting => false,
        }
    }

    /// Takes back a break that was about to show; it waits for a free minute like any held one.
    pub fn hold(&mut self, now: i64) {
        self.state = State::Held;
        self.busy_at = Some(now);
    }

    pub fn seen(&mut self, now: i64, seen: Seen) -> Option<Action> {
        let action = self.stale(now);
        self.last_seen = Some(now);
        match (self.state, seen) {
            (State::Waiting, Seen::Present) => self.state = State::Counting { since_ms: now },
            (State::Counting { .. }, Seen::Away) => self.state = State::Waiting,
            (State::Counting { since_ms }, Seen::Paused) => {
                self.state = State::Paused {
                    since_ms,
                    at_ms: now,
                }
            }
            (State::Counting { since_ms }, Seen::Present) if now < since_ms => {
                self.state = State::Counting { since_ms: now }
            }
            (State::Paused { since_ms, at_ms }, Seen::Present) => {
                self.state = State::Counting {
                    since_ms: if now - at_ms >= self.cutoff_ms || now < since_ms {
                        now
                    } else {
                        since_ms
                    },
                }
            }
            (State::Paused { .. }, Seen::Away) => self.state = State::Waiting,
            // Stepping away from a held break takes it.
            (State::Held, Seen::Away | Seen::Paused) => self.state = State::Waiting,
            (State::Breaking { .. }, Seen::Paused) => {
                self.state = State::Waiting;
                return Some(Action::Hide);
            }
            _ => {}
        }
        action
    }

    fn stale(&mut self, now: i64) -> Option<Action> {
        if let Some(at_ms) = self.last_seen
            && now - at_ms >= STALE_MS
        {
            match self.state {
                State::Counting { since_ms } => self.state = State::Paused { since_ms, at_ms },
                State::Held => self.state = State::Waiting,
                State::Breaking { .. } => {
                    self.state = State::Waiting;
                    return Some(Action::Hide);
                }
                _ => {}
            }
        }
        None
    }

    pub fn tick(&mut self, now: i64, busy: Busy) -> Option<Action> {
        // A clock set back must not stretch a pause or the wait after a call.
        self.paused_until = self
            .paused_until
            .map(|until| until.min(now + PAUSE_MS))
            .filter(|&until| now < until);
        if busy != Busy::Free || self.paused_until.is_some() {
            self.busy_at = Some(now);
        }
        self.busy = busy;
        self.busy_at = self.busy_at.map(|at| at.min(now));
        let free = self.busy_at.is_none_or(|at| now - at >= FREE_MS);
        if let Some(action) = self.stale(now) {
            return Some(action);
        }
        match self.state {
            State::Counting { since_ms } if now < since_ms => {
                self.state = State::Counting { since_ms: now }
            }
            State::Counting { since_ms } if now - since_ms >= self.config.every_ms => {
                if free {
                    return self.show(now);
                }
                self.state = State::Held;
            }
            State::Held if free => return self.show(now),
            State::Breaking { .. } if !free => {
                self.state = State::Held;
                return Some(Action::Hide);
            }
            State::Breaking { until_ms } if now < until_ms - self.config.break_ms => {
                self.state = State::Counting { since_ms: now };
                return Some(Action::Hide);
            }
            State::Breaking { until_ms } if now >= until_ms => {
                self.state = State::Counting { since_ms: until_ms };
                return Some(Action::Hide);
            }
            _ => {}
        }
        None
    }

    fn show(&mut self, now: i64) -> Option<Action> {
        let until_ms = now + self.config.break_ms;
        self.state = State::Breaking { until_ms };
        Some(Action::Show {
            until_ms,
            break_ms: self.config.break_ms,
        })
    }

    pub fn skip(&mut self, now: i64) -> Option<Action> {
        if matches!(self.state, State::Breaking { .. }) {
            self.state = State::Counting { since_ms: now };
            Some(Action::Hide)
        } else {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::busy::Detector;
    use crate::platform::{MicUser, Signals};
    fn enabled() -> Breaks {
        Breaks::new(BreakReminder {
            enabled: true,
            every_ms: 1_200_000,
            break_ms: 20_000,
        })
    }
    fn present(b: &mut Breaks, from: i64, to: i64) {
        for now in (from..=to).step_by(5_000) {
            assert_eq!(b.seen(now, Seen::Present), None);
        }
        assert_eq!(b.seen(to, Seen::Present), None);
    }
    #[test]
    fn full_break_and_next_interval() {
        let mut b = enabled();
        present(&mut b, 0, 1_199_999);
        assert_eq!(b.tick(1_199_999, Busy::Free), None);
        assert_eq!(
            b.tick(1_200_000, Busy::Free),
            Some(Action::Show {
                until_ms: 1_220_000,
                break_ms: 20_000
            })
        );
        present(&mut b, 1_200_000, 1_220_000);
        assert_eq!(b.tick(1_220_000, Busy::Free), Some(Action::Hide));
        present(&mut b, 1_220_000, 2_420_000);
        assert_eq!(
            b.tick(2_420_000, Busy::Free),
            Some(Action::Show {
                until_ms: 2_440_000,
                break_ms: 20_000
            })
        );
    }
    #[test]
    fn show_carries_the_running_break_length() {
        let mut b = Breaks::new(BreakReminder {
            enabled: true,
            every_ms: 1_200_000,
            break_ms: 600_000,
        });
        present(&mut b, 0, 1_200_000);
        assert_eq!(
            b.tick(1_200_000, Busy::Free),
            Some(Action::Show {
                until_ms: 1_800_000,
                break_ms: 600_000
            })
        );
    }

    #[test]
    fn away_restarts_interval() {
        let mut b = enabled();
        present(&mut b, 0, 900_000);
        b.seen(900_000, Seen::Away);
        present(&mut b, 1_000_000, 2_200_000);
        assert_eq!(b.tick(2_199_999, Busy::Free), None);
        assert_eq!(
            b.tick(2_200_000, Busy::Free),
            Some(Action::Show {
                until_ms: 2_220_000,
                break_ms: 20_000
            })
        );
    }
    #[test]
    fn skip_restarts_interval() {
        let mut b = enabled();
        present(&mut b, 0, 1_200_000);
        b.tick(1_200_000, Busy::Free);
        assert_eq!(b.skip(1_205_000), Some(Action::Hide));
        present(&mut b, 1_205_000, 2_404_999);
        assert_eq!(b.tick(2_404_999, Busy::Free), None);
        assert_eq!(
            b.tick(2_405_000, Busy::Free),
            Some(Action::Show {
                until_ms: 2_425_000,
                break_ms: 20_000
            })
        );
    }
    #[test]
    fn short_pause_keeps_count_long_pause_restarts() {
        for (resume, due, until) in [
            (660_000, 1_200_000, 1_220_000),
            (780_000, 1_980_000, 2_000_000),
        ] {
            let mut b = enabled();
            present(&mut b, 0, 600_000);
            b.seen(600_000, Seen::Paused);
            present(&mut b, resume, due);
            assert_eq!(b.tick(due - 1, Busy::Free), None);
            assert_eq!(
                b.tick(due, Busy::Free),
                Some(Action::Show {
                    until_ms: until,
                    break_ms: 20_000
                })
            );
        }
    }
    #[test]
    fn pause_during_break_hides_and_restarts_on_return() {
        let mut b = enabled();
        present(&mut b, 0, 1_200_000);
        b.tick(1_200_000, Busy::Free);
        assert_eq!(b.seen(1_210_000, Seen::Paused), Some(Action::Hide));
        present(&mut b, 1_300_000, 2_500_000);
        assert_eq!(b.tick(2_499_999, Busy::Free), None);
        assert_eq!(
            b.tick(2_500_000, Busy::Free),
            Some(Action::Show {
                until_ms: 2_520_000,
                break_ms: 20_000
            })
        );
    }
    #[test]
    fn stale_presence_and_backward_clock() {
        let mut b = enabled();
        present(&mut b, 0, 100_000);
        assert_eq!(b.tick(1_200_000, Busy::Free), None);
        present(&mut b, 1_300_000, 2_500_000);
        assert_eq!(b.tick(2_499_999, Busy::Free), None);
        assert_eq!(
            b.tick(2_500_000, Busy::Free),
            Some(Action::Show {
                until_ms: 2_520_000,
                break_ms: 20_000
            })
        );
        let mut b = enabled();
        b.seen(1_000_000, Seen::Present);
        present(&mut b, 400_000, 1_600_000);
        assert_eq!(b.tick(1_599_999, Busy::Free), None);
        assert_eq!(
            b.tick(1_600_000, Busy::Free),
            Some(Action::Show {
                until_ms: 1_620_000,
                break_ms: 20_000
            })
        );
    }
    #[test]
    fn backward_clock_during_break_hides_and_restarts_interval() {
        let mut b = enabled();
        present(&mut b, 0, 4_800_000);
        assert_eq!(
            b.tick(4_800_000, Busy::Free),
            Some(Action::Show {
                until_ms: 4_820_000,
                break_ms: 20_000
            })
        );
        assert_eq!(b.tick(4_800_000, Busy::Free), None);
        assert_eq!(b.tick(1_200_000, Busy::Free), Some(Action::Hide));
        assert_eq!(
            b.state,
            State::Counting {
                since_ms: 1_200_000
            }
        );
        present(&mut b, 1_200_000, 2_400_000);
        assert_eq!(b.tick(2_399_999, Busy::Free), None);
        assert_eq!(
            b.tick(2_400_000, Busy::Free),
            Some(Action::Show {
                until_ms: 2_420_000,
                break_ms: 20_000
            })
        );
    }
    #[test]
    fn one_ms_back_during_break_hides() {
        let mut b = enabled();
        present(&mut b, 0, 1_199_999);
        assert_eq!(
            b.tick(1_200_000, Busy::Free),
            Some(Action::Show {
                until_ms: 1_220_000,
                break_ms: 20_000
            })
        );
        assert_eq!(b.tick(1_199_999, Busy::Free), Some(Action::Hide));
        assert_eq!(
            b.state,
            State::Counting {
                since_ms: 1_199_999
            }
        );
    }
    #[cfg(target_os = "linux")]
    #[test]
    fn pause_uses_collector_away_override() {
        if std::env::var("DWELL_AWAY_AFTER_SECS").as_deref() != Ok("10") {
            let output = std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "breaks::tests::pause_uses_collector_away_override",
                ])
                .env("DWELL_AWAY_AFTER_SECS", "10")
                .output()
                .unwrap();
            assert!(output.status.success(), "{output:?}");
            assert!(
                String::from_utf8_lossy(&output.stdout).contains("1 passed"),
                "{output:?}"
            );
            return;
        }
        for (resume, since_ms) in [(609_999, 0), (610_000, 610_000)] {
            let mut b = enabled();
            present(&mut b, 0, 600_000);
            b.seen(600_000, Seen::Paused);
            b.seen(resume, Seen::Present);
            assert_eq!(b.state, State::Counting { since_ms });
        }
    }
    #[test]
    fn disabling_or_changing_a_break_hides_it() {
        let mut b = enabled();
        present(&mut b, 0, 1_200_000);
        b.tick(1_200_000, Busy::Free);
        assert_eq!(b.configure(BreakReminder::default()), Some(Action::Hide));
        present(&mut b, 1_201_000, 3_000_000);
        assert_eq!(b.tick(3_000_000, Busy::Free), None);
    }

    fn call() -> Busy {
        Busy::Call("Zoom".into())
    }

    #[test]
    fn a_break_due_in_a_call_waits_for_a_free_minute() {
        let mut b = enabled();
        present(&mut b, 0, 1_200_000);
        assert_eq!(b.tick(1_199_999, call()), None);
        assert_eq!(b.tick(1_200_000, call()), None);
        assert_eq!(b.state, State::Held);
        present(&mut b, 1_200_000, 1_560_000);
        assert_eq!(b.tick(1_500_000, call()), None);
        assert_eq!(b.tick(1_500_001, Busy::Free), None);
        assert_eq!(b.tick(1_559_999, Busy::Free), None);
        assert_eq!(b.state, State::Held);
        assert_eq!(
            b.tick(1_560_000, Busy::Free),
            Some(Action::Show {
                until_ms: 1_580_000,
                break_ms: 20_000
            })
        );
    }

    #[test]
    fn a_call_counts_toward_the_next_break() {
        let mut b = enabled();
        present(&mut b, 0, 1_200_000);
        assert_eq!(b.tick(900_000, call()), None);
        assert_eq!(b.tick(1_000_000, Busy::Free), None);
        assert_eq!(b.state, State::Counting { since_ms: 0 });
        assert_eq!(
            b.tick(1_200_000, Busy::Free),
            Some(Action::Show {
                until_ms: 1_220_000,
                break_ms: 20_000
            })
        );
    }

    #[test]
    fn sharing_during_a_break_hides_it_until_a_free_minute() {
        let mut b = enabled();
        present(&mut b, 0, 1_300_000);
        assert_eq!(
            b.tick(1_200_000, Busy::Free),
            Some(Action::Show {
                until_ms: 1_220_000,
                break_ms: 20_000
            })
        );
        assert_eq!(b.tick(1_205_000, Busy::Sharing), Some(Action::Hide));
        assert_eq!(b.state, State::Held);
        assert_eq!(b.tick(1_206_000, Busy::Free), None);
        assert_eq!(b.tick(1_264_999, Busy::Free), None);
        assert_eq!(
            b.tick(1_265_000, Busy::Free),
            Some(Action::Show {
                until_ms: 1_285_000,
                break_ms: 20_000
            })
        );
    }

    #[test]
    fn failed_detection_holds_like_a_call() {
        let mut b = enabled();
        present(&mut b, 0, 1_200_000);
        assert_eq!(b.tick(1_200_000, Busy::Unknown), None);
        assert_eq!(b.state, State::Held);
    }

    #[test]
    fn a_pause_that_ends_during_a_call_keeps_the_break_held() {
        let mut b = enabled();
        b.pause(600_000);
        assert_eq!(b.paused_until, Some(4_200_000));
        present(&mut b, 0, 4_400_000);
        assert_eq!(b.tick(1_200_000, Busy::Free), None);
        assert_eq!(b.state, State::Held);
        assert_eq!(b.tick(4_199_999, Busy::Free), None);
        assert_eq!(b.tick(4_200_000, call()), None);
        assert_eq!(b.paused_until, None);
        assert_eq!(b.tick(4_300_000, call()), None);
        assert_eq!(b.tick(4_359_999, Busy::Free), None);
        assert_eq!(b.state, State::Held);
        assert_eq!(
            b.tick(4_360_000, Busy::Free),
            Some(Action::Show {
                until_ms: 4_380_000,
                break_ms: 20_000
            })
        );
    }

    #[test]
    fn resuming_early_shows_a_held_break_a_minute_later() {
        let mut b = enabled();
        b.pause(600_000);
        present(&mut b, 0, 1_400_000);
        assert_eq!(b.tick(1_200_000, Busy::Free), None);
        assert_eq!(b.tick(1_300_000, Busy::Free), None);
        b.resume();
        assert_eq!(b.tick(1_359_999, Busy::Free), None);
        assert_eq!(
            b.tick(1_360_000, Busy::Free),
            Some(Action::Show {
                until_ms: 1_380_000,
                break_ms: 20_000
            })
        );
    }

    #[test]
    fn stepping_away_from_a_held_break_takes_it() {
        let mut b = enabled();
        present(&mut b, 0, 1_200_000);
        b.tick(1_200_000, call());
        assert_eq!(b.seen(1_205_000, Seen::Away), None);
        assert_eq!(b.state, State::Waiting);
    }

    #[test]
    fn a_break_held_at_the_last_moment_waits_for_a_free_minute() {
        let mut b = enabled();
        present(&mut b, 0, 1_300_000);
        assert_eq!(
            b.tick(1_200_000, Busy::Free),
            Some(Action::Show {
                until_ms: 1_220_000,
                break_ms: 20_000
            })
        );
        b.hold(1_200_000);
        assert_eq!(b.state, State::Held);
        // Past the break's end it is still waiting, not taken.
        assert_eq!(b.tick(1_220_000, Busy::Free), None);
        assert_eq!(b.tick(1_259_999, Busy::Free), None);
        assert_eq!(b.state, State::Held);
        assert_eq!(
            b.tick(1_260_000, Busy::Free),
            Some(Action::Show {
                until_ms: 1_280_000,
                break_ms: 20_000
            })
        );
    }

    #[test]
    fn devices_are_read_only_near_a_break() {
        let mut b = enabled();
        assert!(!b.watches_busy(0));
        present(&mut b, 0, 0);
        let first = 1_200_000 - LOOKAHEAD_MS;
        assert!(!b.watches_busy(first - 1));
        assert!(b.watches_busy(first));
        assert!(b.watches_busy(5_000_000));
        b.state = State::Paused {
            since_ms: 0,
            at_ms: 1_200_000,
        };
        assert!(b.watches_busy(1_200_000 + b.cutoff_ms - 1));
        assert!(!b.watches_busy(1_200_000 + b.cutoff_ms));
        b.state = State::Paused {
            since_ms: 0,
            at_ms: 100_000,
        };
        assert!(!b.watches_busy(first));
        for state in [State::Held, State::Breaking { until_ms: 0 }] {
            b.state = state;
            assert!(b.watches_busy(0));
        }
        b.state = State::Waiting;
        assert!(!b.watches_busy(5_000_000));
        assert!(!Breaks::default().watches_busy(5_000_000));
    }

    /// The break ticker's loop: read only while it matters, and start over after a gap.
    fn run(b: &mut Breaks, from: i64, to: i64, signals: &Result<Signals, String>) -> Vec<Action> {
        let mut detector = Detector::default();
        let mut actions = Vec::new();
        for now in (from..=to).step_by(1_000) {
            let busy = if b.watches_busy(now) {
                detector.busy(now, signals)
            } else {
                detector = Detector::default();
                Busy::Free
            };
            actions.extend(b.tick(now, busy));
        }
        actions
    }

    #[test]
    fn a_call_that_began_before_the_readings_holds_the_break() {
        for app in [
            ("us.zoom.xos", "zoom.us"),
            ("com.apple.VoiceMemos", "Voice Memos"),
        ] {
            let signals = Ok(Signals {
                mic: vec![MicUser {
                    id: app.0.into(),
                    name: app.1.into(),
                    pid: 10,
                }],
                camera: false,
                sharing: false,
            });
            let mut b = enabled();
            present(&mut b, 0, 1_300_000);
            assert_eq!(run(&mut b, 0, 1_300_000, &signals), [], "{app:?}");
            assert_eq!(b.state, State::Held, "{app:?}");
            assert!(matches!(b.busy, Busy::Call(_)), "{app:?}");
        }
    }

    #[test]
    fn a_first_reading_after_the_break_is_due_still_sees_the_call() {
        let signals = Ok(Signals {
            mic: vec![MicUser {
                id: "us.zoom.xos".into(),
                name: "zoom.us".into(),
                pid: 10,
            }],
            camera: false,
            sharing: false,
        });
        let mut b = enabled();
        present(&mut b, 0, 1_250_000);
        assert_eq!(run(&mut b, 1_250_000, 1_250_000, &signals), []);
        assert_eq!(b.state, State::Held);
    }

    #[test]
    fn changing_the_interval_keeps_a_pause() {
        let mut b = enabled();
        b.pause(0);
        b.configure(BreakReminder {
            enabled: true,
            every_ms: 600_000,
            break_ms: 20_000,
        });
        assert_eq!(b.paused_until, Some(PAUSE_MS));
    }
}
