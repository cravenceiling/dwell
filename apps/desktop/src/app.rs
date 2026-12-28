//! The process: the store, the three windows, background threads, signals and the exit code.

use crate::breaks::{Action, Breaks, State};
use crate::busy::{Busy, Detector};
use crate::demo::Demo;
use crate::platform::{self, Instance, Pref};
use crate::store::Store;
use crate::sync::{self, SyncState};
use crate::ui::dash::{Dash, Overlay};
use crate::ui::dash_view;
use crate::ui::fatal::{self, Fatal};
use crate::ui::look_away::{self, LookAway};
use crate::ui::panel::{self, Panel};
use crate::ui::settings;
use crate::{day, icons, scenes};
use dwell_core::Dwell;
use jiff::civil::Date;
use jiff::tz::TimeZone;
use rune::{App, AppHandle, AppSpec, Chord, Key, RunOptions, WindowSpec};
use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Launch {
    /// The dashboard on Linux; only the menu bar item on macOS (unless onboarding is due).
    Default,
    Background,
    Dashboard,
    Settings,
}

pub struct Opts {
    pub launch: Launch,
    pub day: Option<Date>,
    pub demo: bool,
    /// Arguments for Rune's tooling.
    pub rune: Vec<String>,
}

pub struct Shared {
    pub store: Arc<dyn Store>,
    pub demo: bool,
    pub tz: TimeZone,
    pub icons: icons::Seeds,
    /// The one source of truth for sync status.
    pub sync: Mutex<SyncState>,
    pub breaks: Mutex<Breaks>,
    pub break_count: AtomicUsize,
    /// Set once the windows exist, before the loop starts.
    pub ui: OnceLock<Handles>,
}

pub struct Handles {
    pub dash: AppHandle<Dash>,
    pub panel: AppHandle<Panel>,
    pub fatal: AppHandle<Fatal>,
    pub look_away: OnceLock<Vec<rune::OverlayHandle<LookAway>>>,
}

impl Shared {
    pub fn break_action(&self, action: Option<Action>) {
        let Some(action) = action else {
            return;
        };
        let tip_index = if matches!(action, Action::Show { .. }) {
            self.break_count.fetch_add(1, Ordering::Relaxed) % look_away::TIPS.len()
        } else {
            0
        };
        let Some(ui) = self.ui.get() else {
            return;
        };
        ui.dash.update_if(move |d, _| {
            let ui = d.shared.ui.get().unwrap();
            match action {
                Action::Show { until_ms, .. } => {
                    // The ticker read the devices before deciding, but the UI thread runs this
                    // when it gets to it: a capture that started since must still keep the
                    // overlay off a shared screen.
                    match platform::signals() {
                        Ok(signals) if !signals.sharing => {}
                        held => {
                            eprintln!("dwell: break held at the last moment: {held:?}");
                            let mut breaks = d.shared.breaks.lock().unwrap();
                            if breaks.state == (State::Breaking { until_ms }) {
                                breaks.hold(platform::now_ms());
                            }
                            return false;
                        }
                    }
                    #[cfg(target_os = "macos")]
                    let assignments = {
                        let displays = crate::break_displays::current();
                        let pool_size = ui.look_away.get().map_or(0, Vec::len);
                        eprintln!("dwell: break displays={displays:?}, overlay pool={pool_size}");
                        if displays.len() > pool_size {
                            eprintln!("dwell: {} displays exceed the break overlay pool; extra displays remain uncovered", displays.len() - pool_size);
                        }
                        crate::break_displays::assign(pool_size, &displays)
                    };
                    let now_ms = platform::now_ms();
                    for (index, overlay) in ui.look_away.get().into_iter().flatten().enumerate() {
                        #[cfg(target_os = "macos")]
                        {
                            let Some(id) = assignments[index] else {
                                overlay.update(|s, tx| s.break_action(Action::Hide, 0, 0, tx));
                                overlay.hide();
                                continue;
                            };
                            overlay.set_display(rune::DisplayTarget::Native(
                                rune::NativeDisplayId::MacOS(id),
                            ));
                        }
                        overlay.update(move |s, tx| {
                            s.break_action(action, tip_index, now_ms, tx);
                        });
                        overlay.fade_in(Duration::from_millis(300));
                        if index == 0 {
                            overlay.request_keys();
                        }
                    }
                }
                Action::Hide => {
                    for overlay in ui.look_away.get().into_iter().flatten() {
                        overlay.update(|s, tx| s.break_action(Action::Hide, 0, 0, tx));
                        overlay.fade_out(Duration::from_millis(400));
                    }
                }
            }
            false
        });
    }
}

