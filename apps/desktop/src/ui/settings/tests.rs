use super::*;
use crate::{app::Shared, breaks::State, demo::Demo, icons};
use rune::{Cx, Env, Runtime};
use std::sync::{Arc, Mutex, OnceLock};

fn runtime(scene: fn(&mut Dash), dark: bool) -> Runtime<Dash> {
    let shared = Arc::new(Shared {
        store: Arc::new(Demo::new()),
        demo: true,
        tz: jiff::tz::TimeZone::UTC,
        icons: icons::Seeds::default(),
        sync: Mutex::default(),
        breaks: Mutex::default(),
        break_count: Default::default(),
        ui: OnceLock::new(),
    });
    let mut d = Dash::new(shared, jiff::civil::date(2026, 10, 28));
    scene(&mut d);
    fn render(d: &Dash, cx: &mut Cx<Dash>) -> El {
        let mut popups = Vec::new();
        let settings = view(d, crate::ui::kit(cx.system_dark()), &mut popups);
        rune_kit::root(settings, popups)
    }
    let mut rt = Runtime::new(d, render, (720.0, 560.0), Env::new(dark, 1.0));
    rt.frame(0.0);
    rt
}
fn off(d: &mut Dash) {
    d.overlay = Overlay::Settings;
    d.settings.config = Some(None);
    d.settings.breaks = Some(Default::default());
    d.settings.filters = Some(Vec::new());
    d.settings.server = TextEdit::new("");
    d.settings.autostart = None;
    d.settings.safari = None;
}
fn on(d: &mut Dash) {
    off(d);
    d.settings.apply_config(Some(SyncConfig {
        server_url: Some("https://sync.example.com".into()),
        sync_code: CODE.into(),
    }));
}
const CODE: &str = "7KQ2-M3XP-R2D9-WF4H-B8TN-C6JV-Q1ZE-HY5G-4MRA-T0VD-9XKP-E3NW-J7FB-2QHS";
fn click(rt: &mut Runtime<Dash>, key: &str) {
    for _ in 0..30 {
        rt.frame(1.0 / 60.0);
    }
    for _ in 0..20 {
        let target = rt
            .elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some(key))
            .unwrap_or_else(|| panic!("missing {key}"));
        if target.visible[3] >= target.rect[3] - 0.5 {
            break;
        }
        let (x, y) = rt.find("settings-body").unwrap();
        rt.wheel(x, y, if target.rect[1] < y { 90.0 } else { -90.0 });
        for _ in 0..30 {
            rt.frame(1.0 / 60.0);
        }
    }
    let target = rt
        .elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some(key))
        .unwrap();
    assert!(
        target.visible[3] >= target.rect[3] - 0.5,
        "{key} is clipped: {target:?}"
    );
    let (x, y) = rt.find(key).unwrap();
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    for _ in 0..30 {
        rt.frame(1.0 / 60.0);
    }
}

