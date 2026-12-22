mod autostart;
mod busy;
mod collector;
pub use collector::Kind;
mod dbus;
mod desktop;
mod idle;
mod instance;
mod media;
mod paths;
mod session;
mod tracker;
mod tray;

use super::{OnFatal, OnSeen, Pref};
pub use autostart::{autostart, set_autostart};
pub use busy::signals;
use dwell_core::Dwell;
pub use instance::{InstanceGuard, claim_instance};
pub(crate) use paths::data_dir;
pub use paths::db_path;
use std::path::PathBuf;
use std::sync::Arc;
pub(crate) use tracker::{away_after_ms, now_ms};
pub use tray::{TrayCallbacks, tray};

pub const PLATFORM: dwell_core::Platform = dwell_core::Platform::Linux;
pub const DEVICE_NOUN: &str = "computer";

pub fn migrate_startup() {
    let result = autostart::config_dir().and_then(|config| {
        let data = paths::data_dir()?;
        let units = [
            PathBuf::from("/usr/lib/systemd/user"),
            config.join("systemd/user"),
            data.join("systemd/user"),
        ];
        if let Err(error) = autostart::migrate(&config, &units) {
            eprintln!("dwell: {error}");
        }
        migrate_helpers(&data, &config)
    });
    if let Err(error) = result {
        eprintln!("dwell: {error}");
    }
}

fn migrate_helpers(data: &std::path::Path, config: &std::path::Path) -> Result<(), String> {
    use std::process::Command;
    let gnome = "gnome-shell/extensions/spentday@spent.day";
    let kwin = "kwin/scripts/spentday-focus";
    let user_gnome = data.join(gnome).exists();
    let user_kwin = data.join(kwin).exists();
    // dconf keeps extension UUIDs after a package removes their files.
    let old_gnome = user_gnome
        || std::fs::read(config.join("dconf/user")).is_ok_and(|bytes| {
            bytes
                .windows(b"spentday@spent.day".len())
                .any(|id| id == b"spentday@spent.day")
        });
    let old_kwin = user_kwin
        || std::fs::read_to_string(config.join("kwinrc"))
            .is_ok_and(|text| text.contains("spentday-focusEnabled"));
    if !old_gnome && !old_kwin {
        return Ok(());
    }
    // Only replace user-level copies: a user copy would hide the packaged system-wide helper.
    if user_gnome {
        crate::helpers::write_package(
            &data.join("gnome-shell/extensions/dwell@cravenceiling.dev"),
            crate::helpers::GNOME,
        )
        .map_err(|error| format!("Could not write the GNOME helper: {error}"))?;
    }
    if old_gnome {
        for (key, enabled) in [("enabled-extensions", true), ("disabled-extensions", false)] {
            if let Ok(output) = Command::new("gsettings")
                .args(["get", "org.gnome.shell", key])
                .output()
                && output.status.success()
                && let Some(list) =
                    rewrite_gnome_extensions(&String::from_utf8_lossy(&output.stdout), enabled)
            {
                let output = Command::new("gsettings")
                    .args(["set", "org.gnome.shell", key, &list])
                    .output()
                    .map_err(|error| format!("Could not migrate the GNOME helper: {error}"))?;
                if !output.status.success() {
                    return Err("Could not migrate the GNOME helper.".into());
                }
            }
        }
    }
    if user_kwin {
        crate::helpers::write_package(&data.join("kwin/scripts/dwell-focus"), crate::helpers::KWIN)
            .map_err(|error| format!("Could not write the KWin helper: {error}"))?;
    }
    if old_kwin
        && let Ok(output) = Command::new("kreadconfig6")
            .args([
                "--file",
                "kwinrc",
                "--group",
                "Plugins",
                "--key",
                "spentday-focusEnabled",
            ])
            .output()
        && output.status.success()
        && !String::from_utf8_lossy(&output.stdout).trim().is_empty()
    {
        if String::from_utf8_lossy(&output.stdout).trim() == "true" {
            let output = Command::new("kwriteconfig6")
                .args([
                    "--file",
                    "kwinrc",
                    "--group",
                    "Plugins",
                    "--key",
                    "dwell-focusEnabled",
                    "true",
                ])
                .output()
                .map_err(|error| format!("Could not migrate the KWin helper: {error}"))?;
            if !output.status.success() {
                return Err("Could not migrate the KWin helper.".into());
            }
            // An unresponsive KWin can hold this call for the D-Bus timeout, so it stays off the UI thread.
            std::thread::spawn(|| {
                let _ = Command::new("qdbus6")
                    .args(["org.kde.KWin", "/Scripting", "org.kde.kwin.Scripting.start"])
                    .output();
            });
        }
        let output = Command::new("kwriteconfig6")
            .args([
                "--file",
                "kwinrc",
                "--group",
                "Plugins",
                "--key",
                "spentday-focusEnabled",
                "--delete",
            ])
            .output()
            .map_err(|error| format!("Could not remove the old KWin setting: {error}"))?;
        if !output.status.success() {
            return Err("Could not remove the old KWin setting.".into());
        }
    }
    crate::helpers::remove_legacy_helpers(data)
        .map_err(|error| format!("Could not remove old desktop helpers: {error}"))
}