/// Shared by the panel's focus hook (a plain `fn`) and the status item's click.
#[cfg(target_os = "macos")]
static PANEL: std::sync::LazyLock<Mutex<platform::status_item::PanelState>> =
    std::sync::LazyLock::new(Mutex::default);

/// Exit code 3 after the fatal window showed: `dwell.service` doesn't restart on it.
static FAILED: AtomicBool = AtomicBool::new(false);

/// A headless run shows a scene's fixed state, which a reload on focus would replace.
static HEADLESS: AtomicBool = AtomicBool::new(false);

pub fn show_fatal(shared: &Shared, fatal: Fatal) {
    #[cfg(target_os = "linux")]
    if !crate::gpu::available() {
        crate::gpu::notify(&fatal.title, &fatal.body);
        std::process::exit(3);
    }
    FAILED.store(true, Ordering::Release);
    let mut breaks = shared.breaks.lock().unwrap();
    shared.break_action(breaks.configure(Default::default()));
    drop(breaks);
    if let Some(ui) = shared.ui.get() {
        ui.dash.close();
        ui.panel.close();
        ui.fatal.update(move |s, _| *s = fatal);
        ui.fatal.open();
    }
}

fn open_core() -> Result<Arc<Dwell>, String> {
    let path = platform::db_path()?;
    Dwell::open(path, platform::device_name(), platform::PLATFORM)
        .map_err(|e| crate::format::error("open the database", &e))
}

