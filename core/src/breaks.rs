use crate::DwellError;

pub(crate) const META_KEY: &str = "break_reminder";

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, uniffi::Record, serde::Serialize, serde::Deserialize,
)]
pub struct BreakReminder {
    pub enabled: bool,
    pub every_ms: i64,
    pub break_ms: i64,
}

impl Default for BreakReminder {
    fn default() -> Self {
        Self {
            enabled: false,
            every_ms: 1_200_000,
            break_ms: 20_000,
        }
    }
}

impl BreakReminder {
    pub fn check(&self) -> Result<(), DwellError> {
        if !(300_000..=7_200_000).contains(&self.every_ms) {
            return Err(DwellError::InvalidArgument(
                "Break interval must be 5 to 120 minutes.".into(),
            ));
        }
        if !(10_000..=600_000).contains(&self.break_ms) {
            return Err(DwellError::InvalidArgument(
                "Break duration must be 10 to 600 seconds.".into(),
            ));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Dwell, Platform};

    #[test]
    fn defaults_round_trip_and_invalid_values() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("test.db").display().to_string();
        let core = Dwell::open(path.clone(), "box".into(), Platform::Macos).unwrap();
        assert_eq!(
            core.break_reminder().unwrap(),
            BreakReminder {
                enabled: false,
                every_ms: 1_200_000,
                break_ms: 20_000
            }
        );
        let config = BreakReminder {
            enabled: true,
            every_ms: 1_800_000,
            break_ms: 60_000,
        };
        core.set_break_reminder(config).unwrap();
        drop(core);
        let core = Dwell::open(path, "box".into(), Platform::Macos).unwrap();
        assert_eq!(core.break_reminder().unwrap(), config);
        assert!(
            core.set_break_reminder(BreakReminder {
                every_ms: 299_999,
                ..config
            })
            .is_err()
        );
        assert!(
            core.set_break_reminder(BreakReminder {
                break_ms: 9_999,
                ..config
            })
            .is_err()
        );
        assert_eq!(core.break_reminder().unwrap(), config);
    }
}
