//! What the window reads. The core implements it, and `--demo` swaps in sample data.

use crate::demo::Demo;
use dwell_core::{
    DayDetail, DayQuery, Dwell, DwellError, Goal, Summary, SummaryQuery, SyncConfig, SyncReport,
};

pub trait Store: Send + Sync {
    fn site_filters(&self) -> Result<Vec<String>, DwellError>;
    fn add_site_filter(&self, site: String) -> Result<String, DwellError>;
    fn remove_site_filter(&self, domain: String) -> Result<(), DwellError>;
    fn day(&self, query: DayQuery) -> Result<DayDetail, DwellError>;
    fn summary(&self, query: SummaryQuery) -> Result<Summary, DwellError>;
    fn new_sync_code(&self) -> String;
    fn check_sync_code(&self, code: String) -> Result<String, DwellError>;
    fn set_relay_url(&self, url: Option<String>) -> Result<(), DwellError>;
    fn start_peers(&self) -> Result<(), DwellError> {
        Ok(())
    }
    fn sync_config(&self) -> Result<Option<SyncConfig>, DwellError>;
    fn set_sync_config(&self, config: Option<SyncConfig>) -> Result<(), DwellError>;
    fn sync_now(&self) -> Result<SyncReport, DwellError>;
    fn nearby_devices(&self) -> Result<Vec<dwell_core::PeerInfo>, DwellError>;
    fn break_reminder(&self) -> Result<dwell_core::BreakReminder, DwellError>;
    fn set_break_reminder(&self, config: dwell_core::BreakReminder) -> Result<(), DwellError>;
    fn goals(&self) -> Result<Vec<Goal>, DwellError>;
    fn set_goals(&self, goals: Vec<Goal>) -> Result<(), DwellError>;
}

impl Store for Dwell {
    fn check_sync_code(&self, code: String) -> Result<String, DwellError> {
        Dwell::check_sync_code(self, code)
    }
    fn set_relay_url(&self, url: Option<String>) -> Result<(), DwellError> {
        Dwell::set_relay_url(self, url)
    }
    fn start_peers(&self) -> Result<(), DwellError> {
        Dwell::start_peers(self, true)
    }
    fn nearby_devices(&self) -> Result<Vec<dwell_core::PeerInfo>, DwellError> {
        Dwell::nearby_devices(self)
    }
    fn site_filters(&self) -> Result<Vec<String>, DwellError> {
        Dwell::site_filters(self)
    }
    fn add_site_filter(&self, site: String) -> Result<String, DwellError> {
        Dwell::add_site_filter(self, site)
    }
    fn remove_site_filter(&self, domain: String) -> Result<(), DwellError> {
        Dwell::remove_site_filter(self, domain)
    }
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
    fn check_sync_code(&self, code: String) -> Result<String, DwellError> {
        Dwell::open(
            ":memory:".into(),
            "Demo".into(),
            dwell_core::Platform::Linux,
        )?
        .check_sync_code(code)
    }
    fn set_relay_url(&self, url: Option<String>) -> Result<(), DwellError> {
        let mut config = self.sync.lock().unwrap();
        config
            .as_mut()
            .ok_or(DwellError::SyncNotConfigured)?
            .server_url = url;
        Ok(())
    }
    fn nearby_devices(&self) -> Result<Vec<dwell_core::PeerInfo>, DwellError> {
        Ok(vec![])
    }
    fn site_filters(&self) -> Result<Vec<String>, DwellError> {
        Ok(self.filters.lock().unwrap().clone())
    }
    fn add_site_filter(&self, site: String) -> Result<String, DwellError> {
        let domain = dwell_core::Filters::normalize(&site)?;
        let mut filters = self.filters.lock().unwrap();
        if !filters.contains(&domain) {
            if filters.len() >= 200 {
                return Err(DwellError::InvalidArgument(
                    "At most 200 hidden sites.".into(),
                ));
            }
            filters.push(domain.clone());
            filters.sort();
        }
        let hidden = dwell_core::Filters {
            domains: vec![domain.clone()],
            ..Default::default()
        };
        self.goals.lock().unwrap().retain(|g| !matches!(&g.target, dwell_core::GoalTarget::Site { domain } if hidden.hides(domain)));
        Ok(domain)
    }
    fn remove_site_filter(&self, domain: String) -> Result<(), DwellError> {
        self.filters.lock().unwrap().retain(|d| d != &domain);
        Ok(())
    }
    fn day(&self, query: DayQuery) -> Result<DayDetail, DwellError> {
        Ok(Demo::day(self, query))
    }
    fn summary(&self, query: SummaryQuery) -> Result<Summary, DwellError> {
        Ok(Demo::summary(self, query))
    }
    fn new_sync_code(&self) -> String {
        "0W3G-E1R7-0W3G-E1R7-0W3G-E1R7-0W3G-E1R7-0W3G-E1R7-0W3G-E1R7-0W3M-QC3F".into()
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
            peers: 0,
            peer_errors: vec![],
            relay_error: None,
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