#[test]
fn url_validation_literals() {
    assert_eq!(
        server_problem("ftp://x"),
        Some(
            "Enter the full address, starting with https://. For example, https://sync.example.com."
        )
    );
    assert_eq!(
        server_problem("https://"),
        Some("That doesn't look like a server address. For example, https://sync.example.com.")
    );
    for address in [
        "",
        "   ",
        " https://sync.example.com/// \n",
        "http://localhost:8787",
        "http://[::1]:8787",
    ] {
        assert_eq!(server_problem(address), None, "{address}");
    }
    for address in [
        "https:///path",
        "https://a b",
        "https://host:bad",
        "https://[nope]",
    ] {
        assert!(server_problem(address).is_some(), "{address}");
    }
}
#[test]
fn masked_code_is_absent_from_elements_and_accessibility() {
    let mut rt = runtime(on, true);
    click(&mut rt, "settings-sync");
    let elements = format!("{:?}", rt.elements());
    assert!(!elements.contains(CODE));
    assert!(!elements.contains("7KQ2"));
    assert!(elements.contains("••••-••••-••••-…"));
    assert!(!format!("{:?}", rt.accessibility_json()).contains("7KQ2"));
}
#[test]
fn reveal_has_two_lines_of_seven_groups_and_hide_removes_them() {
    let mut rt = runtime(on, true);
    click(&mut rt, "settings-sync");
    click(&mut rt, "reveal-code");
    assert!(rt.state.settings.reveal_code);
    let lines = two_lines(CODE);
    assert_eq!(
        lines,
        "7KQ2-M3XP-R2D9-WF4H-B8TN-C6JV-Q1ZE\nHY5G-4MRA-T0VD-9XKP-E3NW-J7FB-2QHS"
    );
    assert!(rt.find("revealed-code").is_some());
    click(&mut rt, "reveal-code");
    assert!(rt.find("revealed-code").is_none());
}
#[test]
fn cancel_join_retains_text_and_error() {
    let mut rt = runtime(off, true);
    click(&mut rt, "settings-sync");
    click(&mut rt, "begin-join");
    rt.update(|d, _| {
        d.settings
            .join
            .as_mut()
            .unwrap()
            .replace_text("retained-code");
        d.settings.error = Some((Section::Sync, "That sync code isn't valid.".into()));
    });
    rt.frame(0.0);
    click(&mut rt, "cancel-join");
    assert!(rt.state.settings.join.is_none());
    click(&mut rt, "begin-join");
    assert_eq!(
        rt.state.settings.join.as_ref().unwrap().text,
        "retained-code"
    );
    assert_eq!(
        rt.state
            .settings
            .error
            .as_ref()
            .map(|(_, error)| error.as_str()),
        Some("That sync code isn't valid.")
    );
}
#[test]
fn save_server_only_appears_for_a_changed_value() {
    let mut rt = runtime(on, true);
    click(&mut rt, "settings-sync");
    assert!(rt.find("save-server").is_none());
    click(&mut rt, "relay-toggle");
    rt.update(|d, _| {
        d.settings
            .server
            .replace_text(" https://sync.example.com/ ")
    });
    rt.frame(0.0);
    assert!(rt.find("save-server").is_some());
}
#[test]
fn turn_off_needs_confirmation_and_cancel_keeps_config() {
    let mut rt = runtime(on, true);
    click(&mut rt, "settings-sync");
    click(&mut rt, "turn-off");
    assert!(rt.find("confirm-off").is_some());
    click(&mut rt, "cancel-off");
    assert!(!rt.state.settings.confirm_off);
    assert!(rt.state.settings.config.as_ref().unwrap().is_some());
}
#[test]
fn general_rows_only_appear_when_supported() {
    let mut rt = runtime(off, true);
    assert!(rt.find("autostart").is_none());
    assert!(rt.find("safari").is_none());
    rt.update(|d, _| d.settings.breaks = None);
    for _ in 0..30 {
        rt.frame(1.0 / 60.0);
    }
    assert!(rt.find("break-reminder").is_none());
    rt.update(|d, _| {
        d.settings.autostart = Some(Autostart {
            on: true,
            note: None,
        });
        d.settings.safari = Some(false);
    });
    rt.frame(0.0);
    assert!(rt.find("autostart").is_some());
    assert!(rt.find("safari").is_some());
}
#[test]
fn copy_feedback_expires_after_1500_ms() {
    let mut rt = runtime(on, true);
    click(&mut rt, "settings-sync");
    click(&mut rt, "copy-code");
    assert!(rt.state.settings.copied_until.unwrap() > Instant::now());
    assert!(format!("{:?}", rt.elements()).contains("Copied"));
    rt.update(|d, _| d.settings.copied_until = Some(Instant::now() - Duration::from_millis(1)));
    rt.frame(0.0);
    assert!(!format!("{:?}", rt.elements()).contains("Copied"));
}

#[test]
fn last_sync_uses_absolute_local_time_for_success_and_failure() {
    for (name, scene) in crate::scenes::DASH {
        let expected = match *name {
            "settings-on" => "At 14:32 · 18 sent, 342 received total",
            "settings-failed" => {
                "At 14:32 · Couldn't reach the sync server or read its answer. Check the address and your connection."
            }
            _ => continue,
        };
        let rt = runtime(*scene, true);
        let label = rt
            .elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some("last-sync"))
            .unwrap();
        assert_eq!(label.text.as_deref(), Some(expected));
    }
}

#[test]
fn settings_labels_and_destructive_button_pass_contrast_in_both_themes() {
    for dark in [true, false] {
        let mut rt = runtime(on, dark);
        click(&mut rt, "settings-sync");
        let elements = rt.elements();
        for e in elements.iter().filter(|e| e.text.is_some()) {
            let Some(ink) = e.text_color else { continue };
            let background = elements
                .iter()
                .rev()
                .find(|parent| {
                    (e.path == parent.path || e.path.starts_with(&format!("{}/", parent.path)))
                        && parent.fill.a == 1.0
                })
                .unwrap()
                .fill;
            let (a, b) = (ink.luminance(), background.luminance());
            let contrast = (a.max(b) + 0.05) / (a.min(b) + 0.05);
            assert!(contrast >= 4.5, "{:?}: {contrast}, dark={dark}", e.text);
        }
        let button = elements
            .iter()
            .find(|e| e.key.as_deref() == Some("turn-off"))
            .unwrap();
        assert!(button.fill.a > 0.0);
        assert!(button.fill.r > button.fill.g);
    }
}

struct FailOnce {
    demo: Demo,
    fail_breaks: bool,
    failed: std::sync::atomic::AtomicBool,
    fail_filters: bool,
}