pub fn run(opts: Opts) -> ExitCode {
    let headless = rune::tooling::Args::parse_from(opts.rune.clone()).headless();
    HEADLESS.store(headless, Ordering::Release);
    // Headless renders never open the user's database.
    let demo = opts.demo || headless;
    rune::set_app_id(if demo {
        "dev.cravenceiling.Dwell.Demo"
    } else {
        "dev.cravenceiling.Dwell"
    });
    let tz = TimeZone::system();
    let selected = opts.day.unwrap_or_else(|| {
        if demo {
            crate::demo::DAY
        } else {
            day::today(&tz)
        }
    });
    // The windows come before the store, so a launch that forwards to the running app never
    // opens the database. Their state is built in the loop, after `late` is set.
    let late: Arc<OnceLock<Arc<Shared>>> = Arc::default();

    let mut dash_app = {
        let late = late.clone();
        let spec = AppSpec {
            scenes: scenes::DASH,
            on_key: Some(Dash::on_key),
            min_size: Some((720.0, 560.0)),
            ..AppSpec::new("Dwell", (1280.0, 800.0), || unreachable!(), dash_view::view)
        };
        App::new(spec)
            .args(opts.rune.clone())
            // The traffic lights centre on the header row: 14 points of padding, half the
            // 36-point row, less half a 14-point button.
            .chrome(rune::Chrome {
                traffic_lights: Some((20.0, 25.0)),
                ..rune::Chrome::DEFAULT
            })
            .init(move || Dash::new(late.get().unwrap().clone(), selected))
            .windowless()
            .release_gpu_when_closed()
            .tab_visits_controls(true)
            .on_focus(|d, focused, tx| {
                if focused && !HEADLESS.load(Ordering::Acquire) {
                    d.refresh(tx);
                }
            })
            .on_reopen(|d, _, tx| {
                if !FAILED.load(Ordering::Acquire) {
                    d.refresh(tx);
                }
                if let Some(ui) = d.shared.ui.get() {
                    if FAILED.load(Ordering::Acquire) {
                        ui.fatal.open();
                    } else {
                        ui.dash.open();
                    }
                }
                true
            })
    };
    let panel_app = {
        let late = late.clone();
        let spec = AppSpec {
            scenes: scenes::PANEL,
            on_key: Some(Panel::on_key),
            ..AppSpec::new("Dwell", panel::SIZE, || unreachable!(), panel::view)
        };
        App::new(spec)
            .args(opts.rune.clone())
            .init(move || Panel::new(late.get().unwrap().clone()))
            .windowless()
            .on_focus(|p, focused, tx| {
                #[cfg(target_os = "macos")]
                if PANEL.lock().unwrap().focus_changed(focused) {
                    tx.close_window();
                }
                if focused && !HEADLESS.load(Ordering::Acquire) {
                    p.refresh(tx);
                }
            })
    };
    let fatal_app = App::new(AppSpec {
        scenes: scenes::FATAL,
        on_key: Some(|_, ev, tx| {
            if ev.key == Key::Escape || Chord::parse("mod+q").unwrap().matches_tx(ev, tx) {
                eprintln!(
                    "dwell: quit requested by fatal window keyboard: {:?}",
                    ev.key
                );
                tx.quit();
                true
            } else {
                false
            }
        }),
        ..AppSpec::new("Dwell", fatal::SIZE, Fatal::default, fatal::view)
    })
    .args(opts.rune.clone())
    .windowless()
    .on_close(|_, tx| {
        eprintln!("dwell: quit requested by fatal window close");
        tx.quit();
    });
    let look_away_app = {
        let late = late.clone();
        App::new(AppSpec {
            scenes: scenes::LOOK_AWAY,
            ..AppSpec::new(
                "Dwell break",
                (960.0, 600.0),
                || unreachable!(),
                look_away::view,
            )
        })
        .args(opts.rune.clone())
        .windowless()
        .init(move || LookAway {
            until_ms: 15_000,
            now_ms: 0,
            ticking: false,
            total_ms: 20_000,
            tip_index: 0,
            keys: true,
            force_reduced: false,
            shared: late.get().unwrap().clone(),
        })
    };
    let handles = Handles {
        dash: dash_app.handle(),
        panel: panel_app.handle(),
        fatal: fatal_app.handle(),
        look_away: OnceLock::new(),
    };
    #[cfg(target_os = "macos")]
    let panel = handles.panel.clone();
    let dash = handles.dash.clone();
    let fatal = handles.fatal.clone();

    // After a startup failure the store is the demo; only the fatal window opens.
    let open_window: Arc<dyn Fn(String) + Send + Sync> = {
        let (dash, fatal) = (dash.clone(), fatal.clone());
        Arc::new(move |token| {
            if FAILED.load(Ordering::Acquire) {
                fatal.activate(token);
            } else {
                // The window manager may show the window without focusing it.
                dash.update_if(|d, tx| d.refresh(tx));
                dash.activate(token);
            }
        })
    };
    let mut onboarding = None;
    let mut show = false;
    let mut _instance = None;
    if !headless {
        show = match opts.launch {
            Launch::Background => false,
            Launch::Dashboard | Launch::Settings => true,
            Launch::Default => cfg!(target_os = "linux"),
        };
        #[cfg(target_os = "linux")]
        if show && let Err(code) = crate::gpu::check() {
            return code;
        }
        let on_activate = {
            let open = open_window.clone();
            Box::new(move |show: bool, token: String| {
                if show {
                    open(token);
                }
            })
        };
        match platform::claim_instance(demo, show, on_activate) {
            #[cfg(target_os = "linux")]
            Instance::Forwarded => return ExitCode::SUCCESS,
            Instance::Primary(guard) => {
                _instance = Some(guard);
                if !demo {
                    platform::migrate_startup();
                }
                onboarding = platform::read_pref(Pref::OnboardingDone);
                if opts.launch == Launch::Default && onboarding == Some(false) {
                    show = true;
                }
            }
        }
    }

    let (store, core, startup_error): (Arc<dyn Store>, _, _) = if demo {
        (Arc::new(Demo::new()), None, None)
    } else {
        match open_core() {
            Ok(core) => (core.clone(), Some(core), None),
            // The windows still need a store; the dashboard never opens.
            Err(e) => (Arc::new(Demo::new()), None, Some(e)),
        }
    };
    let config = store.break_reminder().unwrap_or_else(|error| {
        eprintln!("dwell: could not load break reminders: {error}");
        Default::default()
    });
    let shared = Arc::new(Shared {
        store,
        demo,
        tz,
        icons: icons::Seeds::default(),
        sync: Mutex::default(),
        breaks: Mutex::new(Breaks::new(config)),
        break_count: AtomicUsize::default(),
        ui: OnceLock::new(),
    });
    let _ = shared.ui.set(handles);
    let _ = late.set(shared.clone());

    let mut tracking = None;
    let mut ticking = None;
    let mut breaking = None;
    if !headless {
        quit_on_signals(dash.clone());
        {
            let dash = dash.clone();
            // Runs on the main thread once the loop starts, with or without a window.
            dash.clone().update(move |_, _| {
                #[cfg(target_os = "macos")]
                platform::menu_bar(Box::new(move |rect| {
                    // After a startup failure the store is the demo; only the fatal window opens.
                    if FAILED.load(Ordering::Acquire) {
                        fatal.open();
                    } else {
                        PANEL.lock().unwrap().toggle(&panel, rect, panel::SIZE);
                    }
                }));
                platform::install_quit_handler(Box::new(move || {
                    eprintln!("dwell: quit requested by application menu");
                    dash.quit();
                }));
            });
        }
        if let Some(e) = startup_error {
            show_fatal(
                &shared,
                Fatal {
                    title: "Cannot open the database".into(),
                    body: e,
                },
            );
        } else {
            if let Some(core) = &core {
                if let Err(error) = core.start_peers(true) {
                    eprintln!("dwell: start LAN sync: {error}");
                }
                if let Err(e) = core.start_web_listener(7853) {
                    eprintln!("dwell: browser extension listener on port 7853: {e}");
                }
                let on_fatal_shared = shared.clone();
                let on_fatal = Box::new(move |body: String| {
                    show_fatal(
                        &on_fatal_shared,
                        Fatal {
                            title: "Dwell can't track apps".into(),
                            body,
                        },
                    )
                });
                let seen = shared.clone();
                tracking = Some(platform::start_tracking(
                    core.clone(),
                    on_fatal,
                    Box::new(move |now, presence| {
                        let mut breaks = seen.breaks.lock().unwrap();
                        seen.break_action(breaks.seen(now, presence));
                    }),
                ));
            }
            if !demo {
                ticking = Some(ticker(shared.clone()));
                breaking = Some(break_ticker(shared.clone()));
            }
            dash.update(move |d, tx| {
                // A hidden dashboard loads when it is first shown or focused.
                if show {
                    d.refresh(tx);
                }
                if opts.launch == Launch::Settings {
                    settings::open(d, settings::Section::General, tx);
                } else {
                    // Seeds `configured`, so Sync Now is offered before the first sync ends.
                    settings::load(d, tx);
                    if onboarding == Some(false) {
                        d.overlay = Overlay::Onboarding;
                    }
                }
            });
            if show {
                dash.open();
            }
        }
        #[cfg(target_os = "linux")]
        {
            let (settings, quit) = (dash.clone(), dash.clone());
            let (today, sync_state, sync_now) = (shared.clone(), shared.clone(), shared.clone());
            platform::tray(
                demo,
                platform::TrayCallbacks {
                    // A forwarded launch checks for Vulkan in its own process; a tray click has
                    // no such process, so it checks here and notifies instead of failing silently.
                    open: Box::new(move |token| {
                        if crate::gpu::check().is_ok() {
                            open_window(token);
                        }
                    }),
                    settings: Box::new(move |token| {
                        if crate::gpu::check().is_err() {
                            return;
                        }
                        settings.update(move |d, tx| {
                            if !FAILED.load(Ordering::Acquire) {
                                d.refresh(tx);
                                settings::open(d, settings::Section::General, tx);
                                d.shared.ui.get().unwrap().dash.activate(token);
                            }
                        });
                    }),
                    failed: Box::new(|| FAILED.load(Ordering::Acquire)),
                    today: Box::new(move || {
                        let date = if today.demo {
                            jiff::civil::date(2026, 10, 28)
                        } else {
                            day::today(&today.tz)
                        };
                        panel::summary(&today, date)
                    }),
                    sync_state: Box::new(move || sync_state.sync.lock().unwrap().view()),
                    sync: Box::new(move || sync::run(&sync_now, sync::Trigger::Manual)),
                    quit: Box::new(move || {
                        eprintln!("dwell: quit requested by tray menu");
                        quit.quit();
                    }),
                },
            );
        }
    }

    #[cfg(target_os = "macos")]
    let panel_options = platform::status_item::panel_options(panel::SIZE);
    // Wayland cannot position this Rune window under the bar, so Linux uses dbusmenu.
    #[cfg(target_os = "linux")]
    let panel_options = rune::WindowOptions::default().visible(false);
    let result = rune::try_run_windows_with_args(
        RunOptions {
            accessory: cfg!(target_os = "macos"),
        },
        opts.rune,
        move |displays| {
            let mut overlays = Vec::new();
            if !demo && !FAILED.load(Ordering::Acquire) {
                #[cfg(target_os = "macos")]
                let gnome = false;
                #[cfg(target_os = "linux")]
                let gnome = platform::Kind::detect() == Some(platform::Kind::Gnome);
                #[cfg(target_os = "macos")]
                // Rune registers overlays only before the loop. Reserve a laptop plus five
                // external displays without allocating native windows or GPUs while hidden.
                let targets = vec![rune::DisplayTarget::Primary; displays.len().max(6)];
                #[cfg(target_os = "linux")]
                let targets: Vec<_> = displays
                    .iter()
                    .filter(|d| d.primary)
                    .chain(displays.iter().filter(|d| !d.primary))
                    .map(|d| {
                        d.id.clone()
                            .map_or(rune::DisplayTarget::Primary, rune::DisplayTarget::Id)
                    })
                    .collect();
                for target in targets {
                    let overlay = dash_app.overlay(
                        rune::OverlaySpec::new("Dwell break", (960.0, 600.0), look_away::view)
                            .options(rune::OverlayOptions {
                                display: target,
                                placement: Some(rune::OverlayPlacement::FullScreen),
                                input: rune::OverlayInput::All,
                                level: rune::OverlayLevel::AboveStatus,
                                keys: if gnome {
                                    rune::KeyPolicy::None
                                } else {
                                    rune::KeyPolicy::OnDemand
                                },
                                xwayland_input: gnome,
                                exclude_from_capture: true,
                                ..Default::default()
                            })
                            .on_key(LookAway::on_key)
                            .poll(LookAway::poll)
                            .animate_reveal()
                            .release_gpu_when_hidden(),
                        LookAway {
                            until_ms: 0,
                            now_ms: 0,
                            ticking: false,
                            total_ms: 0,
                            tip_index: 0,
                            keys: !gnome
                                && (cfg!(target_os = "macos")
                                    || std::env::var("XDG_SESSION_TYPE").as_deref()
                                        == Ok("wayland")),
                            force_reduced: false,
                            shared: shared.clone(),
                        },
                    );
                    overlays.push(overlay);
                }
            }
            let _ = shared.ui.get().unwrap().look_away.set(overlays);
            vec![
                WindowSpec::from_app("dash", dash_app).boxed(),
                WindowSpec::from_app("panel", panel_app)
                    .options(panel_options)
                    .boxed(),
                WindowSpec::from_app("fatal", fatal_app).boxed(),
                WindowSpec::from_app("look-away", look_away_app).boxed(),
            ]
        },
    );
    // The ticker restarts peers, so it must be gone before they stop.
    if let Some((stop, handle)) = ticking {
        drop(stop);
        let _ = handle.join();
    }
    if let Some(core) = core {
        core.stop_peers();
    }
    drop(breaking);
    if let Some(tracking) = tracking {
        tracking.stop();
    }
    let code = match result {
        Err(e) => {
            eprintln!("dwell: {e}");
            ExitCode::FAILURE
        }
        Ok(()) if FAILED.load(Ordering::Acquire) => ExitCode::from(3),
        Ok(()) => ExitCode::SUCCESS,
    };
    eprintln!("dwell: event loop exited with {code:?}");
    code
}

