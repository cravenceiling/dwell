//! What the window reads. The core implements it, and `--demo` swaps in sample data.

use crate::demo::Demo;
use dwell_core::{
    DayDetail, DayQuery, Dwell, DwellError, Goal, Summary, SummaryQuery, SyncConfig, SyncReport,
};

pub trait Store: Send + Sync {
    fn day(&self, query: DayQuery) -> Result<DayDetail, DwellError>;
    fn summary(&self, query: SummaryQuery) -> Result<Summary, DwellError>;
    fn new_sync_code(&self) -> String;
    fn sync_config(&self) -> Result<Option<SyncConfig>, DwellError>;
    fn set_sync_config(&self, config: Option<SyncConfig>) -> Result<(), DwellError>;
    fn sync_now(&self) -> Result<SyncReport, DwellError>;
    fn break_reminder(&self) -> Result<dwell_core::BreakReminder, DwellError>;
    fn set_break_reminder(&self, config: dwell_core::BreakReminder) -> Result<(), DwellError>;
    fn goals(&self) -> Result<Vec<Goal>, DwellError>;
    fn set_goals(&self, goals: Vec<Goal>) -> Result<(), DwellError>;
}

impl Store for Dwell {
    fn day(&self, query: DayQuery) -> Result<DayDetail, DwellError> {
        Dwell::day(self, query)
    }
    fn summary(&self, query: SummaryQuery) -> Result<Summary, DwellError> {
        Dwell::summary(self, query)
    }
    fn new_sync_code(&self) -> String {
        Dwell::new_sync_code(self)
    }
    fn sync_config(&self) -> Result<Option<SyncConfig>, DwellError> {
        Dwell::sync_config(self)
    }
    fn set_sync_config(&self, config: Option<SyncConfig>) -> Result<(), DwellError> {
        Dwell::set_sync_config(self, config)
    }
    fn sync_now(&self) -> Result<SyncReport, DwellError> {
        Dwell::sync_now(self)
    }
    fn break_reminder(&self) -> Result<dwell_core::BreakReminder, DwellError> {
        Dwell::break_reminder(self)
    }
    fn set_break_reminder(&self, config: dwell_core::BreakReminder) -> Result<(), DwellError> {
        Dwell::set_break_reminder(self, config)
    }
    fn goals(&self) -> Result<Vec<Goal>, DwellError> {
        Dwell::goals(self)
    }
    fn set_goals(&self, goals: Vec<Goal>) -> Result<(), DwellError> {
        Dwell::set_goals(self, goals)
    }
}

impl Store for Demo {
    fn day(&self, query: DayQuery) -> Result<DayDetail, DwellError> {
        Ok(Demo::day(self, query))
    }
    fn summary(&self, query: SummaryQuery) -> Result<Summary, DwellError> {
        Ok(Demo::summary(self, query))
    }
    fn new_sync_code(&self) -> String {
        "7KQ2-M3XP-R2D9-WF4H-B8TN-C6JV-Q1ZE-HY5G-4MRA-T0VD-9XKP-E3NW-J7FB-2QHS".into()
    }
    fn sync_config(&self) -> Result<Option<SyncConfig>, DwellError> {
        Ok(self.sync.lock().unwrap().clone())
    }
    fn set_sync_config(&self, config: Option<SyncConfig>) -> Result<(), DwellError> {
        *self.sync.lock().unwrap() = config;
        Ok(())
    }
    fn sync_now(&self) -> Result<SyncReport, DwellError> {
        std::thread::sleep(std::time::Duration::from_millis(700));
        if self.sync.lock().unwrap().is_none() {
            return Err(DwellError::SyncNotConfigured);
        }
        Ok(SyncReport {
            pushed_spans: 18,
            pulled_spans: 342,
            skipped_batches: 0,
            finished_at_ms: now_ms(),
        })
    }
    fn break_reminder(&self) -> Result<dwell_core::BreakReminder, DwellError> {
        Ok(*self.breaks.lock().unwrap())
    }
    fn set_break_reminder(&self, config: dwell_core::BreakReminder) -> Result<(), DwellError> {
        config.check()?;
        *self.breaks.lock().unwrap() = config;
        Ok(())
    }
    fn goals(&self) -> Result<Vec<Goal>, DwellError> {
        Ok(self.goals.lock().unwrap().clone())
    }
    fn set_goals(&self, goals: Vec<Goal>) -> Result<(), DwellError> {
        *self.goals.lock().unwrap() = goals;
        Ok(())
    }
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}
