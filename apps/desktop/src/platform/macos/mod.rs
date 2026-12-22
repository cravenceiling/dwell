mod browser;
mod busy;
mod collector;
mod front;
mod native;
mod presence;
mod quit;
mod recorder;
pub mod status_item;

use super::{Instance, OnActivate, OnFatal, OnSeen, Pref};
use dwell_core::{Dwell, Platform};
use objc2::{AnyThread, rc::autoreleasepool};
use objc2_app_kit::{NSRunningApplication, NSWorkspace};
use objc2_foundation::{
    NSBundle, NSFileManager, NSSearchPathDirectory, NSSearchPathDomainMask, NSString, NSURL,
    NSUserDefaults,
};
use objc2_service_management::{SMAppService, SMAppServiceStatus};
use std::{
    fs,
    os::unix::fs::{DirBuilderExt, PermissionsExt},
    path::{Path, PathBuf},
    sync::Arc,
};

pub use busy::signals;
pub use collector::Tracking;
pub const PLATFORM: Platform = Platform::Macos;
pub const DEVICE_NOUN: &str = "Mac";

pub fn db_path() -> Result<String, String> {
    let was_running = std::cell::Cell::new(false);
    resolve_db_path(
        std::env::var_os("DWELL_DB"),
        || {
            autoreleasepool(|_| {
                let manager = NSFileManager::defaultManager();
                let urls = manager.URLsForDirectory_inDomains(
                    NSSearchPathDirectory::ApplicationSupportDirectory,
                    NSSearchPathDomainMask::UserDomainMask,
                );
                let path = urls
                    .firstObject()
                    .and_then(|url| url.path())
                    .ok_or("Couldn't find Application Support.")?;
                let id = NSBundle::mainBundle()
                    .bundleIdentifier()
                    .map(|id| id.to_string());
                Ok(PathBuf::from(path.to_string()).join(folder_name(id.as_deref())))
            })
        },
        |bundle| {
            stop_legacy(bundle).is_some_and(|running| {
                was_running.set(running);
                true
            })
        },
        |bundle| {
            autoreleasepool(|_| {
                let old = Path::new("/Applications/Spent Day.app");
                if bundle == "day.spent.SpentDay" && old.is_dir() {
                    let url = NSURL::fileURLWithPath(&NSString::from_str(old.to_str().unwrap()));
                    if let Err(error) = NSFileManager::defaultManager()
                        .trashItemAtURL_resultingItemURL_error(&url, None)
                    {
                        eprintln!("dwell: could not move the old app to the Trash: {error}");
                    }
                }
            });
            if bundle == "day.spent.SpentDay" && was_running.get() {
                match set_autostart(true) {
                    Ok(Some(message)) => eprintln!("dwell: {message}"),
                    Err(error) => eprintln!("dwell: could not enable launch at login: {error}"),
                    Ok(None) => {}
                }
            }
        },
    )
}

pub fn migrate_startup() {
    autoreleasepool(|_| {
        let defaults = NSUserDefaults::standardUserDefaults();
        let id = NSBundle::mainBundle().bundleIdentifier();
        let legacy = if id
            .as_deref()
            .is_some_and(|id| id.to_string() == "dev.cravenceiling.Dwell.dev")
        {
            "day.spent.SpentDay.dev"
        } else {
            "day.spent.SpentDay"
        };
        let Some(old) = NSUserDefaults::initWithSuiteName(
            NSUserDefaults::alloc(),
            Some(&NSString::from_str(legacy)),
        ) else {
            return;
        };
        let current = id
            .as_deref()
            .and_then(|id| defaults.persistentDomainForName(id));
        for pref in [Pref::OnboardingDone, Pref::RecordSafariSites] {
            let key = NSString::from_str(pref.key());
            if current
                .as_ref()
                .and_then(|domain| domain.objectForKey(&key))
                .is_none()
                && let Some(value) = old.objectForKey(&key)
            {
                unsafe {
                    defaults.setObject_forKey(Some(&value), &key);
                }
            }
        }
    });
}

