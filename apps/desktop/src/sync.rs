//! One sync worker at a time; configuration generations keep old results out of the UI.

use crate::app::Shared;
use dwell_core::{SyncConfig, SyncReport};
use jiff::Timestamp;
use std::sync::Arc;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trigger {
    Manual,
    Auto,
}

#[derive(Default)]
pub struct SyncState {
    pub running: bool,
    pub resync_when_done: bool,
    pub generation: u64,
    pub last: Option<LastSync>,
    pub configured: bool,
    pub devices: Vec<dwell_core::PeerInfo>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum LastSync {
    Ok { at: Timestamp, report: SyncReport },
    Failed { at: Timestamp, message: String },
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct SyncView {
    pub running: bool,
    pub configured: bool,
    pub last: Option<LastSync>,
}

impl SyncState {
    pub fn view(&self) -> SyncView {
        SyncView {
            running: self.running,
            configured: self.configured,
            last: self.last.clone(),
        }
    }
}

pub fn run(shared: &Arc<Shared>, trigger: Trigger) {
    if trigger == Trigger::Auto && shared.demo {
        return;
    }
    let generation = {
        let mut s = shared.sync.lock().unwrap();
        if s.running {
            s.resync_when_done = true;
            return;
        }
        s.running = true;
        s.generation
    };
    broadcast(shared);
    let shared = shared.clone();
    std::thread::spawn(move || {
        let result = match shared.store.sync_config() {
            Ok(Some(_)) => Some(
                shared
                    .store
                    .sync_now()
                    .map_err(|e| crate::format::error("sync", &e)),
            ),
            Ok(None) => None,
            Err(e) => Some(Err(crate::format::error("load sync settings", &e))),
        };
        let again = {
            let mut s = shared.sync.lock().unwrap();
            s.running = false;
            if generation == s.generation {
                s.configured = result.is_some();
                s.last = result.map(|r| match r {
                    Ok(report) => LastSync::Ok {
                        at: Timestamp::now(),
                        report,
                    },
                    Err(message) => LastSync::Failed {
                        at: Timestamp::now(),
                        message,
                    },
                });
            }
            let again = s.resync_when_done && s.configured;
            s.resync_when_done = false;
            again
        };
        refresh_devices(&shared);
        broadcast(&shared);
        // A failed pull can still have changed local data before it failed.
        if let Some(ui) = shared.ui.get() {
            let filters = shared.store.site_filters();
            // A hidden window reloads when it is shown or focused again.
            let shown = ui.dash.is_visible();
            ui.dash.update_if(move |d, tx| {
                if let Ok(filters) = filters {
                    d.settings.filters = Some(filters);
                }
                shown && d.refresh(tx)
            });
            if ui.panel.is_visible() {
                ui.panel.update_if(|p, tx| p.refresh(tx));
            }
        }
        if again {
            run(&shared, Trigger::Manual);
        }
    });
}

pub fn tick(shared: &Arc<Shared>, tick: u64) {
    if let Err(error) = shared.store.start_peers() {
        eprintln!("dwell: start LAN sync: {error}");
    }
    refresh_devices(shared);
    if !shared.demo && tick % 30 == 1 {
        run(shared, Trigger::Auto);
    }
}

pub fn refresh_devices(shared: &Arc<Shared>) {
    let generation = shared.sync.lock().unwrap().generation;
    let devices = match shared.store.nearby_devices() {
        Ok(devices) => devices,
        Err(error) => {
            eprintln!("dwell: load nearby devices: {error}");
            return;
        }
    };
    let mut state = shared.sync.lock().unwrap();
    if state.generation != generation {
        return;
    }
    let changed = state.devices != devices;
    state.devices = devices;
    drop(state);
    if changed {
        broadcast(shared);
    }
}

pub fn join_code(value: &str) -> Result<String, String> {
    let value = value.trim();
    if !value.contains("://") {
        return Ok(value.to_owned());
    }
    let invalid = || "That join link isn't valid. Copy the sync code or link again.".to_owned();
    let url = url::Url::parse(value).map_err(|_| invalid())?;
    if url.scheme() != "dwell"
        || url.host_str() != Some("join")
        || !url.path().is_empty()
        || url.fragment().is_some()
    {
        return Err(invalid());
    }
    let pairs: Vec<_> = url.query_pairs().collect();
    if pairs.iter().filter(|(key, _)| key == "v").count() != 1
        || !pairs.iter().any(|(key, v)| key == "v" && v == "1")
        || pairs.iter().filter(|(key, _)| key == "code").count() != 1
    {
        return Err(invalid());
    }
    pairs
        .into_iter()
        .find(|(key, code)| key == "code" && !code.trim().is_empty())
        .map(|(_, code)| code.trim().to_owned())
        .ok_or_else(invalid)
}

pub fn configure(
    shared: &Arc<Shared>,
    server: String,
    code: String,
    done: impl FnOnce(Result<(), String>) + Send + 'static,
) {
    let shared = shared.clone();
    std::thread::spawn(move || {
        let result = (|| {
            shared
                .store
                .set_sync_config(Some(SyncConfig {
                    server_url: {
                        let server = server.trim().trim_end_matches('/');
                        (!server.is_empty()).then(|| server.to_owned())
                    },
                    sync_code: shared
                        .store
                        .check_sync_code(join_code(&code)?)
                        .map_err(|e| crate::format::error("check sync code", &e))?,
                }))
                .map_err(|e| crate::format::error("save sync settings", &e))
        })();
        if result.is_ok() {
            let config = shared
                .store
                .sync_config()
                .map_err(|e| crate::format::error("load sync settings", &e));
            {
                let mut s = shared.sync.lock().unwrap();
                s.generation += 1;
                s.configured = true;
                s.last = None;
                s.devices.clear();
                s.resync_when_done = s.running;
            }
            if let Ok(config) = config {
                publish_config(&shared, config);
            }
            broadcast(&shared);
            run(&shared, Trigger::Manual);
        }
        done(result);
    });
}

pub fn create(
    shared: &Arc<Shared>,
    server: String,
    done: impl FnOnce(Result<(), String>) + Send + 'static,
) {
    let shared = shared.clone();
    std::thread::spawn(move || {
        let code = shared.store.new_sync_code();
        configure(&shared, server, code, done);
    });
}

pub fn turn_off(shared: &Arc<Shared>, done: impl FnOnce(Result<(), String>) + Send + 'static) {
    let shared = shared.clone();
    std::thread::spawn(move || {
        let result = shared
            .store
            .set_sync_config(None)
            .map_err(|e| crate::format::error("turn off sync", &e));
        if result.is_ok() {
            {
                let mut s = shared.sync.lock().unwrap();
                s.generation += 1;
                s.configured = false;
                s.last = None;
                s.devices.clear();
                s.resync_when_done = false;
            }
            publish_config(&shared, None);
            broadcast(&shared);
        }
        done(result);
    });
}

fn publish_config(shared: &Arc<Shared>, config: Option<SyncConfig>) {
    if let Some(ui) = shared.ui.get() {
        ui.dash.update(move |d, _| d.settings.apply_config(config));
    }
}

pub fn broadcast(shared: &Arc<Shared>) {
    if let Some(ui) = shared.ui.get() {
        // Read when the update runs so racing worker notifications cannot regress a view.
        ui.dash.update(|d, _| {
            let state = d.shared.sync.lock().unwrap();
            d.settings.sync = state.view();
            d.settings.devices = state.devices.clone();
        });
        ui.panel
            .update(|p, _| p.sync = p.shared.sync.lock().unwrap().view());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{demo::Demo, icons, store::Store};
    use dwell_core::{DayDetail, DayQuery, DwellError, Goal, Summary, SummaryQuery};
    use std::sync::{
        Mutex, OnceLock,
        atomic::{AtomicBool, AtomicUsize, Ordering},
        mpsc,
    };
    use std::time::Duration;

    struct Fake {
        config: Mutex<Option<SyncConfig>>,
        calls: AtomicUsize,
        starts: AtomicUsize,
        devices: Mutex<Vec<dwell_core::PeerInfo>>,
        started: mpsc::Sender<usize>,
        release: Mutex<mpsc::Receiver<()>>,
        fail_off: AtomicBool,
        fail_run: AtomicBool,
        fail_relay: AtomicBool,
    }
    impl Store for Fake {
        fn check_sync_code(&self, code: String) -> Result<String, DwellError> {
            Ok(code)
        }
        fn set_relay_url(&self, url: Option<String>) -> Result<(), DwellError> {
            self.config.lock().unwrap().as_mut().unwrap().server_url = url;
            Ok(())
        }
        fn start_peers(&self) -> Result<(), DwellError> {
            if self.starts.fetch_add(1, Ordering::SeqCst) == 0 {
                Err(DwellError::Network("not ready".into()))
            } else {
                Ok(())
            }
        }
        fn nearby_devices(&self) -> Result<Vec<dwell_core::PeerInfo>, dwell_core::DwellError> {
            Ok(self.devices.lock().unwrap().clone())
        }
        fn site_filters(&self) -> Result<Vec<String>, DwellError> {
            Ok(vec![])
        }
        fn add_site_filter(&self, _: String) -> Result<String, DwellError> {
            unreachable!()
        }
        fn remove_site_filter(&self, _: String) -> Result<(), DwellError> {
            unreachable!()
        }
        fn day(&self, q: DayQuery) -> Result<DayDetail, DwellError> {
            Ok(Demo::new().day(q))
        }
        fn summary(&self, q: SummaryQuery) -> Result<Summary, DwellError> {
            Ok(Demo::new().summary(q))
        }
        fn new_sync_code(&self) -> String {
            "new-code".into()
        }
        fn sync_config(&self) -> Result<Option<SyncConfig>, DwellError> {
            Ok(self.config.lock().unwrap().clone())
        }
        fn set_sync_config(&self, config: Option<SyncConfig>) -> Result<(), DwellError> {
            if config.is_none() && self.fail_off.load(Ordering::SeqCst) {
                return Err(DwellError::Storage("read only".into()));
            }
            *self.config.lock().unwrap() = config;
            Ok(())
        }
        fn sync_now(&self) -> Result<SyncReport, DwellError> {
            let n = self.calls.fetch_add(1, Ordering::SeqCst) + 1;
            self.started.send(n).unwrap();
            self.release
                .lock()
                .unwrap()
                .recv_timeout(Duration::from_secs(5))
                .unwrap();
            if self.fail_run.load(Ordering::SeqCst) {
                return Err(DwellError::Network("hostile body".into()));
            }
            Ok(SyncReport {
                pushed_spans: n as u64,
                pulled_spans: 342,
                skipped_batches: 0,
                peers: 1,
                peer_errors: vec![],
                relay_error: self
                    .fail_relay
                    .load(Ordering::SeqCst)
                    .then(|| DwellError::Network("connection refused".into())),
                finished_at_ms: 0,
            })
        }
        fn break_reminder(&self) -> Result<dwell_core::BreakReminder, dwell_core::DwellError> {
            Ok(Default::default())
        }
        fn set_break_reminder(
            &self,
            config: dwell_core::BreakReminder,
        ) -> Result<(), dwell_core::DwellError> {
            config.check()
        }
        fn goals(&self) -> Result<Vec<Goal>, DwellError> {
            Ok(vec![])
        }
        fn set_goals(&self, _: Vec<Goal>) -> Result<(), DwellError> {
            Ok(())
        }
    }
    fn shared(store: Arc<dyn Store>, demo: bool) -> Arc<Shared> {
        Arc::new(Shared {
            store,
            demo,
            tz: jiff::tz::TimeZone::UTC,
            icons: icons::Seeds::default(),
            sync: Mutex::default(),
            breaks: Mutex::default(),
            break_count: Default::default(),
            ui: OnceLock::new(),
        })
    }
    fn fake() -> (
        Arc<Shared>,
        Arc<Fake>,
        mpsc::Receiver<usize>,
        mpsc::Sender<()>,
    ) {
        let (started, receive) = mpsc::channel();
        let (release, wait) = mpsc::channel();
        let fake = Arc::new(Fake {
            config: Mutex::new(Some(SyncConfig {
                server_url: Some("https://sync.example.com".into()),
                sync_code: "old-code".into(),
            })),
            calls: AtomicUsize::new(0),
            starts: AtomicUsize::new(0),
            devices: Mutex::default(),
            started,
            release: Mutex::new(wait),
            fail_off: AtomicBool::new(false),
            fail_run: AtomicBool::new(false),
            fail_relay: AtomicBool::new(false),
        });
        let shared = shared(fake.clone(), false);
        shared.sync.lock().unwrap().configured = true;
        (shared, fake, receive, release)
    }
    fn wait_idle(shared: &Shared) {
        let deadline = std::time::Instant::now() + Duration::from_secs(3);
        while shared.sync.lock().unwrap().running {
            assert!(std::time::Instant::now() < deadline, "sync did not finish");
            std::thread::sleep(Duration::from_millis(2));
        }
    }
    #[test]
    fn pasted_join_links_accept_only_version_one_and_one_code() {
        assert_eq!(join_code("  plain-code ").unwrap(), "plain-code");
        assert_eq!(
            join_code("dwell://join?v=1&code=ABCD%2DEFGH").unwrap(),
            "ABCD-EFGH"
        );
        for value in [
            "https://join?v=1&code=abc",
            "dwell://join?v=2&code=abc",
            "dwell://join?v=1&code=",
            "dwell://join?v=1&code=a&code=b",
            "dwell://join?code=abc",
            "dwell://join/other?v=1&code=abc",
        ] {
            assert!(join_code(value).is_err(), "{value}");
        }
    }

    #[test]
    fn unrelated_qr_content_is_rejected_before_configuring_sync() {
        let core = dwell_core::Dwell::open(
            ":memory:".into(),
            "Desktop".into(),
            dwell_core::Platform::Linux,
        )
        .unwrap();
        let state = shared(core.clone(), false);
        let (done, result) = mpsc::channel();
        configure(
            &state,
            String::new(),
            "WIFI:T:WPA;S:Network;P:password;;".into(),
            move |r| done.send(r).unwrap(),
        );
        assert_eq!(
            result.recv_timeout(Duration::from_secs(2)).unwrap(),
            Err(
                "That sync code isn't valid. Copy it again from a device that already syncs."
                    .into()
            )
        );
        assert_eq!(core.sync_config().unwrap(), None);
        assert_eq!(state.sync.lock().unwrap().generation, 0);
    }

    #[test]
    fn joining_without_a_relay_saves_the_pasted_links_code() {
        let (s, f, started, release) = fake();
        let (done, result) = mpsc::channel();
        configure(
            &s,
            "   ".into(),
            "dwell://join?v=1&code=new-code".into(),
            move |r| done.send(r).unwrap(),
        );
        result
            .recv_timeout(Duration::from_secs(2))
            .unwrap()
            .unwrap();
        assert_eq!(
            f.sync_config().unwrap(),
            Some(SyncConfig {
                server_url: None,
                sync_code: "new-code".into()
            })
        );
        started.recv_timeout(Duration::from_secs(2)).unwrap();
        release.send(()).unwrap();
        wait_idle(&s);
    }

    #[test]
    fn ticker_retries_peer_start_and_new_contacts_wait_for_the_scheduled_sync() {
        let (s, f, started, release) = fake();
        f.devices.lock().unwrap().push(dwell_core::PeerInfo {
            device_id: "phone".into(),
            name: "Phone".into(),
            platform: dwell_core::Platform::Android,
            last_seen_ms: 1000,
            last_synced_ms: 1000,
            nearby: true,
        });
        tick(&s, 2);
        tick(&s, 3);
        assert_eq!(f.starts.load(Ordering::SeqCst), 2);
        assert_eq!(f.calls.load(Ordering::SeqCst), 0);
        assert_eq!(s.sync.lock().unwrap().devices[0].name, "Phone");
        tick(&s, 31);
        assert_eq!(started.recv_timeout(Duration::from_secs(2)).unwrap(), 1);
        release.send(()).unwrap();
        wait_idle(&s);
    }

    #[test]
    fn duplicate_runs_queue_one_resync() {
        let (s, f, started, release) = fake();
        run(&s, Trigger::Manual);
        assert_eq!(started.recv_timeout(Duration::from_secs(2)).unwrap(), 1);
        run(&s, Trigger::Manual);
        run(&s, Trigger::Auto);
        assert_eq!(f.calls.load(Ordering::SeqCst), 1);
        assert!(s.sync.lock().unwrap().resync_when_done);
        release.send(()).unwrap();
        assert_eq!(started.recv_timeout(Duration::from_secs(2)).unwrap(), 2);
        release.send(()).unwrap();
        wait_idle(&s);
        assert_eq!(f.calls.load(Ordering::SeqCst), 2);
        assert!(matches!(
            s.sync.lock().unwrap().last,
            Some(LastSync::Ok { .. })
        ));
    }
    #[test]
    fn configure_during_run_discards_old_result_and_resyncs_once() {
        let (s, f, started, release) = fake();
        run(&s, Trigger::Manual);
        assert_eq!(started.recv_timeout(Duration::from_secs(2)).unwrap(), 1);
        let (done, result) = mpsc::channel();
        configure(
            &s,
            " https://other.example.com/// ".into(),
            " new-code ".into(),
            move |r| done.send(r).unwrap(),
        );
        result
            .recv_timeout(Duration::from_secs(2))
            .unwrap()
            .unwrap();
        assert_eq!(s.sync.lock().unwrap().generation, 1);
        assert!(s.sync.lock().unwrap().resync_when_done);
        assert_eq!(
            f.sync_config().unwrap().unwrap().server_url.as_deref(),
            Some("https://other.example.com")
        );
        release.send(()).unwrap();
        assert_eq!(started.recv_timeout(Duration::from_secs(2)).unwrap(), 2);
        assert!(
            s.sync.lock().unwrap().last.is_none(),
            "old account's result was published"
        );
        release.send(()).unwrap();
        wait_idle(&s);
        assert_eq!(f.calls.load(Ordering::SeqCst), 2);
        assert!(
            matches!(&s.sync.lock().unwrap().last, Some(LastSync::Ok { report, .. }) if report.pushed_spans == 2)
        );
    }
    #[test]
    fn failed_turn_off_keeps_configuration_and_generation() {
        let (s, f, _, _) = fake();
        f.fail_off.store(true, Ordering::SeqCst);
        let (done, result) = mpsc::channel();
        turn_off(&s, move |r| done.send(r).unwrap());
        assert_eq!(
            result.recv_timeout(Duration::from_secs(2)).unwrap(),
            Err("Dwell couldn't read its database. read only".into())
        );
        assert!(f.sync_config().unwrap().is_some());
        assert!(s.sync.lock().unwrap().configured);
        assert_eq!(s.sync.lock().unwrap().generation, 0);
    }
    #[test]
    fn turn_off_invalidates_running_result_without_resync() {
        let (s, f, started, release) = fake();
        run(&s, Trigger::Manual);
        started.recv_timeout(Duration::from_secs(2)).unwrap();
        let (done, result) = mpsc::channel();
        turn_off(&s, move |r| done.send(r).unwrap());
        result
            .recv_timeout(Duration::from_secs(2))
            .unwrap()
            .unwrap();
        release.send(()).unwrap();
        wait_idle(&s);
        assert!(s.sync.lock().unwrap().last.is_none());
        assert!(!s.sync.lock().unwrap().configured);
        assert!(f.sync_config().unwrap().is_none());
        assert_eq!(f.calls.load(Ordering::SeqCst), 1);
    }
    #[test]
    fn failure_uses_fixed_message_and_clears_running() {
        let (s, f, started, release) = fake();
        f.fail_run.store(true, Ordering::SeqCst);
        run(&s, Trigger::Manual);
        started.recv_timeout(Duration::from_secs(2)).unwrap();
        release.send(()).unwrap();
        wait_idle(&s);
        assert!(
            matches!(&s.sync.lock().unwrap().last, Some(LastSync::Failed { message, .. })
            if message == "Couldn't reach the sync server or read its answer. Check the address and your connection.")
        );
    }
    #[test]
    fn relay_failure_keeps_the_successful_lan_report() {
        let (s, f, started, release) = fake();
        f.fail_relay.store(true, Ordering::SeqCst);
        run(&s, Trigger::Manual);
        started.recv_timeout(Duration::from_secs(2)).unwrap();
        release.send(()).unwrap();
        wait_idle(&s);
        assert!(
            matches!(&s.sync.lock().unwrap().last, Some(LastSync::Ok { report, .. })
            if report.peers == 1 && report.relay_error == Some(DwellError::Network("connection refused".into())))
        );
    }
    #[test]
    fn a_sync_skips_reloading_hidden_windows_but_still_sets_filters() {
        use crate::app::Handles;
        use crate::ui::{dash::Dash, dash_view, fatal, panel, panel::Panel};
        use rune::{App, AppSpec, Env};

        let (_, f, started, release) = fake();
        // Demo skips the onboarding preference read; a manual run still syncs.
        let s = shared(f, true);
        let dash_app = App::new(AppSpec::new(
            "Dwell",
            (1280.0, 800.0),
            || unreachable!(),
            dash_view::view,
        ))
        .init({
            let s = s.clone();
            move || Dash::new(s, jiff::civil::date(2026, 10, 28))
        });
        let panel_app = App::new(AppSpec::new(
            "Dwell",
            panel::SIZE,
            || unreachable!(),
            panel::view,
        ))
        .init({
            let s = s.clone();
            move || Panel::new(s)
        });
        let fatal_app = App::new(AppSpec::new(
            "Dwell",
            fatal::SIZE,
            fatal::Fatal::default,
            fatal::view,
        ));
        assert!(
            s.ui.set(Handles {
                dash: dash_app.handle(),
                panel: panel_app.handle(),
                fatal: fatal_app.handle(),
                look_away: OnceLock::new(),
            })
            .is_ok()
        );
        let mut dash = dash_app.headless_runtime((1280.0, 800.0), Env::new(true, 1.0));
        let mut panel = panel_app.headless_runtime(panel::SIZE, Env::new(true, 1.0));
        dash.frame(0.0);
        panel.frame(0.0);
        let (dash_generation, panel_generation) = (dash.state.generation, panel.state.generation);

        run(&s, Trigger::Manual);
        started.recv_timeout(Duration::from_secs(2)).unwrap();
        release.send(()).unwrap();
        wait_idle(&s);
        let deadline = std::time::Instant::now() + Duration::from_secs(3);
        while dash.state.settings.filters.is_none() {
            assert!(
                std::time::Instant::now() < deadline,
                "filters never arrived"
            );
            std::thread::sleep(Duration::from_millis(2));
            dash.frame(1.0 / 60.0);
        }
        // The panel's update, if any, is queued just after the dashboard's.
        std::thread::sleep(Duration::from_millis(100));
        panel.frame(1.0 / 60.0);
        assert_eq!(dash.state.generation, dash_generation);
        assert_eq!(panel.state.generation, panel_generation);
    }
    #[test]
    fn demo_manual_sync_reports_18_sent_and_342_received() {
        let store = Arc::new(Demo::new());
        store
            .set_sync_config(Some(SyncConfig {
                server_url: Some("https://sync.example.com".into()),
                sync_code: store.new_sync_code(),
            }))
            .unwrap();
        let s = shared(store, true);
        run(&s, Trigger::Auto);
        assert!(!s.sync.lock().unwrap().running);
        run(&s, Trigger::Manual);
        wait_idle(&s);
        assert!(
            matches!(&s.sync.lock().unwrap().last, Some(LastSync::Ok { report, .. })
            if report.pushed_spans == 18 && report.pulled_spans == 342)
        );
    }
}
