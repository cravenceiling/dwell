//! Settings stays in the dashboard so drafts survive closing the overlay.

use crate::platform::{self, Pref};
use crate::sync::{self, LastSync, SyncView, Trigger};
use crate::ui::dash::{Dash, Overlay};
use crate::ui::font;
use dwell_core::{BreakReminder, PeerInfo, SyncConfig};
use jiff::{Timestamp, tz::TimeZone};
use rune::{Color, El, TextEdit, Tx, col, el, row, text};
use rune_kit::{Button, ButtonVariant, Kit, Loader, Select, SelectAppearance, Switch, TextInput};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Section {
    General,
    Sync,
    HiddenSites,
}

pub struct Prefs {
    pub section: Section,
    pub config: Option<Option<SyncConfig>>,
    pub server: TextEdit,
    pub join: Option<TextEdit>,
    pub join_draft: String,
    pub working: bool,
    pub error: Option<(Section, String)>,
    pub reveal_code: bool,
    pub show_qr: bool,
    pub relay_expanded: bool,
    pub devices: Vec<PeerInfo>,
    pub copied_until: Option<Instant>,
    pub confirm_off: bool,
    pub sync: SyncView,
    pub autostart: Option<Autostart>,
    /// A login item change is in flight; the switch waits so results can't land out of order.
    pub autostart_busy: bool,
    pub safari: Option<bool>,
    pub breaks: Option<BreakReminder>,
    pub breaks_busy: bool,
    pub breaks_picking: Option<bool>,
    pub filters: Option<Vec<String>>,
    pub filter_input: TextEdit,
    pub filter_error: Option<String>,
    pub filter_busy: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Autostart {
    pub on: bool,
    pub note: Option<String>,
}

impl Prefs {
    pub fn new() -> Prefs {
        Prefs {
            section: Section::General,
            breaks: None,
            breaks_busy: false,
            breaks_picking: None,
            config: None,
            server: TextEdit::new(""),
            join: None,
            join_draft: String::new(),
            working: false,
            error: None,
            reveal_code: false,
            show_qr: false,
            relay_expanded: false,
            devices: vec![],
            copied_until: None,
            confirm_off: false,
            sync: SyncView::default(),
            autostart: None,
            autostart_busy: false,
            safari: platform::read_pref(Pref::RecordSafariSites),
            filters: None,
            filter_input: TextEdit::new(""),
            filter_error: None,
            filter_busy: false,
        }
    }

    pub fn apply_config(&mut self, config: Option<SyncConfig>) {
        if self
            .config
            .as_ref()
            .and_then(Option::as_ref)
            .map(|c| &c.sync_code)
            != config.as_ref().map(|c| &c.sync_code)
        {
            self.reveal_code = false;
            self.show_qr = false;
            self.devices.clear();
            self.copied_until = None;
        }
        self.server.replace_text(
            config
                .as_ref()
                .and_then(|c| c.server_url.as_deref())
                .unwrap_or(""),
        );
        self.config = Some(config);
    }