impl crate::store::Store for FailOnce {
    fn check_sync_code(&self, code: String) -> Result<String, dwell_core::DwellError> {
        self.demo.check_sync_code(code)
    }
    fn set_relay_url(&self, url: Option<String>) -> Result<(), dwell_core::DwellError> {
        self.demo.set_relay_url(url)
    }
    fn nearby_devices(&self) -> Result<Vec<dwell_core::PeerInfo>, dwell_core::DwellError> {
        Ok(vec![])
    }
    fn site_filters(&self) -> Result<Vec<String>, dwell_core::DwellError> {
        if self.fail_filters && !self.failed.swap(true, std::sync::atomic::Ordering::SeqCst) {
            return Err(dwell_core::DwellError::Storage("locked".into()));
        }
        self.demo.site_filters()
    }
    fn add_site_filter(&self, site: String) -> Result<String, dwell_core::DwellError> {
        self.demo.add_site_filter(site)
    }
    fn remove_site_filter(&self, domain: String) -> Result<(), dwell_core::DwellError> {
        self.demo.remove_site_filter(domain)
    }
    fn day(
        &self,
        q: dwell_core::DayQuery,
    ) -> Result<dwell_core::DayDetail, dwell_core::DwellError> {
        Ok(self.demo.day(q))
    }
    fn summary(
        &self,
        q: dwell_core::SummaryQuery,
    ) -> Result<dwell_core::Summary, dwell_core::DwellError> {
        Ok(self.demo.summary(q))
    }
    fn new_sync_code(&self) -> String {
        self.demo.new_sync_code()
    }
    fn sync_config(&self) -> Result<Option<SyncConfig>, dwell_core::DwellError> {
        if !self.fail_breaks
            && !self.fail_filters
            && !self.failed.swap(true, std::sync::atomic::Ordering::SeqCst)
        {
            return Err(dwell_core::DwellError::Storage("locked".into()));
        }
        self.demo.sync_config()
    }
    fn set_sync_config(&self, c: Option<SyncConfig>) -> Result<(), dwell_core::DwellError> {
        self.demo.set_sync_config(c)
    }
    fn sync_now(&self) -> Result<dwell_core::SyncReport, dwell_core::DwellError> {
        self.demo.sync_now()
    }
    fn break_reminder(&self) -> Result<dwell_core::BreakReminder, dwell_core::DwellError> {
        if self.fail_breaks && !self.failed.swap(true, std::sync::atomic::Ordering::SeqCst) {
            return Err(dwell_core::DwellError::Storage("locked".into()));
        }
        self.demo.break_reminder()
    }
    fn set_break_reminder(
        &self,
        config: dwell_core::BreakReminder,
    ) -> Result<(), dwell_core::DwellError> {
        self.demo.set_break_reminder(config)
    }
    fn goals(&self) -> Result<Vec<dwell_core::Goal>, dwell_core::DwellError> {
        self.demo.goals()
    }
    fn set_goals(&self, g: Vec<dwell_core::Goal>) -> Result<(), dwell_core::DwellError> {
        self.demo.set_goals(g)
    }
}

#[test]
fn failed_load_stops_loading_and_a_later_load_clears_its_error() {
    for fail_breaks in [false, true] {
        let shared = Arc::new(Shared {
            store: Arc::new(FailOnce {
                demo: Demo::new(),
                fail_breaks,
                failed: Default::default(),
                fail_filters: false,
            }),
            demo: true,
            tz: jiff::tz::TimeZone::UTC,
            icons: icons::Seeds::default(),
            sync: Mutex::default(),
            breaks: Mutex::default(),
            break_count: Default::default(),
            ui: OnceLock::new(),
        });
        let d = Dash::new(shared, jiff::civil::date(2026, 10, 28));
        fn render(d: &Dash, cx: &mut Cx<Dash>) -> El {
            let mut popups = Vec::new();
            let settings = view(d, crate::ui::kit(cx.system_dark()), &mut popups);
            rune_kit::root(settings, popups)
        }
        let mut rt = Runtime::new(d, render, (720.0, 560.0), Env::new(true, 1.0));
        rt.update(|d, tx| open(d, Section::General, tx));
        rt.frame(0.0);
        assert_eq!(
            rt.state.settings.error.as_ref().unwrap().0,
            if fail_breaks {
                Section::General
            } else {
                Section::Sync
            },
        );
        assert!(!rt.state.settings.working);
        assert_eq!(rt.state.settings.config.is_some(), fail_breaks);
        assert_eq!(rt.state.settings.breaks.is_some(), !fail_breaks);
        assert_eq!(rt.state.settings.filters, Some(vec![]));
        assert_eq!(rt.find("break-reminder").is_some(), !fail_breaks);
        assert!(rt.find("server").is_none(), "relay stays collapsed");
        click(&mut rt, "settings-sync");
        assert_eq!(rt.find("create-code").is_some(), fail_breaks);
        assert!(
            !format!("{:?}", rt.elements()).contains("Loading"),
            "no spinner after a failed load"
        );
        rt.update(|d, tx| open(d, Section::General, tx));
        rt.frame(0.1);
        assert_eq!(
            rt.state.settings.error, None,
            "a successful retry clears the error"
        );
        assert!(rt.state.settings.config.is_some());
        assert!(rt.state.settings.breaks.is_some());
    }
}