fn rewrite_gnome_extensions(list: &str, enabled: bool) -> Option<String> {
    let list = list.trim().strip_prefix('[')?.strip_suffix(']')?;
    let mut quote = None;
    let mut escaped = false;
    let entries: Vec<_> = list
        .split(|character| {
            if escaped {
                escaped = false;
            } else if character == '\\' {
                escaped = true;
            } else if quote == Some(character) {
                quote = None;
            } else if quote.is_none() && matches!(character, '\'' | '"') {
                quote = Some(character);
            } else if quote.is_none() && character == ',' {
                return true;
            }
            false
        })
        .map(str::trim)
        .collect();
    if !entries
        .iter()
        .any(|entry| entry.trim_matches(['\'', '"']) == "spentday@spent.day")
    {
        return None;
    }
    let mut replaced = false;
    let entries: Vec<_> = entries
        .into_iter()
        .filter_map(|entry| {
            let uuid = entry.trim_matches(['\'', '"']);
            if !enabled && uuid == "spentday@spent.day" {
                return None;
            }
            if enabled && matches!(uuid, "spentday@spent.day" | "dwell@cravenceiling.dev") {
                if replaced {
                    return None;
                }
                replaced = true;
                Some("'dwell@cravenceiling.dev'")
            } else {
                Some(entry)
            }
        })
        .collect();
    Some(format!("[{}]", entries.join(", ")))
}

pub fn device_name() -> String {
    let mut bytes = [0u8; 256];
    // Linux limits hostnames to 64 bytes; the buffer also leaves room for the terminator.
    let result = unsafe { libc::gethostname(bytes.as_mut_ptr().cast(), bytes.len()) };
    if result == 0 {
        let end = bytes.iter().position(|b| *b == 0).unwrap_or(bytes.len());
        let name = String::from_utf8_lossy(&bytes[..end]);
        if !name.is_empty() {
            return name.into_owned();
        }
    }
    "computer".into()
}

pub struct Tracking(tracker::Tracker);

pub fn start_tracking(core: Arc<Dwell>, on_fatal: OnFatal, on_seen: OnSeen) -> Tracking {
    let (tracker, started) = tracker::Tracker::spawn(core, on_seen);
    std::thread::spawn(move || match started.recv() {
        Ok(Err(error)) => on_fatal(error),
        Err(_) => on_fatal("The tracking thread stopped before collection could start.".into()),
        Ok(Ok(())) => {}
    });
    Tracking(tracker)
}

impl Tracking {
    pub fn stop(self) {
        self.0.stop();
    }
}

pub fn icon_path(app_key: &str, app_ids: &[String]) -> Option<PathBuf> {
    let mut entries = desktop::Entries::new();
    app_ids
        .iter()
        .map(String::as_str)
        .chain(std::iter::once(app_key))
        .find_map(|id| entries.path(id))
}

pub fn read_pref(_pref: Pref) -> Option<bool> {
    None
}

pub fn write_pref(_pref: Pref, _on: bool) {}

pub fn install_quit_handler(_quit: Box<dyn Fn()>) {}

#[cfg(test)]
mod migration_tests {
    use super::*;

    #[test]
    fn gnome_uuid_rewrite_is_exact_deduplicated_and_one_shot() {
        for (old, expected) in [
            ("['spentday@spent.day']", "['dwell@cravenceiling.dev']"),
            (
                "['other', 'spentday@spent.day', 'dwell@cravenceiling.dev', 'last']",
                "['other', 'dwell@cravenceiling.dev', 'last']",
            ),
            (
                "[\"dwell@cravenceiling.dev\", \"spentday@spent.day\", 'spentday@spent.day']",
                "['dwell@cravenceiling.dev']",
            ),
            (
                "['comma,quote\\\'id', 'spentday@spent.day']",
                "['comma,quote\\\'id', 'dwell@cravenceiling.dev']",
            ),
        ] {
            assert_eq!(
                rewrite_gnome_extensions(old, true).as_deref(),
                Some(expected)
            );
            assert_eq!(rewrite_gnome_extensions(expected, true), None);
        }
        for unchanged in ["[]", "@as []", "['spentday@spent.day.extra']", "['other']"] {
            assert_eq!(rewrite_gnome_extensions(unchanged, true), None);
        }
    }