    fn begin_join(&mut self) {
        self.join = Some(TextEdit::new(&self.join_draft));
    }
    fn cancel_join(&mut self) {
        if let Some(edit) = self.join.take() {
            self.join_draft = edit.text.clone();
        }
    }
}

/// Every way into Settings goes through here, so it never shows before the saved state.
pub fn open(d: &mut Dash, section: Section, tx: &mut Tx) {
    if d.overlay != Overlay::Settings {
        d.settings.section = section;
        d.settings.breaks_picking = None;
        d.settings.error = None;
        d.settings.filter_error = None;
        tx.scroll_to_y("settings-body", 0.0);
    }
    d.overlay = Overlay::Settings;
    d.settings.show_qr = false;
    d.settings.confirm_off = false;
    load(d, tx);
}

/// Loads the saved sync config and the login item state, once. A failed load retries on the
/// next open.
pub fn load(d: &mut Dash, tx: &mut Tx) {
    if (d.settings.config.is_some() && d.settings.breaks.is_some() && d.settings.filters.is_some())
        || d.settings.working
    {
        return;
    }
    d.settings.working = true;
    let shared = d.shared.clone();
    // SMAppService status is an XPC round trip, so it stays off the UI thread too.
    let read = move || {
        let config = shared
            .store
            .sync_config()
            .map_err(|e| crate::format::error("load sync settings", &e));
        let breaks = shared
            .store
            .break_reminder()
            .map_err(|e| crate::format::error("load break reminders", &e));
        let filters = shared
            .store
            .site_filters()
            .map_err(|e| crate::format::error("load hidden sites", &e));
        (config, breaks, filters, platform::autostart())
    };
    let loaded = |d: &mut Dash, (config, breaks, filters, autostart), _: &mut Tx| {
        let autostart: Option<bool> = autostart;
        let config: Result<Option<SyncConfig>, String> = config;
        let breaks: Result<BreakReminder, String> = breaks;
        d.settings.working = false;
        d.settings.error = None;
        d.settings.autostart = autostart.map(|on| Autostart { on, note: None });
        // A half that loaded on an earlier open keeps its state, so a retry for the other half
        // can't discard an edit or overwrite a save still in flight.
        match config {
            _ if d.settings.config.is_some() => {}
            Ok(config) => {
                d.shared.sync.lock().unwrap().configured = config.is_some();
                d.settings.sync = d.shared.sync.lock().unwrap().view();
                d.settings.apply_config(config);
                sync::broadcast(&d.shared);
            }
            Err(error) => d.settings.error = Some((Section::Sync, error)),
        }
        match breaks {
            _ if d.settings.breaks.is_some() => {}
            Ok(breaks) => d.settings.breaks = Some(breaks),
            Err(error) => d.settings.error = Some((Section::General, error)),
        }
        match filters {
            Ok(filters) => {
                d.settings.filters = Some(filters);
                d.settings.filter_error = None;
            }
            Err(error) => d.settings.filter_error = Some(error),
        }
        true
    };
    match d.shared.ui.get() {
        Some(ui) => crate::jobs::spawn(ui.dash.clone(), read, loaded),
        // No windows (tests): load in place.
        None => {
            loaded(d, read(), tx);
        }
    }
}

fn save_breaks(d: &mut Dash, config: BreakReminder, tx: &mut Tx) {
    if d.settings.breaks_busy {
        return;
    }
    d.settings.breaks_busy = true;
    d.settings.breaks_picking = None;
    let shared = d.shared.clone();
    let save = move || {
        shared
            .store
            .set_break_reminder(config)
            .map_err(|e| crate::format::error("save break reminders", &e))
    };
    let saved = move |d: &mut Dash, result: Result<(), String>, _: &mut Tx| {
        d.settings.breaks_busy = false;
        match result {
            Ok(()) => {
                d.settings.breaks = Some(config);
                d.settings.error = None;
                let mut breaks = d.shared.breaks.lock().unwrap();
                d.shared.break_action(breaks.configure(config));
            }
            Err(error) => d.settings.error = Some((Section::General, error)),
        }
        true
    };
    match d.shared.ui.get() {
        Some(ui) => crate::jobs::spawn(ui.dash.clone(), save, saved),
        None => {
            saved(d, save(), tx);
        }
    }
}

pub fn change_filter(d: &mut Dash, site: String, add: bool, tx: &mut Tx) {
    d.confirm_filter = None;
    if d.settings.filter_busy {
        return;
    }
    d.settings.filter_busy = true;
    d.settings.filter_error = None;
    let shared = d.shared.clone();
    let change = move || {
        if add {
            shared.store.add_site_filter(site)?;
        } else {
            shared.store.remove_site_filter(site)?;
        }
        shared.store.site_filters()
    };
    let done =
        move |d: &mut Dash, result: Result<Vec<String>, dwell_core::DwellError>, tx: &mut Tx| {
            d.settings.filter_busy = false;
            match result {
                Ok(filters) => {
                    d.settings.filters = Some(filters);
                    if add {
                        d.settings.filter_input.replace_text("");
                    }
                    d.popover = None;
                    d.hovered = None;
                    d.load = crate::ui::dash::Load::Loading;
                    d.week = crate::ui::dash::WeekLoad::Loading;
                    d.refresh(tx);
                    if let Some(ui) = d.shared.ui.get() {
                        ui.panel.update_if(|p, tx| p.refresh(tx));
                        sync::run(&d.shared, Trigger::Manual);
                    }
                }
                Err(error) => {
                    if d.overlay == Overlay::Settings {
                        d.settings.section = Section::HiddenSites;
                    } else {
                        open(d, Section::HiddenSites, tx);
                    }
                    d.settings.filter_error = Some(match error {
                        dwell_core::DwellError::InvalidArgument(message) => message,
                        error => crate::format::error("save hidden sites", &error),
                    });
                    tx.scroll_into_view("filter-problem");
                }
            }
            true
        };
    match d.shared.ui.get() {
        Some(ui) => crate::jobs::spawn(ui.dash.clone(), change, done),
        None => {
            done(d, change(), tx);
        }
    }
}

fn toggle_autostart(d: &mut Dash) {
    if d.settings.autostart_busy {
        return;
    }
    let (Some(auto), Some(ui)) = (&mut d.settings.autostart, d.shared.ui.get()) else {
        return;
    };
    let on = !auto.on;
    auto.on = on;
    auto.note = None;
    d.settings.autostart_busy = true;
    // Register and unregister are XPC round trips that can wait on the login items notice.
    crate::jobs::spawn(
        ui.dash.clone(),
        move || match platform::set_autostart(on) {
            Ok(note) => Autostart {
                on: platform::autostart().unwrap_or(on),
                note,
            },
            Err(error) => Autostart {
                on: platform::autostart().unwrap_or(!on),
                note: Some(error),
            },
        },
        |d, result, _| {
            d.settings.autostart_busy = false;
            d.settings.autostart = Some(result);
            true
        },
    );
}

pub fn server_problem(value: &str) -> Option<&'static str> {
    let value = value.trim();
    if value.is_empty() {
        return None;
    }
    let Some(rest) = value
        .strip_prefix("https://")
        .or_else(|| value.strip_prefix("http://"))
    else {
        return Some(
            "Enter the full address, starting with https://. For example, https://sync.example.com.",
        );
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let host = authority.rsplit('@').next().unwrap_or_default();
    let valid = if let Some(ipv6) = host.strip_prefix('[') {
        ipv6.split_once(']').is_some_and(|(ip, port)| {
            ip.parse::<std::net::Ipv6Addr>().is_ok()
                && (port.is_empty()
                    || port
                        .strip_prefix(':')
                        .is_some_and(|p| p.parse::<u16>().is_ok()))
        })
    } else {
        let (host, port) = host
            .split_once(':')
            .map_or((host, None), |(h, p)| (h, Some(p)));
        !host.is_empty()
            && !host
                .chars()
                .any(|c| c.is_whitespace() || matches!(c, '\\' | '[' | ']'))
            && port.is_none_or(|p| p.parse::<u16>().is_ok())
    };
    (!valid).then_some(
        "That doesn't look like a server address. For example, https://sync.example.com.",
    )
}

fn valid_server(p: &Prefs) -> bool {
    server_problem(&p.server.text).is_none()
}

enum Action {
    Create,
    Join,
    Save,
    Off,
}

fn act(d: &mut Dash, action: Action, tx: &mut Tx) {
    if d.settings.working {
        return;
    }
    if matches!(action, Action::Save) && !valid_server(&d.settings) {
        return;
    }
    let code = match action {
        Action::Join => match &d.settings.join {
            Some(edit) if !edit.text.is_empty() => edit.text.clone(),
            _ => return,
        },
        Action::Save => match d.settings.config.as_ref().and_then(Option::as_ref) {
            Some(c) if c.server_url.as_deref().unwrap_or("") != d.settings.server.text => {
                c.sync_code.clone()
            }
            _ => return,
        },
        _ => String::new(),
    };
    if matches!(action, Action::Save) {
        d.settings.working = true;
        d.settings.error = None;
        let shared = d.shared.clone();
        let server = d.settings.server.text.trim().to_owned();
        let save = move || {
            shared
                .store
                .set_relay_url((!server.is_empty()).then_some(server))
                .and_then(|()| shared.store.sync_config())
                .map_err(|e| crate::format::error("save relay", &e))
        };
        let saved = |d: &mut Dash, result: Result<Option<SyncConfig>, String>, _: &mut Tx| {
            d.settings.working = false;
            match result {
                Ok(config) => {
                    d.settings.apply_config(config);
                    if d.shared.ui.get().is_some() {
                        sync::run(&d.shared, Trigger::Manual);
                    }
                }
                Err(error) => d.settings.error = Some((Section::Sync, error)),
            }
            true
        };
        match d.shared.ui.get() {
            Some(ui) => crate::jobs::spawn(ui.dash.clone(), save, saved),
            None => {
                saved(d, save(), tx);
            }
        }
        return;
    }
    let Some(ui) = d.shared.ui.get() else {
        return;
    };
    let handle = ui.dash.clone();
    d.settings.working = true;
    d.settings.error = None;
    d.settings.confirm_off = false;
    let done = move |result: Result<(), String>| {
        handle.update(move |d, _| {
            d.settings.working = false;
            match result {
                Ok(()) => {
                    d.settings.join = None;
                    d.settings.join_draft.clear();
                }
                Err(error) => d.settings.error = Some((Section::Sync, error)),
            }
        })
    };
    match action {
        Action::Create => sync::create(&d.shared, String::new(), done),
        Action::Join => sync::configure(&d.shared, String::new(), code, done),
        Action::Save => unreachable!(),
        Action::Off => sync::turn_off(&d.shared, done),
    }
}

fn copy(d: &mut Dash, tx: &mut Tx) {
    let Some(c) = d.settings.config.as_ref().and_then(Option::as_ref) else {
        return;
    };
    tx.copy_secret(c.sync_code.clone(), Duration::from_secs(60));
    let until = Instant::now() + Duration::from_millis(1500);
    d.settings.copied_until = Some(until);
    tx.wake_after(Duration::from_millis(1500));
    if let Some(ui) = d.shared.ui.get() {
        let handle = ui.dash.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(1500));
            handle.update_if(move |d, _| {
                if d.settings.copied_until != Some(until) {
                    return false;
                }
                d.settings.copied_until = None;
                true
            });
        });
    }
}

