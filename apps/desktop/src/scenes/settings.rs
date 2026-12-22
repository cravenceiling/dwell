//! Deterministic settings, panel and startup failure fixtures.

use crate::breaks::{Breaks, State};
use crate::busy::Busy;
use crate::sync::{LastSync, SyncView};
use crate::ui::dash::{Dash, Overlay};
use crate::ui::fatal::Fatal;
use crate::ui::panel::Panel;
use crate::ui::settings::{Autostart, Prefs, Section};
use dwell_core::{BreakReminder, PeerInfo, Platform, SyncConfig, SyncReport};
use rune::TextEdit;

pub const CODE: &str = "7KQ2-M3XP-R2D9-WF4H-B8TN-C6JV-Q1ZE-HY5G-4MRA-T0VD-9XKP-E3NW-J7FB-2QHS";

fn open(s: &mut Dash) {
    s.selected = jiff::civil::date(2026, 10, 28);
    s.load_now();
    s.overlay = Overlay::Settings;
    s.settings = Prefs::new();
    s.settings.section = Section::Sync;
    s.settings.autostart = None;
    s.settings.safari = None;
    s.settings.config = Some(None);
    s.settings.breaks = Some(Default::default());
    s.settings.filters = Some(Vec::new());
    s.settings.server = TextEdit::new("https://sync.example.com");
}

pub fn off(s: &mut Dash) {
    open(s);
    s.settings.server = TextEdit::new("");
}
pub fn off_invalid(s: &mut Dash) {
    on(s);
    s.settings.relay_expanded = true;
    s.settings.server = TextEdit::new("ftp://x");
}
fn hidden(s: &mut Dash) {
    off(s);
    s.settings.section = Section::HiddenSites;
}
pub fn hidden_sites(s: &mut Dash) {
    hidden(s);
    s.settings.filters = Some(vec!["example.com".into()]);
}
pub fn hidden_invalid(s: &mut Dash) {
    hidden(s);
    s.settings.filter_input = TextEdit::new("cats");
    s.settings.filter_error = Some("Enter a website domain, such as example.com.".into());
}

pub fn joining(s: &mut Dash) {
    open(s);
    s.settings.join = Some(TextEdit::new("7KQ2-M3XP-R2D9-WF4H"));
}
pub fn on(s: &mut Dash) {
    open(s);
    let at = jiff::civil::date(2026, 10, 28)
        .at(14, 32, 0, 0)
        .to_zoned(s.shared.tz.clone())
        .unwrap()
        .timestamp();
    s.settings.apply_config(Some(SyncConfig {
        server_url: None,
        sync_code: CODE.into(),
    }));
    s.settings.sync = SyncView {
        running: false,
        configured: true,
        last: Some(LastSync::Ok {
            at,
            report: SyncReport {
                pushed_spans: 18,
                pulled_spans: 342,
                skipped_batches: 0,
                peers: 1,
                peer_errors: vec![],
                relay_error: None,
                finished_at_ms: at.as_millisecond(),
            },
        }),
    };
    s.settings.devices = vec![
        PeerInfo {
            device_id: "phone".into(),
            name: "Pixel 9".into(),
            platform: Platform::Android,
            last_seen_ms: at.as_millisecond(),
            last_synced_ms: at.as_millisecond() - 120_000,
            nearby: true,
        },
        PeerInfo {
            device_id: "laptop".into(),
            name: "Linux laptop".into(),
            platform: Platform::Linux,
            last_seen_ms: at.as_millisecond() - 86_400_000,
            last_synced_ms: at.as_millisecond() - 86_400_000,
            nearby: false,
        },
    ];
}
pub fn on_revealed(s: &mut Dash) {
    on(s);
    s.settings.reveal_code = true;
}
pub fn qr(s: &mut Dash) {
    on(s);
    s.settings.show_qr = true;
}
pub fn relay(s: &mut Dash) {
    on(s);
    s.settings
        .config
        .as_mut()
        .unwrap()
        .as_mut()
        .unwrap()
        .server_url = Some("https://sync.example.com".into());
    s.settings.server = TextEdit::new("https://sync.example.com");
    s.settings.relay_expanded = true;
}
pub fn peer_error(s: &mut Dash) {
    on(s);
    if let Some(LastSync::Ok { report, .. }) = &mut s.settings.sync.last {
        report.peer_errors = vec!["network: connection reset by peer".into()];
    }
}
pub fn relay_unreachable(s: &mut Dash) {
    relay(s);
    s.settings.relay_expanded = false;
    if let Some(LastSync::Ok { report, .. }) = &mut s.settings.sync.last {
        report.relay_error = Some(dwell_core::DwellError::Network("connection refused".into()));
    }
}
pub fn waiting(s: &mut Dash) {
    on(s);
    s.settings.devices.clear();
    s.settings.sync.last = None;
}
pub fn running(s: &mut Dash) {
    on(s);
    s.settings.sync.running = true;
}
pub fn failed(s: &mut Dash) {
    relay(s);
    let Some(LastSync::Ok { at, .. }) = s.settings.sync.last else {
        unreachable!()
    };
    s.settings.sync.last = Some(LastSync::Failed { at,
        message: "Couldn't reach the sync server or read its answer. Check the address and your connection.".into() });
}
pub fn skipped(s: &mut Dash) {
    relay(s);
    if let Some(LastSync::Ok { report, .. }) = &mut s.settings.sync.last {
        report.skipped_batches = 1;
    }
}
pub fn breaks(s: &mut Dash) {
    off(s);
    s.settings.section = Section::General;
    s.settings.breaks = Some(dwell_core::BreakReminder {
        enabled: true,
        ..Default::default()
    });
}