/// SIGTERM and SIGINT take the same quit path as the Quit command, so tracking flushes after
/// the loop returns.
fn quit_on_signals(dash: AppHandle<Dash>) {
    use signal_hook::consts::{SIGINT, SIGTERM};
    match signal_hook::iterator::Signals::new([SIGTERM, SIGINT]) {
        Ok(mut signals) => {
            std::thread::spawn(move || {
                if let Some(signal) = signals.forever().next() {
                    eprintln!("dwell: quit requested by signal {signal}");
                    dash.quit();
                }
            });
        }
        Err(e) => eprintln!("dwell: can't watch for SIGTERM: {e}"),
    }
}

/// Refreshes the dashboard every 30 s; syncs 10 s after start, then every 300 s.
fn ticker(shared: Arc<Shared>) -> (Sender<()>, std::thread::JoinHandle<()>) {
    let (stop, stopped) = mpsc::channel();
    let handle = std::thread::spawn(move || {
        let mut tick = 0u64;
        while stopped.recv_timeout(Duration::from_secs(10)) == Err(mpsc::RecvTimeoutError::Timeout)
        {
            tick += 1;
            if let Some(ui) = shared.ui.get()
                && tick.is_multiple_of(3)
            {
                // A closed window reloads when it is shown or focused again.
                if ui.dash.is_visible() {
                    ui.dash.update_if(|d, tx| d.refresh(tx));
                }
                if cfg!(target_os = "macos") && ui.panel.is_visible() {
                    ui.panel.update_if(Panel::refresh);
                }
            }
            sync::tick(&shared, tick);
        }
    });
    (stop, handle)
}