pub fn two_lines(code: &str) -> String {
    let groups: Vec<_> = code.split('-').collect();
    let half = groups.len().div_ceil(2);
    format!("{}\n{}", groups[..half].join("-"), groups[half..].join("-"))
}

fn last_sync(p: &Prefs, k: &Kit, tz: &TimeZone) -> El {
    let clock = |at: Timestamp| at.to_zoned(tz.clone()).strftime("%H:%M").to_string();
    let (label, color) = if p.sync.running {
        ("Syncing…".into(), k.c.text_muted)
    } else {
        match &p.sync.last {
            None => ("Not yet".into(), k.c.text_muted),
            Some(LastSync::Failed { at, message }) => {
                (format!("At {} · {message}", clock(*at)), k.c.danger.fg)
            }
            Some(LastSync::Ok { at, report }) => (
                format!(
                    "At {} · {} sent, {} received total",
                    clock(*at),
                    report.pushed_spans,
                    report.pulled_spans
                ),
                k.c.text_muted,
            ),
        }
    };
    let mut content = col()
        .w_full()
        .gap(6.0)
        .child(text("Last sync").font(font::LABEL).color(k.c.text_base))
        .child(
            row()
                .w_full()
                .gap(6.0)
                .center_y()
                .children(p.sync.running.then(|| Loader::new().size(12.0).build(k)))
                .child(
                    text(label)
                        .key("last-sync")
                        .font(font::BODY)
                        .color(color)
                        .wrap()
                        .grow(1.0),
                ),
        );
    let relay = p
        .config
        .as_ref()
        .and_then(Option::as_ref)
        .is_some_and(|c| c.server_url.is_some());
    let lan = match &p.sync.last {
        Some(LastSync::Ok { report, .. }) if report.peers > 0 => format!(
            "LAN: {} device{} synced",
            report.peers,
            if report.peers == 1 { "" } else { "s" }
        ),
        Some(LastSync::Ok { .. }) => "LAN: no nearby devices synced".into(),
        Some(LastSync::Failed { .. }) => "LAN: result unavailable".into(),
        _ => "LAN: waiting for nearby devices".into(),
    };
    content = content.child(
        text(lan)
            .key("lan-result")
            .font(font::BODY)
            .color(k.c.text_muted)
            .wrap()
            .w_full(),
    );
    let relay_status = if !relay {
        "Relay: off".to_owned()
    } else {
        match &p.sync.last {
            Some(LastSync::Ok { report, .. }) => match &report.relay_error {
                Some(error) => format!("Relay: {}", crate::format::user_message(error)),
                None => "Relay: synced".into(),
            },
            Some(LastSync::Failed { .. }) => "Relay: result unavailable".into(),
            None => "Relay: not yet synced".into(),
        }
    };
    content = content.child(
        text(relay_status)
            .key("relay-result")
            .font(font::BODY)
            .color(k.c.text_muted)
            .wrap()
            .w_full(),
    );
    if let Some(LastSync::Ok { report, .. }) = &p.sync.last {
        for (index, error) in report.peer_errors.iter().enumerate() {
            content = content.child(
                text(if error.starts_with("storage:") {
                    "Dwell couldn't save nearby device data. Try again."
                } else if error == "peer refused the sync code" {
                    "A nearby device uses a different sync code."
                } else {
                    "Couldn't finish syncing with a nearby device. Dwell will try again."
                })
                .key(format!("peer-error-{index}"))
                .font(font::BODY)
                .color(k.c.warning.fg)
                .wrap()
                .w_full(),
            );
        }
    }
    if !p.sync.running
        && let Some(LastSync::Ok { report, .. }) = &p.sync.last
        && report.skipped_batches > 0
    {
        let n = report.skipped_batches;
        let message = if n == 1 {
            "1 batch on the server couldn't be read and was skipped. A device may use a different sync code.".into()
        } else {
            format!(
                "{n} batches on the server couldn't be read and were skipped. A device may use a different sync code."
            )
        };
        content = content.child(
            text(message)
                .key("skipped-warning")
                .font(font::BODY)
                .color(k.c.warning.fg)
                .wrap()
                .w_full(),
        );
    }
    content
}