    #[test]
    fn disabled_gnome_rewrite_removes_only_the_old_uuid_once() {
        for (old, expected) in [
            ("['spentday@spent.day']", "[]"),
            (
                "['other', 'spentday@spent.day', 'last']",
                "['other', 'last']",
            ),
            (
                "[\"spentday@spent.day\", 'dwell@cravenceiling.dev', 'spentday@spent.day']",
                "['dwell@cravenceiling.dev']",
            ),
            (
                "['comma,quote\\\'id', 'spentday@spent.day']",
                "['comma,quote\\\'id']",
            ),
        ] {
            assert_eq!(
                rewrite_gnome_extensions(old, false).as_deref(),
                Some(expected)
            );
            assert_eq!(rewrite_gnome_extensions(expected, false), None);
        }
        for unchanged in [
            "[]",
            "@as []",
            "['spentday@spent.day.extra']",
            "['dwell@cravenceiling.dev']",
        ] {
            assert_eq!(rewrite_gnome_extensions(unchanged, false), None);
        }
    }

    #[test]
    fn user_helper_migration_writes_the_replacement_packages() {
        if let Some(root) = std::env::var_os("DWELL_TEST_HELPER_MIGRATION") {
            let root = PathBuf::from(root);
            migrate_helpers(&root.join("data"), &root.join("config")).unwrap();
            return;
        }
        use std::os::unix::fs::PermissionsExt;
        let root = tempfile::tempdir().unwrap();
        let data = root.path().join("data");
        let tools = root.path().join("bin");
        std::fs::create_dir(&tools).unwrap();
        for program in ["gsettings", "kreadconfig6", "kwriteconfig6", "qdbus6"] {
            let path = tools.join(program);
            std::fs::write(&path, "#!/bin/sh\nexit 0\n").unwrap();
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        for old in [
            "gnome-shell/extensions/spentday@spent.day",
            "kwin/scripts/spentday-focus",
        ] {
            std::fs::create_dir_all(data.join(old)).unwrap();
        }
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "platform::linux::migration_tests::user_helper_migration_writes_the_replacement_packages"])
            .env("DWELL_TEST_HELPER_MIGRATION", root.path())
            .env("PATH", tools)
            .output().unwrap();
        assert!(output.status.success(), "{output:?}");
        for (folder, files) in [
            (
                "gnome-shell/extensions/dwell@cravenceiling.dev",
                crate::helpers::GNOME,
            ),
            ("kwin/scripts/dwell-focus", crate::helpers::KWIN),
        ] {
            for (name, contents) in files {
                assert_eq!(
                    std::fs::read_to_string(data.join(folder).join(name)).unwrap(),
                    *contents
                );
            }
        }
        assert!(
            !data
                .join("gnome-shell/extensions/spentday@spent.day")
                .exists()
        );
        assert!(!data.join("kwin/scripts/spentday-focus").exists());
    }

    #[test]
    fn package_helper_migration_writes_no_user_copies() {
        if let Some(root) = std::env::var_os("DWELL_TEST_PACKAGE_HELPER_MIGRATION") {
            let root = PathBuf::from(root);
            migrate_helpers(&root.join("data"), &root.join("config")).unwrap();
            return;
        }
        use std::os::unix::fs::PermissionsExt;
        let root = tempfile::tempdir().unwrap();
        let data = root.path().join("data");
        let config = root.path().join("config");
        let tools = root.path().join("bin");
        std::fs::create_dir_all(config.join("dconf")).unwrap();
        std::fs::create_dir_all(&data).unwrap();
        std::fs::create_dir(&tools).unwrap();
        std::fs::write(config.join("dconf/user"), b"\0spentday@spent.day\0").unwrap();
        std::fs::write(
            config.join("kwinrc"),
            "[Plugins]\nspentday-focusEnabled=true\n",
        )
        .unwrap();
        for program in ["gsettings", "kreadconfig6", "kwriteconfig6", "qdbus6"] {
            let path = tools.join(program);
            std::fs::write(&path, "#!/bin/sh\nexit 0\n").unwrap();
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "platform::linux::migration_tests::package_helper_migration_writes_no_user_copies",
            ])
            .env("DWELL_TEST_PACKAGE_HELPER_MIGRATION", root.path())
            .env("PATH", tools)
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
        assert!(
            !data
                .join("gnome-shell/extensions/dwell@cravenceiling.dev")
                .exists()
        );
        assert!(!data.join("kwin/scripts/dwell-focus").exists());
    }
}