/// How often a held break reads the devices.
const HELD_READ_MS: i64 = 3_000;

fn break_ticker(shared: Arc<Shared>) -> Sender<()> {
    let (stop, stopped) = mpsc::channel();
    std::thread::spawn(move || {
        #[cfg(target_os = "linux")]
        let mut notified_until = None;
        let mut detector = Detector::default();
        let mut last_read = (i64::MIN, Busy::Free);
        while stopped.recv_timeout(Duration::from_secs(1)) == Err(mpsc::RecvTimeoutError::Timeout) {
            let now = platform::now_ms();
            let (watches, held) = {
                let breaks = shared.breaks.lock().unwrap();
                (breaks.watches_busy(now), breaks.state == State::Held)
            };
            let busy = if !watches {
                detector = Detector::default();
                last_read = (i64::MIN, Busy::Free);
                Busy::Free
            } else if held && now.saturating_sub(last_read.0) < HELD_READ_MS {
                // A held break only waits for a free minute, and Show re-reads the devices
                // anyway, so a long call needn't read them (pw-dump on Linux) every second.
                last_read.1.clone()
            } else {
                let signals = platform::signals();
                let busy = detector.busy(now, &signals);
                if busy != shared.breaks.lock().unwrap().busy {
                    eprintln!("dwell: breaks see {busy:?} ({signals:?})");
                }
                last_read = (now, busy.clone());
                busy
            };
            let mut breaks = shared.breaks.lock().unwrap();
            let action = breaks.tick(now, busy);
            shared.break_action(action);
            #[cfg(target_os = "linux")]
            let notify = {
                if let State::Breaking { until_ms } = breaks.state
                    && notified_until != Some(until_ms)
                    && let Some(ui) = shared.ui.get()
                    && ui
                        .look_away
                        .get()
                        .into_iter()
                        .flatten()
                        .any(|o| o.availability() == rune::Availability::Unavailable)
                {
                    notified_until = Some(until_ms);
                    true
                } else {
                    false
                }
            };
            drop(breaks);
            // The overlay path re-checks sharing on the UI thread; the notification needs its own
            // check, or it could pop up on a screen that started sharing since the reading above.
            #[cfg(target_os = "linux")]
            if notify && matches!(platform::signals(), Ok(s) if !s.sharing) {
                use std::process::{Command, Stdio};
                if let Ok(mut child) = Command::new("notify-send")
                    .args([
                        "--app-name=Dwell",
                        "--urgency=normal",
                        "Time to look away",
                        "Rest your eyes on something about 20 feet (6 m) away.",
                    ])
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .spawn()
                {
                    std::thread::spawn(move || child.wait());
                }
            }
        }
    });
    stop
}