#[test]
fn reminder_toggle_and_preset_store_literal_values_without_platform_rows() {
    let mut rt = runtime(off, true);
    assert!(format!("{:?}", rt.elements()).contains("General"));
    assert!(rt.find("break-every-trigger").is_none());
    click(&mut rt, "break-reminder");
    assert_eq!(rt.state.shared.breaks.lock().unwrap().state, State::Waiting);
    assert!(rt.find("break-every-trigger").is_some());
    assert!(rt.find("break-duration-trigger").is_some());
    assert_eq!(
        rt.state.shared.store.break_reminder().unwrap(),
        BreakReminder {
            enabled: true,
            every_ms: 1_200_000,
            break_ms: 20_000,
        }
    );
    click(&mut rt, "break-every-trigger");
    click(&mut rt, "option1");
    assert_eq!(
        rt.state.shared.store.break_reminder().unwrap().every_ms,
        1_800_000
    );
    click(&mut rt, "break-duration-trigger");
    click(&mut rt, "option3");
    assert_eq!(
        rt.state.shared.store.break_reminder().unwrap().break_ms,
        300_000
    );
    click(&mut rt, "break-reminder");
    assert_eq!(rt.state.shared.breaks.lock().unwrap().state, State::Off);
    assert!(rt.find("break-every-trigger").is_none());
    assert_eq!(
        rt.state.shared.store.break_reminder().unwrap(),
        BreakReminder {
            enabled: false,
            every_ms: 1_800_000,
            break_ms: 300_000,
        }
    );
}

#[test]
fn adding_and_removing_a_filter_updates_its_row() {
    let mut rt = runtime(off, true);
    rt.update(|d, _| {
        d.settings
            .filter_input
            .replace_text("https://www.Example.com/x")
    });
    rt.frame(0.0);
    click(&mut rt, "settings-hidden-sites");
    click(&mut rt, "add-filter");
    assert_eq!(
        rt.state.settings.filters.as_ref().unwrap(),
        &["example.com"]
    );
    assert!(rt.find("filter-example.com").is_some());
    assert_eq!(rt.state.settings.filter_input.text, "");
    click(&mut rt, "remove-filter-example.com");
    assert_eq!(
        rt.state.settings.filters.as_ref().unwrap(),
        &Vec::<String>::new()
    );
    assert!(rt.find("filter-example.com").is_none());
}

#[test]
fn invalid_filter_shows_the_problem_below_the_input() {
    let mut rt = runtime(off, true);
    rt.update(|d, _| d.settings.filter_input.replace_text("cats"));
    rt.frame(0.0);
    click(&mut rt, "settings-hidden-sites");
    click(&mut rt, "add-filter");
    let problem = rt
        .elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some("filter-problem"))
        .unwrap();
    assert_eq!(
        problem.text.as_deref(),
        Some("Enter a website domain, such as example.com.")
    );
}

#[test]
fn a_filter_load_failure_keeps_sync_settings_and_has_its_own_message() {
    let shared = Arc::new(Shared {
        store: Arc::new(FailOnce {
            demo: Demo::new(),
            fail_breaks: false,
            failed: Default::default(),
            fail_filters: true,
        }),
        demo: true,
        tz: jiff::tz::TimeZone::UTC,
        icons: icons::Seeds::default(),
        sync: Mutex::default(),
        breaks: Mutex::default(),
        break_count: Default::default(),
        ui: OnceLock::new(),
    });
    let dash = Dash::new(shared, jiff::civil::date(2026, 10, 28));
    let mut rt = Runtime::new(
        dash,
        |d, cx| {
            let mut popups = Vec::new();
            let settings = view(d, crate::ui::kit(cx.system_dark()), &mut popups);
            rune_kit::root(settings, popups)
        },
        (720.0, 560.0),
        Env::new(true, 1.0),
    );
    rt.update(|d, tx| open(d, Section::General, tx));
    assert_eq!(rt.state.settings.config, Some(None));
    assert_eq!(rt.state.settings.error, None);
    assert_eq!(rt.state.settings.filters, None);
    assert_eq!(
        rt.state.settings.filter_error.as_deref(),
        Some("Dwell couldn't read its database. locked")
    );
    rt.update(|d, tx| open(d, Section::General, tx));
    assert_eq!(rt.state.settings.filters, Some(vec![]));
    assert_eq!(rt.state.settings.filter_error, None);
}

#[test]
fn create_and_join_need_no_server() {
    let mut rt = runtime(off, true);
    click(&mut rt, "settings-sync");
    assert!(rt.find("server").is_none());
    for key in ["create-code", "begin-join"] {
        let e = rt
            .elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some(key))
            .unwrap();
        assert!(e.focusable && !e.inert);
    }
    click(&mut rt, "begin-join");
    rt.update(|d, _| {
        d.settings
            .join
            .as_mut()
            .unwrap()
            .replace_text(format!("dwell://join?v=1&code={CODE}"))
    });
    rt.frame(0.0);
    let join = rt
        .elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some("join"))
        .unwrap();
    assert!(join.focusable && !join.inert);
    assert_eq!(
        sync::join_code(&rt.state.settings.join.as_ref().unwrap().text).unwrap(),
        CODE
    );
}