pub fn general(s: &mut Dash) {
    on(s);
    s.settings.section = Section::General;
}

pub fn general_mac(s: &mut Dash) {
    general(s);
    s.settings.autostart = Some(Autostart {
        on: true,
        note: None,
    });
    s.settings.safari = Some(false);
}

pub fn panel(s: &mut Panel) {
    s.today = Some(crate::ui::panel::read(&s.shared).unwrap());
    s.sync.configured = true;
    let mut breaks = Breaks::new(BreakReminder {
        enabled: true,
        every_ms: 1_200_000,
        break_ms: 20_000,
    });
    breaks.state = State::Counting {
        since_ms: crate::demo::now(&s.shared.tz).as_millisecond() - 8 * 60_000,
    };
    *s.shared.breaks.lock().unwrap() = breaks;
}
pub fn panel_syncing(s: &mut Panel) {
    panel(s);
    s.sync.running = true;
}
pub fn panel_call(s: &mut Panel) {
    panel(s);
    let mut breaks = s.shared.breaks.lock().unwrap();
    breaks.state = State::Held;
    breaks.busy = Busy::Call("Zoom".into());
}
pub fn panel_sharing(s: &mut Panel) {
    panel(s);
    let mut breaks = s.shared.breaks.lock().unwrap();
    breaks.state = State::Held;
    breaks.busy = Busy::Sharing;
}
pub fn panel_paused(s: &mut Panel) {
    panel(s);
    s.shared.breaks.lock().unwrap().paused_until =
        Some(crate::demo::now(&s.shared.tz).as_millisecond() + 35 * 60_000);
}
pub fn panel_unknown(s: &mut Panel) {
    panel(s);
    s.shared.breaks.lock().unwrap().busy = Busy::Unknown;
}
pub fn panel_no_breaks(s: &mut Panel) {
    panel(s);
    *s.shared.breaks.lock().unwrap() = Breaks::default();
}

pub fn db_error(s: &mut Fatal) {
    s.title = "Cannot open the database".into();
    s.body = "Dwell couldn't read its database. The database file could not be opened.".into();
}
pub fn track_error(s: &mut Fatal) {
    s.title = "Dwell can't track apps".into();
    s.body = "No supported desktop session was found.".into();
}