fn stop_legacy(bundle: &str) -> Option<bool> {
    autoreleasepool(|_| {
        let apps = NSRunningApplication::runningApplicationsWithBundleIdentifier(
            &NSString::from_str(bundle),
        );
        for app in &apps {
            app.terminate();
        }
        // AppKit caches termination properties until the main run loop advances.
        for _ in 0..50 {
            if apps.iter().all(|app| {
                (unsafe { libc::kill(app.processIdentifier(), 0) }) == -1
                    && std::io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH)
            }) {
                return Some(!apps.is_empty());
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        eprintln!(
            "dwell: the old app is still running; database migration will wait until the next launch"
        );
        None
    })
}

fn folder_name(bundle: Option<&str>) -> &'static str {
    if bundle == Some("dev.cravenceiling.Dwell.dev") {
        "Dwell Dev"
    } else {
        "Dwell"
    }
}
fn resolve_db_path(
    override_path: Option<std::ffi::OsString>,
    folder: impl FnOnce() -> Result<PathBuf, String>,
    can_migrate: impl FnOnce(&str) -> bool,
    on_moved: impl FnOnce(&str),
) -> Result<String, String> {
    let path = if let Some(path) = override_path {
        PathBuf::from(path)
    } else {
        let folder = folder()?;
        let legacy = folder.with_file_name(
            if folder.file_name().is_some_and(|name| name == "Dwell Dev") {
                "SpentDay Dev"
            } else {
                "SpentDay"
            },
        );
        let old_bundle = if folder.file_name().is_some_and(|name| name == "Dwell Dev") {
            "day.spent.SpentDay.dev"
        } else {
            "day.spent.SpentDay"
        };
        if super::migration::database(&legacy, &folder, || can_migrate(old_bundle))? {
            on_moved(old_bundle);
        }
        make_private_folder(&folder)?;
        folder.join("dwell.db")
    };
    path.into_os_string()
        .into_string()
        .map_err(|_| "The database path isn't valid UTF-8.".into())
}
fn make_private_folder(folder: &Path) -> Result<(), String> {
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(folder)
        .and_then(|_| fs::set_permissions(folder, fs::Permissions::from_mode(0o700)))
        .map_err(|error| {
            format!(
                "Dwell couldn't make its folder {} private. {error}",
                folder.display()
            )
        })
}
// NSHost preserves the existing localized device name.
#[allow(deprecated)]
pub fn device_name() -> String {
    use objc2_foundation::NSHost;
    autoreleasepool(|_| {
        NSHost::currentHost()
            .localizedName()
            .map_or_else(|| "Mac".into(), |name| name.to_string())
    })
}
pub fn start_tracking(core: Arc<Dwell>, on_fatal: OnFatal, on_seen: OnSeen) -> Tracking {
    collector::start(core, on_fatal, on_seen)
}
pub fn icon_path(_app_key: &str, app_ids: &[String]) -> Option<PathBuf> {
    autoreleasepool(|_| {
        app_ids.iter().find_map(|id| {
            NSWorkspace::sharedWorkspace()
                .URLForApplicationWithBundleIdentifier(&NSString::from_str(id))?
                .path()
                .map(|p| PathBuf::from(p.to_string()))
        })
    })
}
pub struct InstanceGuard;
pub fn claim_instance(_demo: bool, _show: bool, _on_activate: OnActivate) -> Instance {
    Instance::Primary(InstanceGuard)
}
impl Pref {
    fn key(self) -> &'static str {
        match self {
            Self::OnboardingDone => "onboardingDone",
            Self::RecordSafariSites => "recordSafariSites",
        }
    }
}
pub fn read_pref(p: Pref) -> Option<bool> {
    Some(autoreleasepool(|_| {
        NSUserDefaults::standardUserDefaults().boolForKey(&NSString::from_str(p.key()))
    }))
}
pub fn write_pref(p: Pref, on: bool) {
    autoreleasepool(|_| {
        NSUserDefaults::standardUserDefaults().setBool_forKey(on, &NSString::from_str(p.key()))
    });
}
pub fn autostart() -> Option<bool> {
    Some(unsafe {
        matches!(
            SMAppService::mainAppService().status(),
            SMAppServiceStatus::Enabled | SMAppServiceStatus::RequiresApproval
        )
    })
}
pub fn set_autostart(on: bool) -> Result<Option<String>, String> {
    unsafe {
        let service = SMAppService::mainAppService();
        let registered = matches!(
            service.status(),
            SMAppServiceStatus::Enabled | SMAppServiceStatus::RequiresApproval
        );
        if on != registered {
            (if on {
                service.registerAndReturnError()
            } else {
                service.unregisterAndReturnError()
            })
            .map_err(|e| {
                format!(
                    "macOS didn't accept the change: {}",
                    e.localizedDescription()
                )
            })?;
        }
        Ok((service.status() == SMAppServiceStatus::RequiresApproval)
            .then(|| "Allow Dwell in System Settings > General > Login Items to finish.".into()))
    }
}
pub fn menu_bar(on_click: Box<dyn Fn([f64; 4])>) {
    status_item::install(on_click);
}
pub fn install_quit_handler(quit: Box<dyn Fn()>) {
    quit::install(quit);
}

pub(crate) fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}
#[cfg(test)]
#[path = "path_tests.rs"]
mod path_tests;
#[cfg(test)]
#[path = "recorder_tests.rs"]
mod recorder_tests;

#[cfg(test)]
mod test_support;