#[test]
fn relay_can_be_cleared_and_validates_only_when_set() {
    let mut rt = runtime(on, true);
    click(&mut rt, "settings-sync");
    assert!(rt.find("server").is_none());
    click(&mut rt, "relay-toggle");
    rt.update(|d, _| d.settings.server.replace_text(""));
    rt.frame(0.0);
    assert!(valid_server(&rt.state.settings));
    assert!(rt.find("save-server").is_some());
    assert!(rt.find("server-problem").is_none());
    rt.state
        .shared
        .store
        .set_sync_config(rt.state.settings.config.as_ref().unwrap().clone())
        .unwrap();
    click(&mut rt, "save-server");
    assert_eq!(
        rt.state
            .shared
            .store
            .sync_config()
            .unwrap()
            .unwrap()
            .server_url,
        None
    );
    assert_eq!(
        rt.state
            .settings
            .config
            .as_ref()
            .unwrap()
            .as_ref()
            .unwrap()
            .server_url,
        None
    );
    rt.update(|d, _| d.settings.server.replace_text("ftp://x"));
    rt.frame(0.0);
    assert!(!valid_server(&rt.state.settings));
    assert!(rt.find("server-problem").is_some());
}

#[test]
fn qr_dialog_opens_and_closes_at_the_minimum_window_size() {
    let mut rt = runtime(on, true);
    click(&mut rt, "settings-sync");
    click(&mut rt, "show-qr");
    let image = rt
        .elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some("sync-qr"))
        .unwrap();
    assert_eq!(image.fill, Color::WHITE);
    assert!(image.rect[2] > 200.0);
    assert_eq!(image.rect, image.visible);
    let elements = rt.elements();
    let modules: Vec<_> = elements
        .iter()
        .filter(|e| e.path.starts_with(&format!("{}/", image.path)) && e.fill == Color::BLACK)
        .collect();
    let mut bitmap = rqrr::PreparedImage::prepare_from_bitmap(
        image.rect[2] as usize,
        image.rect[3] as usize,
        |x, y| {
            let x = image.rect[0] + x as f32 + 0.5;
            let y = image.rect[1] + y as f32 + 0.5;
            modules.iter().any(|e| {
                x >= e.rect[0]
                    && x < e.rect[0] + e.rect[2]
                    && y >= e.rect[1]
                    && y < e.rect[1] + e.rect[3]
            })
        },
    );
    let grids = bitmap.detect_grids();
    assert_eq!(grids.len(), 1);
    assert_eq!(
        grids[0].decode().unwrap().1,
        "dwell://join?v=1&code=7KQ2-M3XP-R2D9-WF4H-B8TN-C6JV-Q1ZE-HY5G-4MRA-T0VD-9XKP-E3NW-J7FB-2QHS"
    );
    click(&mut rt, "close-qr");
    assert!(!rt.state.settings.show_qr);
    assert!(rt.find("sync-qr").is_none());
}

#[test]
fn nearby_offline_and_waiting_states_use_literal_contact_times() {
    let mut rt = runtime(
        crate::scenes::DASH
            .iter()
            .find(|(name, _)| *name == "settings-on")
            .unwrap()
            .1,
        true,
    );
    let elements = format!("{:?}", rt.elements());
    assert!(elements.contains("Nearby, synced 2 min ago"));
    assert!(elements.contains("Last seen Tue"));
    assert!(elements.contains("LAN: 1 device synced"));
    assert!(elements.contains("Relay: off"));
    rt.update(|d, _| {
        d.settings.devices.clear();
        d.settings.sync.last = None;
    });
    rt.frame(0.0);
    assert!(rt.find("no-nearby").is_some());
    assert!(rt.find("settings-error").is_none());
}

#[test]
fn peer_errors_leave_the_lan_result_and_relay_status_visible() {
    let rt = runtime(
        crate::scenes::DASH
            .iter()
            .find(|(name, _)| *name == "settings-peer-error")
            .unwrap()
            .1,
        true,
    );
    let elements = format!("{:?}", rt.elements());
    assert!(elements.contains("LAN: 1 device synced"));
    assert!(elements.contains("Relay: off"));
    assert!(
        elements.contains("Couldn't finish syncing with a nearby device. Dwell will try again.")
    );
}

#[test]
fn relay_failure_keeps_the_completed_lan_result() {
    let rt = runtime(
        crate::scenes::DASH
            .iter()
            .find(|(name, _)| *name == "settings-relay-unreachable")
            .unwrap()
            .1,
        true,
    );
    let elements = rt.elements();
    for (key, expected) in [
        ("last-sync", "At 14:32 · 18 sent, 342 received total"),
        ("lan-result", "LAN: 1 device synced"),
        (
            "relay-result",
            "Relay: Couldn't reach the sync server or read its answer. Check the address and your connection.",
        ),
    ] {
        let result = elements
            .iter()
            .find(|e| e.key.as_deref() == Some(key))
            .unwrap();
        assert_eq!(result.text.as_deref(), Some(expected));
    }
    assert!(matches!(
        rt.state.settings.sync.last,
        Some(LastSync::Ok { .. })
    ));
}

