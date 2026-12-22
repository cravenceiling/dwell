//! Presence-driven reminder timing. All times come from the caller.

use crate::platform::Seen;
use dwell_core::BreakReminder;

pub const STALE_MS: i64 = 30_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Off,
    Waiting,
    Counting { since_ms: i64 },
    Paused { since_ms: i64, at_ms: i64 },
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
        }
    }

    pub fn every_ms(&self) -> i64 {
        self.config.every_ms
    }

    pub fn configure(&mut self, config: BreakReminder) -> Option<Action> {
        let hide = matches!(self.state, State::Breaking { .. }).then_some(Action::Hide);
        *self = Self::new(config);
        hide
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
                State::Breaking { .. } => {
                    self.state = State::Waiting;
                    return Some(Action::Hide);
                }
                _ => {}
            }
        }
        None
    }

    pub fn tick(&mut self, now: i64) -> Option<Action> {
        if let Some(action) = self.stale(now) {
            return Some(action);
        }
        match self.state {
            State::Counting { since_ms } if now < since_ms => {
                self.state = State::Counting { since_ms: now }
            }
            State::Counting { since_ms } if now - since_ms >= self.config.every_ms => {
                let until_ms = now + self.config.break_ms;
                self.state = State::Breaking { until_ms };
                return Some(Action::Show {
                    until_ms,
                    break_ms: self.config.break_ms,
                });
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
        assert_eq!(b.tick(1_199_999), None);
        assert_eq!(
            b.tick(1_200_000),
            Some(Action::Show {
                until_ms: 1_220_000,
                break_ms: 20_000
            })
        );
        present(&mut b, 1_200_000, 1_220_000);
        assert_eq!(b.tick(1_220_000), Some(Action::Hide));
        present(&mut b, 1_220_000, 2_420_000);
        assert_eq!(
            b.tick(2_420_000),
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
            b.tick(1_200_000),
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
        assert_eq!(b.tick(2_199_999), None);
        assert_eq!(
            b.tick(2_200_000),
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
        b.tick(1_200_000);
        assert_eq!(b.skip(1_205_000), Some(Action::Hide));
        present(&mut b, 1_205_000, 2_404_999);
        assert_eq!(b.tick(2_404_999), None);
        assert_eq!(
            b.tick(2_405_000),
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
            assert_eq!(b.tick(due - 1), None);
            assert_eq!(
                b.tick(due),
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
        b.tick(1_200_000);
        assert_eq!(b.seen(1_210_000, Seen::Paused), Some(Action::Hide));
        present(&mut b, 1_300_000, 2_500_000);
        assert_eq!(b.tick(2_499_999), None);
        assert_eq!(
            b.tick(2_500_000),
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
        assert_eq!(b.tick(1_200_000), None);
        present(&mut b, 1_300_000, 2_500_000);
        assert_eq!(b.tick(2_499_999), None);
        assert_eq!(
            b.tick(2_500_000),
            Some(Action::Show {
                until_ms: 2_520_000,
                break_ms: 20_000
            })
        );
        let mut b = enabled();
        b.seen(1_000_000, Seen::Present);
        present(&mut b, 400_000, 1_600_000);
        assert_eq!(b.tick(1_599_999), None);
        assert_eq!(
            b.tick(1_600_000),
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
            b.tick(4_800_000),
            Some(Action::Show {
                until_ms: 4_820_000,
                break_ms: 20_000
            })
        );
        assert_eq!(b.tick(4_800_000), None);
        assert_eq!(b.tick(1_200_000), Some(Action::Hide));
        assert_eq!(
            b.state,
            State::Counting {
                since_ms: 1_200_000
            }
        );
        present(&mut b, 1_200_000, 2_400_000);
        assert_eq!(b.tick(2_399_999), None);
        assert_eq!(
            b.tick(2_400_000),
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
            b.tick(1_200_000),
            Some(Action::Show {
                until_ms: 1_220_000,
                break_ms: 20_000
            })
        );
        assert_eq!(b.tick(1_199_999), Some(Action::Hide));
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
        b.tick(1_200_000);
        assert_eq!(b.configure(BreakReminder::default()), Some(Action::Hide));
        present(&mut b, 1_201_000, 3_000_000);
        assert_eq!(b.tick(3_000_000), None);
    }
}