/// Popups mount above the modal so its scroll area cannot clip the preset menus.
pub fn view(d: &Dash, k: &Kit, popups: &mut Vec<El>) -> El {
    let secondary = crate::palette::secondary_ink(k.dark).lch();
    let mut settings_kit = k.clone();
    // The kit's page-muted ink falls below 4.5:1 on the raised light settings card.
    settings_kit.c.text_muted =
        rune::color::oklch(secondary.l as f32, secondary.c as f32, secondary.h as f32);
    settings_kit.c.text_faint = settings_kit.c.text_muted;
    settings_kit.c.bg_icon_button_contrast = rune::color::oklch(0.53, 0.189, 262.0);
    settings_kit.c.submit_fg = Color::WHITE;
    let k = &settings_kit;
    let p = &d.settings;
    let loaded = p.config.is_some();
    let config = p.config.as_ref().and_then(Option::as_ref);
    let problem = server_problem(&p.server.text);
    let status = if !loaded && !p.working {
        // The load failed; its error shows below and the next open retries.
        row()
    } else if !loaded {
        // Until the saved config is known, Create and Join must not be offered over it.
        row()
            .label("Loading")
            .child(Loader::new().size(12.0).build(k))
    } else if config.is_some() {
        crate::ui::dash_view::accent(row())
            .child(el().size(5.0, 5.0).radius(2.5).fill(Color::WHITE))
            .child(text("On").font(font::LABEL).color(Color::WHITE))
    } else {
        row()
            .fill(k.c.layer_03)
            .child(text("Off").font(font::LABEL).color(k.c.text_base))
    }
    .key("sync-status")
    .h(22.0)
    .px(9.0)
    .gap(6.0)
    .center()
    .radius(11.0);
    let mut form = col().w_full().gap(14.0);
    if p.section == Section::Sync {
        form = form.child(row().w_full().child(status));
        if loaded {
            if let Some(config) = config {
                let mut code_row = row()
                    .w_full()
                    .center_y()
                    .gap(8.0)
                    .child(text("Sync code").font(font::LABEL).color(k.c.text_base))
                    .child(el().grow(1.0));
                if !p.reveal_code {
                    code_row = code_row.child(
                        text("••••-••••-••••-…")
                            .key("masked-code")
                            .label("Hidden")
                            .font(font::BODY.mono())
                            .color(k.c.text_muted),
                    );
                }
                form = form.child(
                    code_row
                        .child(
                            Button::new(if p.reveal_code { "Hide" } else { "Show" })
                                .on_press(|d: &mut Dash| {
                                    d.settings.reveal_code = !d.settings.reveal_code
                                })
                                .build(k)
                                .key("reveal-code"),
                        )
                        .child(
                            Button::new(if p.copied_until.is_some_and(|t| t > Instant::now()) {
                                "Copied"
                            } else {
                                "Copy"
                            })
                            .on_press(copy)
                            .build(k)
                            .key("copy-code"),
                        )
                        .child(
                            Button::new("Show QR Code")
                                .on_press(|d: &mut Dash| d.settings.show_qr = true)
                                .build(k)
                                .key("show-qr"),
                        ),
                );
                if p.reveal_code {
                    form = form.child(
                        text(two_lines(&config.sync_code))
                            .key("revealed-code")
                            .font(font::BODY.mono())
                            .color(k.c.text_base)
                            .selectable(true)
                            .w_full(),
                    );
                }
                form = form.child(last_sync(p, k, &d.shared.tz));
                let now = if d.shared.demo {
                    match &p.sync.last {
                        Some(LastSync::Ok { at, .. } | LastSync::Failed { at, .. }) => {
                            at.as_millisecond()
                        }
                        None => crate::platform::now_ms(),
                    }
                } else {
                    crate::platform::now_ms()
                };
                let mut devices = col()
                    .w_full()
                    .gap(8.0)
                    .child(text("Devices").font(font::LABEL).color(k.c.text_base));
                if !p.devices.iter().any(|peer| peer.nearby) {
                    devices = devices.child(
                        text("No nearby devices")
                            .key("no-nearby")
                            .font(font::BODY)
                            .color(k.c.text_muted),
                    );
                }
                for peer in &p.devices {
                    let status = {
                        if peer.nearby {
                            if peer.last_synced_ms == 0 {
                                "Nearby, waiting to sync".into()
                            } else {
                                let minutes = (now - peer.last_synced_ms).max(0) / 60_000;
                                if minutes == 0 {
                                    "Nearby, synced just now".into()
                                } else if minutes < 60 {
                                    format!("Nearby, synced {minutes} min ago")
                                } else if minutes < 1440 {
                                    format!("Nearby, synced {} hr ago", minutes / 60)
                                } else {
                                    format!("Nearby, synced {} days ago", minutes / 1440)
                                }
                            }
                        } else if peer.last_seen_ms == 0 {
                            "Not nearby yet".into()
                        } else {
                            let seen = Timestamp::from_millisecond(peer.last_seen_ms)
                                .unwrap()
                                .to_zoned(d.shared.tz.clone());
                            let today = Timestamp::from_millisecond(now)
                                .unwrap()
                                .to_zoned(d.shared.tz.clone())
                                .date();
                            let days = today.since(seen.date()).unwrap().get_days();
                            let label = if days == 0 {
                                format!("today {}", seen.strftime("%H:%M"))
                            } else if (1..7).contains(&days) {
                                seen.strftime("%a").to_string()
                            } else {
                                seen.strftime("%Y-%m-%d").to_string()
                            };
                            format!("Last seen {label}")
                        }
                    };
                    devices = devices.child(
                        row()
                            .w_full()
                            .gap(10.0)
                            .center_y()
                            .child(el().size(6.0, 6.0).radius(3.0).fill(if peer.nearby {
                                k.c.success.fg
                            } else {
                                k.c.text_muted
                            }))
                            .child(
                                col()
                                    .grow(1.0)
                                    .min_w(0.0)
                                    .gap(3.0)
                                    .child(
                                        text(&peer.name)
                                            .font(font::BODY)
                                            .color(k.c.text_base)
                                            .truncate()
                                            .w_full(),
                                    )
                                    .child(
                                        text(status)
                                            .font(font::BODY)
                                            .color(k.c.text_muted)
                                            .wrap()
                                            .w_full(),
                                    ),
                            ),
                    );
                }
                form = form.child(devices);
                form = form.child(
                    row().w_full().child(
                        Button::new(if p.relay_expanded {
                            "▾ Relay server (optional)"
                        } else {
                            "▸ Relay server (optional)"
                        })
                        .variant(ButtonVariant::Ghost)
                        .expanded(p.relay_expanded)
                        .on_press(|d: &mut Dash| {
                            d.settings.relay_expanded = !d.settings.relay_expanded
                        })
                        .build(k)
                        .px(0.0)
                        .key("relay-toggle"),
                    ),
                );
                if p.relay_expanded {
                    form = form.child(col().w_full().gap(7.0)
                    .child(text("Sync across networks with your own relay. Leave blank for LAN only.")
                        .font(font::BODY).color(k.c.text_muted).wrap().w_full())
                    .child(TextInput::new(&p.server).label("Relay server")
                        .placeholder("https://sync.example.com").width(None)
                        .invalid(problem.is_some()).disabled(p.working)
                        .on_edit(|d: &mut Dash| &mut d.settings.server)
                        .on_submit(|d: &mut Dash, tx| act(d, Action::Save, tx))
                        .build(k).key("server")));
                    if let Some(problem) = problem {
                        form = form.child(
                            text(problem)
                                .key("server-problem")
                                .font(font::BODY)
                                .color(k.c.danger.fg)
                                .wrap()
                                .w_full(),
                        );
                    }
                    if p.server.text != config.server_url.as_deref().unwrap_or("") {
                        form = form.child(
                            Button::new("Save Relay")
                                .disabled(!valid_server(p) || p.working)
                                .on_press(|d: &mut Dash, tx: &mut Tx| act(d, Action::Save, tx))
                                .build(k)
                                .key("save-server"),
                        );
                    }
                }
                let actions = row()
                    .w_full()
                    .gap(8.0)
                    .center_y()
                    .child(
                        Button::new("Turn Off Sync…")
                            .variant(ButtonVariant::Danger)
                            .on_press(|d: &mut Dash| d.settings.confirm_off = true)
                            .build(k)
                            .fill(k.c.danger.bg)
                            .border(1.0, k.c.danger.border)
                            .key("turn-off"),
                    )
                    .child(el().grow(1.0));
                form = form.child(
                    actions.child(
                        Button::new(if p.sync.running {
                            "Syncing…"
                        } else {
                            "Sync Now"
                        })
                        .disabled(p.sync.running)
                        .on_press(|d: &mut Dash| sync::run(&d.shared, Trigger::Manual))
                        .build(k)
                        .key("sync-now"),
                    ),
                );
            } else if let Some(join) = &p.join {
                form = form
                    .child(
                        col()
                            .w_full()
                            .gap(7.0)
                            .child(text("Sync code").font(font::LABEL).color(k.c.text_base))
                            .child(
                                rune::text_input(join, font::BODY.mono())
                                    .label("Sync code")
                                    .placeholder(
                                        "Paste a sync code or dwell://join link",
                                        k.c.text_muted,
                                    )
                                    .w_full()
                                    .min_h(80.0)
                                    .padding(10.0)
                                    .radius(7.0)
                                    .fill(k.c.bg_base)
                                    .border(1.0, k.c.border_weak)
                                    .color(k.c.text_base)
                                    .caret(k.c.text_base, k.selection())
                                    .on_edit(|d: &mut Dash| d.settings.join.as_mut().unwrap())
                                    .on_input_key(|d: &mut Dash, event, tx| {
                                        if event.key == rune::Key::Enter {
                                            act(d, Action::Join, tx);
                                            true
                                        } else {
                                            false
                                        }
                                    })
                                    .key("join-code"),
                            ),
                    )
                    .child(
                        row()
                            .w_full()
                            .gap(8.0)
                            .child(el().grow(1.0))
                            .child(
                                Button::new("Cancel")
                                    .on_press(|d: &mut Dash| d.settings.cancel_join())
                                    .build(k)
                                    .key("cancel-join"),
                            )
                            .child(
                                Button::new("Join")
                                    .variant(ButtonVariant::Submit)
                                    .disabled(join.text.trim().is_empty() || p.working)
                                    .on_press(|d: &mut Dash, tx: &mut Tx| act(d, Action::Join, tx))
                                    .build(k)
                                    .key("join")
                                    .default_button(),
                            ),
                    );
            } else {
                form = form.child(
                    row()
                        .w_full()
                        .gap(8.0)
                        .child(el().grow(1.0))
                        .child(
                            Button::new("Join…")
                                .disabled(p.working)
                                .on_press(|d: &mut Dash| d.settings.begin_join())
                                .build(k)
                                .key("begin-join"),
                        )
                        .child(
                            Button::new("Create Sync Code")
                                .variant(ButtonVariant::Submit)
                                .disabled(p.working)
                                .on_press(|d: &mut Dash, tx: &mut Tx| act(d, Action::Create, tx))
                                .build(k)
                                .key("create-code"),
                        ),
                );
            }
        }
        let footer = if config.is_some() {
            "Use this code on your other devices. Anyone with it can read your history, so keep it private. Nearby devices sync automatically and every 5 minutes.".to_owned()
        } else {
            format!(
                "Use one sync code on every device. Nearby devices sync directly, with no server. Sync sends app names, domains, times and this {}'s name, encrypted with the sync code.",
                platform::DEVICE_NOUN
            )
        };
        if loaded {
            form = form.child(
                text(footer)
                    .font(font::BODY)
                    .color(k.c.text_muted)
                    .wrap()
                    .w_full(),
            );
        }
    }
    if p.section == Section::General {
        if p.working && p.breaks.is_none() {
            form = form.child(
                Loader::new()
                    .build(k)
                    .key("general-loading")
                    .label("Loading"),
            );
        }
        if let Some(auto) = &p.autostart {
            form = form.child(
                row()
                    .w_full()
                    .center_y()
                    .child(
                        text("Launch at login")
                            .font(font::BODY)
                            .color(k.c.text_base),
                    )
                    .child(el().grow(1.0))
                    .child(
                        Switch::new(auto.on)
                            .label("Launch at login")
                            .hide_label()
                            .disabled(p.autostart_busy)
                            .on_toggle(toggle_autostart)
                            .build(k)
                            .key("autostart"),
                    ),
            );
            if let Some(note) = &auto.note {
                form = form.child(
                    text(note)
                        .font(font::BODY)
                        .color(k.c.danger.fg)
                        .wrap()
                        .w_full(),
                );
            }
        }
        if let Some(on) = p.safari {
            form = form.child(row().w_full().center_y().gap(16.0)
            .child(col().grow(1.0).min_w(0.0).gap(4.0)
                .child(text("Record Safari sites").font(font::BODY).color(k.c.text_base))
                .child(text("Dwell can't tell Safari Private windows apart from normal ones. With this on, private browsing is recorded.")
                    .font(font::BODY).color(k.c.text_muted).wrap().w_full()))
            .child(Switch::new(on).label("Record Safari sites").hide_label()
                .on_toggle(|d: &mut Dash| { if let Some(on) = &mut d.settings.safari {
                    *on = !*on; platform::write_pref(Pref::RecordSafariSites, *on);
                }}).build(k).key("safari")));
        }
        if let Some(config) = p.breaks {
            form = form.child(row().w_full().center_y().gap(16.0)
            .child(col().grow(1.0).min_w(0.0).gap(4.0)
                .child(text("Look-away reminders").font(font::BODY).color(k.c.text_base))
                .child(text("Dims every screen for a short break after continuous screen time. Esc or Skip ends it early.")
                    .font(font::BODY).color(k.c.text_muted).wrap().w_full()))
            .child(Switch::new(config.enabled).label("Look-away reminders").hide_label()
                .disabled(p.breaks_busy).on_toggle_tx(|d: &mut Dash, tx| {
                    if let Some(config) = d.settings.breaks { save_breaks(d, BreakReminder { enabled: !config.enabled, ..config }, tx); }
                }).build(k).key("break-reminder")));
            if config.enabled {
                let mut choices = row().w_full().gap(14.0);
                for (every, key, label, presets) in [
                    (
                        true,
                        "break-every",
                        "Every",
                        [
                            ("20 min", 1_200_000),
                            ("30 min", 1_800_000),
                            ("45 min", 2_700_000),
                            ("60 min", 3_600_000),
                        ],
                    ),
                    (
                        false,
                        "break-duration",
                        "Break",
                        [
                            ("20 s", 20_000),
                            ("1 min", 60_000),
                            ("2 min", 120_000),
                            ("5 min", 300_000),
                        ],
                    ),
                ] {
                    let labels = presets.map(|(label, _)| label);
                    let current = presets
                        .iter()
                        .find(|(_, ms)| {
                            *ms == if every {
                                config.every_ms
                            } else {
                                config.break_ms
                            }
                        })
                        .map(|(label, _)| *label);
                    choices = choices.child(
                        col()
                            .gap(7.0)
                            .child(text(label).font(font::LABEL).color(k.c.text_base))
                            .child(
                                Select::new(key, &labels)
                                    .label(label)
                                    .current(current)
                                    .appearance(SelectAppearance::Field)
                                    .width(220.0)
                                    .placement(rune_kit::Placement::BottomStart)
                                    .disabled(p.breaks_busy)
                                    .open(p.breaks_picking == Some(every))
                                    .on_toggle(move |d: &mut Dash| {
                                        d.settings.breaks_picking =
                                            if d.settings.breaks_picking == Some(every) {
                                                None
                                            } else {
                                                Some(every)
                                            }
                                    })
                                    .on_close(|d: &mut Dash| d.settings.breaks_picking = None)
                                    .on_choose(move |d: &mut Dash, label, tx| {
                                        if let Some((_, ms)) =
                                            presets.iter().find(|(name, _)| *name == label)
                                            && let Some(mut config) = d.settings.breaks
                                        {
                                            if every {
                                                config.every_ms = *ms;
                                            } else {
                                                config.break_ms = *ms;
                                            }
                                            save_breaks(d, config, tx);
                                        }
                                    })
                                    .build(k, popups),
                            ),
                    );
                }
                form = form.child(choices);
            }
        }
    }
    if p.section == Section::HiddenSites {
        form = form
        .child(text("Dwell records no site name for these. Time still counts for the browser. Sites already recorded lose their name on all your devices.")
            .font(font::BODY).color(k.c.text_muted).wrap().w_full());
        for domain in p.filters.iter().flatten() {
            let remove = domain.clone();
            form = form.child(
                row()
                    .key(format!("filter-{domain}"))
                    .w_full()
                    .center_y()
                    .gap(8.0)
                    .child(
                        text(domain)
                            .font(font::BODY)
                            .color(k.c.text_base)
                            .grow(1.0)
                            .truncate(),
                    )
                    .child(
                        Button::new("Remove")
                            .disabled(p.filter_busy)
                            .on_press(move |d: &mut Dash, tx: &mut Tx| {
                                change_filter(d, remove.clone(), false, tx)
                            })
                            .build(k)
                            .key(format!("remove-filter-{domain}")),
                    ),
            );
        }
        form = form.child(
            row()
                .w_full()
                .gap(8.0)
                .center_y()
                .child(
                    TextInput::new(&p.filter_input)
                        .label("Website domain")
                        .placeholder("example.com")
                        .width(None)
                        .disabled(p.filter_busy || p.filters.is_none())
                        .invalid(p.filter_error.is_some())
                        .on_edit(|d: &mut Dash| &mut d.settings.filter_input)
                        .on_submit(|d: &mut Dash, tx| {
                            change_filter(d, d.settings.filter_input.text.clone(), true, tx)
                        })
                        .build(k)
                        .grow(1.0)
                        .key("filter-input"),
                )
                .child(
                    Button::new("Add")
                        .disabled(
                            p.filter_busy
                                || p.filters.is_none()
                                || p.filter_input.text.trim().is_empty(),
                        )
                        .on_press(|d: &mut Dash, tx: &mut Tx| {
                            change_filter(d, d.settings.filter_input.text.clone(), true, tx)
                        })
                        .build(k)
                        .key("add-filter"),
                ),
        );
        if let Some(error) = &p.filter_error {
            form = form.child(
                text(error)
                    .key("filter-problem")
                    .role("alert")
                    .font(font::BODY)
                    .color(k.c.danger.fg)
                    .wrap()
                    .w_full(),
            );
        }
    }
    if let Some((section, error)) = &p.error
        && *section == p.section
    {
        form = form.child(
            text(error)
                .key("settings-error")
                .role("alert")
                .font(font::BODY)
                .color(k.c.danger.fg)
                .wrap()
                .w_full(),
        );
    }
    let page = crate::ui::dash_view::Page::of(k.dark);
    let mut sections = row()
        .key("settings-sections")
        .role("radiogroup")
        .label("Settings section")
        .focus_group()
        .padding(2.0)
        .gap(2.0)
        .radius(9.0)
        .fill(page.track);
    for (key, label, section) in [
        ("settings-general", "General", Section::General),
        ("settings-sync", "Sync", Section::Sync),
        (
            "settings-hidden-sites",
            "Hidden Sites",
            Section::HiddenSites,
        ),
    ] {
        let selected = p.section == section;
        let segment = text(label)
            .key(key)
            .role("radio")
            .label(label)
            .checked(selected)
            .focusable(true)
            .focus_selected(selected)
            .font(rune::TextStyle::new(12.5, 600.0))
            .px(12.0)
            .py(4.0)
            .radius(7.0);
        sections = sections.child(if selected {
            crate::ui::dash_view::accent(segment).color(Color::WHITE)
        } else {
            segment.color(k.c.text_muted).hover(page.hover).on_press(
                move |d: &mut Dash, tx: &mut Tx| {
                    d.settings.section = section;
                    d.settings.breaks_picking = None;
                    tx.scroll_to_y("settings-body", 0.0);
                },
            )
        });
    }
    let card = col()
        .key("settings")
        .role("dialog")
        .label("Settings")
        .w(500.0)
        .h_full()
        .max_h(520.0)
        .radius(14.0)
        .fill(k.c.layer_01)
        .border(1.0, k.c.border_weak)
        .child(
            text("Settings")
                .font(rune::TextStyle::new(22.0, 650.0))
                .color(k.c.text_base)
                .px(22.0)
                .pt(20.0)
                .pb(18.0),
        )
        .child(row().px(22.0).pb(18.0).child(sections))
        .child(
            col()
                .key("settings-body")
                .grow(1.0)
                .min_h(0.0)
                .w_full()
                .scroll(rune::ScrollSpec {
                    stick_bottom: false,
                })
                .child(form.padding(22.0).pt(0.0)),
        )
        .child(el().w_full().h(1.0).fill(k.c.border_weak))
        .child(
            row().w_full().padding(14.0).child(el().grow(1.0)).child(
                Button::new("Done")
                    .on_press(|d: &mut Dash| {
                        d.settings.show_qr = false;
                        d.overlay = Overlay::None;
                    })
                    .build(k)
                    .key("settings-done"),
            ),
        );
    let mut root = el()
        .key("settings-scrim")
        .padding(20.0)
        .w_full()
        .h_full()
        .absolute(0.0, 0.0)
        .center()
        .fill(Color::BLACK.alpha(0.45))
        .modal(true, |d: &mut Dash| {
            d.settings.show_qr = false;
            d.overlay = Overlay::None;
        })
        .child(card);
    if p.show_qr
        && let Some(config) = config
    {
        let qr = qrcode::QrCode::new(format!("dwell://join?v=1&code={}", config.sync_code))
            .expect("a sync code fits in a QR code");
        let module = 5.0;
        let side = (qr.width() + 8) as f32 * module;
        // Four empty modules around the code let phone scanners locate its edges.
        let mut image = el()
            .key("sync-qr")
            .label("Sync code QR")
            .size(side, side)
            .fill(Color::WHITE);
        for y in 0..qr.width() {
            for x in 0..qr.width() {
                if qr[(x, y)] == qrcode::Color::Dark {
                    image = image.child(
                        el().size(module, module)
                            .absolute((x + 4) as f32 * module, (y + 4) as f32 * module)
                            .fill(Color::BLACK),
                    );
                }
            }
        }
        root = root.child(
            el().key("qr-scrim")
                .w_full()
                .h_full()
                .absolute(0.0, 0.0)
                .center()
                .fill(Color::BLACK.alpha(0.6))
                .modal(false, |d: &mut Dash| d.settings.show_qr = false)
                .child(
                    col()
                        .key("qr-dialog")
                        .role("dialog")
                        .label("Join with QR code")
                        .w(360.0)
                        .padding(24.0)
                        .gap(16.0)
                        .radius(14.0)
                        .fill(k.c.layer_01)
                        .child(
                            text("Join with QR code")
                                .font(font::TITLE)
                                .color(k.c.text_base),
                        )
                        .child(
                            text("On your phone, open Dwell's Sync settings and scan this code.")
                                .font(font::BODY)
                                .color(k.c.text_muted)
                                .wrap()
                                .w_full(),
                        )
                        .child(row().w_full().center().child(image))
                        .child(
                            Button::new("Done")
                                .variant(ButtonVariant::Submit)
                                .on_press(|d: &mut Dash| d.settings.show_qr = false)
                                .build(k)
                                .key("close-qr"),
                        ),
                ),
        );
    }
    if p.confirm_off {
        root = root.child(el().key("off-scrim").w_full().h_full().absolute(0.0, 0.0).center()
            .fill(Color::BLACK.alpha(0.45)).modal(false, |d: &mut Dash| d.settings.confirm_off = false)
            .child(col().key("confirm-off").role("dialog").label("Turn off sync")
                .w(420.0).padding(24.0).gap(16.0).radius(14.0).fill(k.c.layer_01)
                .child(text(format!("Turn off sync on this {}?", platform::DEVICE_NOUN)).font(font::TITLE).color(k.c.text_base))
                .child(text(format!("History already on this {} stays here. To sync again you'll need the sync code, so copy it first if no other device has it.", platform::DEVICE_NOUN))
                    .font(font::BODY).color(k.c.text_muted).wrap().w_full())
                .child(row().w_full().gap(8.0).child(el().grow(1.0))
                    .child(Button::new("Cancel").on_press(|d: &mut Dash| d.settings.confirm_off = false).build(k).key("cancel-off"))
                    .child(Button::new("Turn Off Sync").variant(ButtonVariant::Danger)
                        .on_press(|d: &mut Dash, tx: &mut Tx| act(d, Action::Off, tx)).build(k)
                        .fill(k.c.danger.bg).border(1.0, k.c.danger.border).key("confirm-turn-off")))));
    }
    root
}

#[cfg(test)]
mod tests;