#[test]
fn relay_disclosure_is_left_aligned_without_a_box() {
    let mut rt = runtime(on, true);
    click(&mut rt, "settings-sync");
    let elements = rt.elements();
    let toggle = elements
        .iter()
        .find(|e| e.key.as_deref() == Some("relay-toggle"))
        .unwrap();
    let label = elements
        .iter()
        .find(|e| e.path.starts_with(&format!("{}/", toggle.path)) && e.text.is_some())
        .unwrap();
    assert_eq!(toggle.fill.a, 0.0);
    assert!((label.rect[0] - toggle.rect[0]).abs() < 1.0);
    click(&mut rt, "relay-toggle");
    assert!(rt.state.settings.relay_expanded);
    assert!(rt.find("server").is_some());
}

#[test]
fn every_settings_control_can_be_reached_at_the_minimum_size() {
    let mut rt = runtime(
        crate::scenes::DASH
            .iter()
            .find(|(name, _)| *name == "settings-on")
            .unwrap()
            .1,
        true,
    );
    click(&mut rt, "relay-toggle");
    click(&mut rt, "settings-general");
    click(&mut rt, "break-reminder");
    click(&mut rt, "break-every-trigger");
    click(&mut rt, "option1");
    click(&mut rt, "settings-sync");
    click(&mut rt, "turn-off");
    click(&mut rt, "cancel-off");
    click(&mut rt, "show-qr");
    click(&mut rt, "close-qr");
    click(&mut rt, "settings-done");
    assert_eq!(rt.state.overlay, Overlay::None);
}

#[test]
fn reopening_settings_hides_a_previous_qr_and_the_qr_button_is_secondary() {
    let mut rt = runtime(on, true);
    click(&mut rt, "settings-sync");
    let qr = rt
        .elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some("show-qr"))
        .unwrap();
    let body = rt
        .elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some("settings-body"))
        .unwrap();
    assert!(qr.rect[2] < body.rect[2] / 2.0);
    assert_ne!(qr.fill, crate::ui::kit(true).c.bg_icon_button_contrast);
    rt.update(|d, tx| {
        d.settings.show_qr = true;
        d.overlay = Overlay::None;
        open(d, Section::General, tx);
    });
    rt.frame(0.0);
    assert!(!rt.state.settings.show_qr);
    assert!(rt.find("sync-qr").is_none());
}

#[test]
fn relay_failures_use_specific_messages_and_peer_errors_use_plain_text() {
    for (error, expected) in [
        (
            dwell_core::DwellError::Server {
                status: 401,
                message: "untrusted".into(),
            },
            "Relay: The sync server didn't accept the sync code.",
        ),
        (
            dwell_core::DwellError::Server {
                status: 503,
                message: "untrusted".into(),
            },
            "Relay: The sync server had a problem. Try again later.",
        ),
        (
            dwell_core::DwellError::Server {
                status: 302,
                message: "untrusted".into(),
            },
            "Relay: The sync server sent Dwell to another address. Dwell doesn't follow redirects, so enter the address of the sync server itself.",
        ),
        (
            dwell_core::DwellError::Storage("disk full".into()),
            "Relay: Dwell couldn't read its database. disk full",
        ),
    ] {
        let mut rt = runtime(
            crate::scenes::DASH
                .iter()
                .find(|(name, _)| *name == "settings-relay")
                .unwrap()
                .1,
            true,
        );
        rt.update(move |d, _| {
            if let Some(LastSync::Ok { report, .. }) = &mut d.settings.sync.last {
                report.relay_error = Some(error);
                report.peer_errors = vec![
                    "network: connection refused".into(),
                    "storage: disk full".into(),
                ];
            }
        });
        rt.frame(0.0);
        let elements = rt.elements();
        assert_eq!(
            elements
                .iter()
                .find(|e| e.key.as_deref() == Some("relay-result"))
                .unwrap()
                .text
                .as_deref(),
            Some(expected)
        );
        assert_eq!(
            elements
                .iter()
                .find(|e| e.key.as_deref() == Some("peer-error-0"))
                .unwrap()
                .text
                .as_deref(),
            Some("Couldn't finish syncing with a nearby device. Dwell will try again.")
        );
        assert_eq!(
            elements
                .iter()
                .find(|e| e.key.as_deref() == Some("peer-error-1"))
                .unwrap()
                .text
                .as_deref(),
            Some("Dwell couldn't save nearby device data. Try again.")
        );
    }
}

#[test]
fn device_contact_times_distinguish_today_recent_days_and_dates() {
    for (seen, nearby, synced, expected) in [
        (
            "2026-10-28T14:02:00Z",
            false,
            "2026-10-28T14:02:00Z",
            "Last seen today 14:02",
        ),
        (
            "2026-10-27T14:02:00Z",
            false,
            "2026-10-27T14:02:00Z",
            "Last seen Tue",
        ),
        (
            "2026-10-20T14:02:00Z",
            false,
            "2026-10-20T14:02:00Z",
            "Last seen 2026-10-20",
        ),
        (
            "2026-10-28T14:32:00Z",
            true,
            "2026-10-26T14:32:00Z",
            "Nearby, synced 2 days ago",
        ),
    ] {
        let mut rt = runtime(
            crate::scenes::DASH
                .iter()
                .find(|(name, _)| *name == "settings-on")
                .unwrap()
                .1,
            true,
        );
        rt.update(|d, _| {
            d.settings.devices.truncate(1);
            let peer = &mut d.settings.devices[0];
            peer.nearby = nearby;
            peer.last_seen_ms = seen.parse::<Timestamp>().unwrap().as_millisecond();
            peer.last_synced_ms = synced.parse::<Timestamp>().unwrap().as_millisecond();
        });
        rt.frame(0.0);
        assert!(
            rt.elements()
                .iter()
                .any(|e| e.text.as_deref() == Some(expected)),
            "{expected}"
        );
    }
}

#[test]
fn relay_only_config_updates_keep_the_devices_and_last_sync() {
    let mut rt = runtime(
        crate::scenes::DASH
            .iter()
            .find(|(name, _)| *name == "settings-on")
            .unwrap()
            .1,
        true,
    );
    let devices = rt.state.settings.devices.clone();
    let last = rt.state.settings.sync.last.clone();
    rt.update(|d, _| {
        let mut config = d.settings.config.as_ref().unwrap().clone().unwrap();
        config.server_url = Some("https://sync.example.com".into());
        d.settings.apply_config(Some(config));
    });
    assert_eq!(rt.state.settings.devices, devices);
    assert_eq!(rt.state.settings.sync.last, last);
}

#[test]
fn settings_opens_on_general_with_reminders_visible_when_sync_is_on() {
    let mut rt = runtime(
        crate::scenes::DASH
            .iter()
            .find(|(name, _)| *name == "settings-general-mac")
            .unwrap()
            .1,
        true,
    );
    rt.update(|d, tx| open(d, Section::General, tx));
    rt.frame(0.0);
    assert_eq!(rt.state.settings.section, Section::General);
    let toggle = rt
        .elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some("break-reminder"))
        .unwrap();
    assert_eq!(toggle.rect, toggle.visible);
    click(&mut rt, "break-reminder");
    for key in [
        "break-every-trigger",
        "break-duration-trigger",
        "settings-done",
    ] {
        let control = rt
            .elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some(key))
            .unwrap();
        assert_eq!(control.rect, control.visible, "{key}");
    }
    assert!(rt.find("masked-code").is_none());
    assert!(rt.find("filter-input").is_none());
    click(&mut rt, "settings-sync");
    assert!(rt.find("masked-code").is_some());
    assert!(rt.find("break-reminder").is_none());
    assert!(rt.find("filter-input").is_none());
    click(&mut rt, "settings-hidden-sites");
    assert!(rt.find("filter-input").is_some());
    assert!(rt.find("masked-code").is_none());
}

#[test]
fn reopening_selects_general_or_the_requested_sync_section() {
    let mut rt = runtime(on, true);
    click(&mut rt, "settings-sync");
    click(&mut rt, "relay-toggle");
    click(&mut rt, "turn-off");
    click(&mut rt, "cancel-off");
    click(&mut rt, "settings-done");
    rt.update(|d, tx| open(d, Section::General, tx));
    rt.frame(0.0);
    assert_eq!(rt.state.settings.section, Section::General);
    assert!(rt.find("break-reminder").is_some());
    assert!(rt.find("masked-code").is_none());
    click(&mut rt, "settings-done");
    rt.update(|d, tx| open(d, Section::Sync, tx));
    rt.frame(0.0);
    assert_eq!(rt.state.settings.section, Section::Sync);
    let code = rt
        .elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some("masked-code"))
        .unwrap();
    assert_eq!(code.rect, code.visible);
}

fn assert_visible(rt: &Runtime<Dash>, key: &str) {
    let control = rt
        .elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some(key))
        .unwrap();
    assert_eq!(control.rect, control.visible, "{key}: {control:?}");
}

fn scroll_body_to_end(rt: &mut Runtime<Dash>) {
    let (x, y) = rt.find("settings-body").unwrap();
    rt.wheel(x, y, -2000.0);
    for _ in 0..60 {
        rt.frame(1.0 / 60.0);
    }
}

#[test]
fn switching_sections_reveals_the_top_control_after_scrolling() {
    let mut rt = runtime(on, true);
    rt.update(|d, _| {
        d.settings.filters = Some((0..20).map(|i| format!("site{i}.example.com")).collect())
    });
    click(&mut rt, "settings-sync");
    scroll_body_to_end(&mut rt);
    let status = rt
        .elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some("sync-status"))
        .unwrap();
    assert_ne!(status.rect, status.visible);
    click(&mut rt, "settings-hidden-sites");
    assert_visible(&rt, "filter-site0.example.com");
    scroll_body_to_end(&mut rt);
    click(&mut rt, "settings-sync");
    assert_visible(&rt, "sync-status");
}

#[test]
fn reopening_a_scrolled_section_reveals_its_top_control() {
    let mut rt = runtime(on, true);
    click(&mut rt, "settings-sync");
    scroll_body_to_end(&mut rt);
    click(&mut rt, "settings-done");
    rt.update(|d, tx| open(d, Section::Sync, tx));
    rt.frame(0.0);
    assert_visible(&rt, "sync-status");
}

#[test]
fn opening_an_open_overlay_preserves_section_and_scroll() {
    for section in [Section::Sync, Section::HiddenSites] {
        let mut rt = runtime(on, true);
        rt.update(|d, _| {
            d.settings.section = section;
            d.settings.filters = Some((0..20).map(|i| format!("site{i}.example.com")).collect());
        });
        rt.frame(0.0);
        scroll_body_to_end(&mut rt);
        let key = if section == Section::Sync {
            "sync-status"
        } else {
            "filter-site0.example.com"
        };
        let before = rt
            .elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some(key))
            .unwrap()
            .rect;
        rt.update(|d, tx| open(d, Section::General, tx));
        rt.frame(0.0);
        assert_eq!(rt.state.settings.section, section);
        let after = rt
            .elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some(key))
            .unwrap()
            .rect;
        assert_eq!(before, after);
    }
}

#[test]
fn filter_error_keeps_the_scrolled_input_and_problem_visible() {
    let mut rt = runtime(off, true);
    rt.update(|d, _| {
        d.settings.section = Section::HiddenSites;
        d.settings.filters = Some((0..20).map(|i| format!("site{i}.example.com")).collect());
        d.settings.filter_input.replace_text("cats");
    });
    rt.frame(0.0);
    scroll_body_to_end(&mut rt);
    assert_visible(&rt, "filter-input");
    click(&mut rt, "add-filter");
    assert_visible(&rt, "filter-input");
    assert_visible(&rt, "filter-problem");
    assert_eq!(rt.state.settings.section, Section::HiddenSites);
}

#[test]
fn section_tabs_keep_the_same_rect_for_every_section() {
    let mut rt = runtime(on, true);
    let rect = rt
        .elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some("settings-sections"))
        .unwrap()
        .rect;
    for key in ["settings-sync", "settings-hidden-sites", "settings-general"] {
        click(&mut rt, key);
        assert_eq!(
            rt.elements()
                .into_iter()
                .find(|e| e.key.as_deref() == Some("settings-sections"))
                .unwrap()
                .rect,
            rect
        );
    }
    let card = rt
        .elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some("settings"))
        .unwrap();
    assert_eq!(card.rect[3], 520.0);
}

#[test]
fn switching_sections_closes_the_break_preset() {
    let mut rt = runtime(
        |d| {
            off(d);
            d.settings.breaks.as_mut().unwrap().enabled = true;
            d.settings.section = Section::Sync;
            d.settings.breaks_picking = Some(true);
        },
        true,
    );
    click(&mut rt, "settings-general");
    assert_eq!(rt.state.settings.section, Section::General);
    assert_eq!(rt.state.settings.breaks_picking, None);
    assert!(rt.find("option0").is_none());
}

#[test]
fn general_shows_loading_until_breaks_arrive() {
    let mut rt = runtime(off, true);
    rt.update(|d, _| {
        d.settings.breaks = None;
        d.settings.working = true;
    });
    rt.frame(0.0);
    assert_visible(&rt, "general-loading");
    rt.update(|d, _| d.settings.breaks = Some(Default::default()));
    rt.frame(0.0);
    assert!(rt.find("general-loading").is_none());
    assert_visible(&rt, "break-reminder");
}

#[test]
fn errors_stay_in_their_section_and_fresh_open_clears_them_and_confirm_off() {
    let mut rt = runtime(on, true);
    rt.update(|d, _| d.settings.error = Some((Section::Sync, "Could not join.".into())));
    rt.frame(0.0);
    assert!(rt.find("settings-error").is_none());
    click(&mut rt, "settings-sync");
    assert!(rt.find("settings-error").is_some());
    click(&mut rt, "settings-hidden-sites");
    assert!(rt.find("settings-error").is_none());
    rt.update(|d, tx| {
        d.overlay = Overlay::None;
        d.settings.confirm_off = true;
        d.settings.filter_error = Some("Old error".into());
        open(d, Section::General, tx);
    });
    rt.frame(0.0);
    assert!(rt.state.settings.error.is_none());
    assert!(rt.state.settings.filter_error.is_none());
    assert!(rt.find("confirm-off").is_none());
}

#[test]
fn settings_card_fits_the_window_with_twenty_point_margins() {
    let mut rt = runtime(on, true);
    for (height, expected) in [(400.0, 360.0), (560.0, 520.0), (800.0, 520.0)] {
        rt.set_viewport((720.0, height), 1.0);
        for _ in 0..60 {
            rt.frame(1.0 / 60.0);
        }
        let card = rt
            .elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some("settings"))
            .unwrap();
        assert_eq!(card.rect[3], expected);
        assert_eq!(card.rect[1], (height - expected) / 2.0);
        assert_visible(&rt, "settings-done");
    }
}
