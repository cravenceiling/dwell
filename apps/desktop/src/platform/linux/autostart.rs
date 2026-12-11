use std::io::Write;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::process::Command;

const APP_ID: &str = "dev.cravenceiling.Dwell";
const TEMPLATE: &str =
    include_str!("../../../linux/data/dev.cravenceiling.Dwell-autostart.desktop");

pub(super) fn config_dir() -> Result<PathBuf, String> {
    std::env::var_os("XDG_CONFIG_HOME")
        .filter(|path| !path.is_empty() && Path::new(path).is_absolute())
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| Path::new(&home).join(".config")))
        .ok_or_else(|| "Cannot find the config folder. Set HOME or XDG_CONFIG_HOME.".into())
}

pub fn autostart() -> Option<bool> {
    Some(config_dir().is_ok_and(|config| autostart_enabled(&config)))
}

fn autostart_enabled(config: &Path) -> bool {
    service_enabled(config, "dwell.service") || enabled(config, "dev.cravenceiling.Dwell.desktop")
}

fn service_enabled(config: &Path, unit: &str) -> bool {
    // Enablement is recorded on disk, so this also works without a running user manager.
    std::fs::read_dir(config.join("systemd/user"))
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .filter(|entry| entry.file_name().to_string_lossy().ends_with(".wants"))
        .any(|entry| {
            let path = entry.path().join(unit);
            path.is_file() || (unit == "spentday.service" && path.symlink_metadata().is_ok())
        })
}

fn enabled(config: &Path, file: &str) -> bool {
    std::fs::read_to_string(config.join("autostart").join(file)).is_ok_and(|entry| {
        !entry.lines().any(|line| {
            matches!(
                line.trim(),
                "Hidden=true" | "X-GNOME-Autostart-enabled=false"
            )
        })
    })
}

pub fn set_autostart(on: bool) -> Result<Option<String>, String> {
    let config = config_dir()?;
    if service_enabled(&config, "dwell.service") {
        if on {
            return Ok(None);
        }
        let output = Command::new("systemctl")
            .args(["--user", "disable", "dwell.service"])
            .output()
            .map_err(|error| format!("Could not disable dwell.service: {error}"))?;
        if !output.status.success() {
            return Err(format!(
                "Could not disable dwell.service: {}",
                String::from_utf8_lossy(&output.stderr).trim()
            ));
        }
    }
    let binary = if on { Some(binary_path()?) } else { None };
    set_entry(&config, binary.as_deref())?;
    Ok(None)
}

fn binary_path() -> Result<PathBuf, String> {
    let executable = std::env::current_exe()
        .map_err(|error| format!("Cannot find the running binary: {error}"))?;
    // Linux keeps the old inode running after a package replaces the executable.
    let bytes = executable.as_os_str().as_bytes();
    let executable = PathBuf::from(std::ffi::OsStr::from_bytes(
        bytes.strip_suffix(b" (deleted)").unwrap_or(bytes),
    ));
    let appdir = std::env::var_os("APPDIR")
        .filter(|path| !path.is_empty())
        .and_then(|path| std::fs::canonicalize(path).ok());
    Ok(std::env::var_os("APPIMAGE")
        .filter(|path| !path.is_empty())
        .filter(|_| appdir.is_some_and(|dir| executable.starts_with(dir)))
        .map(PathBuf::from)
        .unwrap_or(executable))
}

pub(super) fn migrate(config: &Path, unit_dirs: &[PathBuf]) -> Result<(), String> {
    let old_entry = config.join("autostart/day.spent.SpentDay.desktop");
    let old_service = service_enabled(config, "spentday.service");
    if !old_service && !enabled(config, "day.spent.SpentDay.desktop") {
        return Ok(());
    }
    if migration_uses_service(old_service, unit_dirs) {
        let output = Command::new("systemctl")
            .args(["--user", "enable", "dwell.service"])
            .output()
            .map_err(|error| format!("Could not enable dwell.service: {error}"))?;
        if !output.status.success() {
            return Err(format!(
                "Could not enable dwell.service: {}",
                String::from_utf8_lossy(&output.stderr).trim()
            ));
        }
    } else {
        set_entry(config, Some(&binary_path()?))?;
    }
    if old_service {
        remove_service_links(config, "spentday.service")
            .map_err(|error| format!("Could not remove old service links: {error}"))?;
        let _ = Command::new("systemctl")
            .args(["--user", "stop", "spentday.service"])
            .output();
    }
    if old_entry.exists() {
        std::fs::remove_file(&old_entry)
            .map_err(|error| format!("Could not remove the old autostart entry: {error}"))?;
    }
    Ok(())
}

fn migration_uses_service(old_service: bool, unit_dirs: &[PathBuf]) -> bool {
    old_service
        && unit_dirs
            .iter()
            .any(|dir| dir.join("dwell.service").is_file())
}

fn remove_service_links(config: &Path, unit: &str) -> std::io::Result<()> {
    for entry in std::fs::read_dir(config.join("systemd/user"))? {
        let entry = entry?;
        if entry.file_name().to_string_lossy().ends_with(".wants") {
            let link = entry.path().join(unit);
            if link
                .symlink_metadata()
                .is_ok_and(|metadata| metadata.is_symlink())
            {
                std::fs::remove_file(link)?;
            }
        }
    }
    Ok(())
}

fn set_entry(config: &Path, binary: Option<&Path>) -> Result<(), String> {
    let directory = config.join("autostart");
    let path = directory.join("dev.cravenceiling.Dwell.desktop");
    let result = (|| -> std::io::Result<()> {
        if let Some(binary) = binary {
            let binary = binary.to_str().filter(|binary| {
                Path::new(binary).is_absolute()
                    && !binary.chars().any(|c| {
                        c.is_control() || matches!(c, '%' | '$' | '"' | '\'' | '\\' | '`')
                    })
            }).ok_or_else(|| std::io::Error::other(
                "The app path must be absolute and cannot contain %, $, quotes, backslashes, backticks or control characters. Move Dwell to another folder.",
            ))?;
            let entry = TEMPLATE.replace(
                "Exec=dwell --background",
                &format!("Exec=\"{binary}\" --background"),
            );
            std::fs::create_dir_all(&directory)?;
            let mut temporary = tempfile::NamedTempFile::new_in(&directory)?;
            temporary.write_all(entry.as_bytes())?;
            temporary.persist(&path).map_err(|error| error.error)?;
        } else {
            match std::fs::read_to_string(&path) {
                Ok(entry) if entry.contains(APP_ID) => std::fs::remove_file(&path)?,
                Ok(_) => {
                    return Err(std::io::Error::other(
                        "The autostart entry belongs to another app. Remove it manually to turn off launch at login.",
                    ));
                }
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => return Err(error),
            }
        }
        Ok(())
    })();
    result.map_err(|error| format!("Could not update launch at login: {error}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn service_migration_preserves_the_mechanism_only_when_a_new_unit_exists() {
        let root = tempfile::tempdir().unwrap();
        let config = root.path().join("config");
        let dirs: Vec<_> = ["system", "data", "config/systemd/user"]
            .map(|dir| root.path().join(dir))
            .into();
        let wants = config.join("systemd/user/default.target.wants");
        std::fs::create_dir_all(&wants).unwrap();
        std::os::unix::fs::symlink("/removed/spentday.service", wants.join("spentday.service"))
            .unwrap();
        assert!(!migration_uses_service(
            service_enabled(&config, "spentday.service"),
            &dirs
        ));
        for dir in &dirs {
            std::fs::create_dir_all(dir).unwrap();
            let unit = dir.join("dwell.service");
            std::fs::write(&unit, "[Service]").unwrap();
            assert!(migration_uses_service(
                service_enabled(&config, "spentday.service"),
                &dirs
            ));
            std::fs::remove_file(unit).unwrap();
        }
        std::fs::remove_file(wants.join("spentday.service")).unwrap();
        std::fs::write(dirs[0].join("dwell.service"), "[Service]").unwrap();
        let old = config.join("autostart/day.spent.SpentDay.desktop");
        std::fs::create_dir_all(old.parent().unwrap()).unwrap();
        std::fs::write(old, "[Desktop Entry]").unwrap();
        assert!(!migration_uses_service(
            service_enabled(&config, "spentday.service"),
            &dirs
        ));
    }

    #[test]
    fn removes_only_old_service_links_in_wants_directories() {
        let config = tempfile::tempdir().unwrap();
        for name in [
            "default.target.wants",
            "graphical-session.target.wants",
            "other",
        ] {
            let dir = config.path().join("systemd/user").join(name);
            std::fs::create_dir_all(&dir).unwrap();
            for unit in ["spentday.service", "dwell.service"] {
                std::os::unix::fs::symlink("/removed/unit", dir.join(unit)).unwrap();
            }
        }
        remove_service_links(config.path(), "spentday.service").unwrap();
        remove_service_links(config.path(), "spentday.service").unwrap();
        for name in [
            "default.target.wants",
            "graphical-session.target.wants",
            "other",
        ] {
            let dir = config.path().join("systemd/user").join(name);
            let mut names: Vec<_> = std::fs::read_dir(dir)
                .unwrap()
                .map(|entry| entry.unwrap().file_name())
                .collect();
            names.sort();
            let expected: Vec<std::ffi::OsString> = if name == "other" {
                vec!["dwell.service".into(), "spentday.service".into()]
            } else {
                vec!["dwell.service".into()]
            };
            assert_eq!(names, expected);
        }
    }

    #[test]
    fn entry_round_trip_and_hidden_entry() {
        let config = tempfile::tempdir().unwrap();
        let config = config.path();
        assert!(!enabled(config, "dev.cravenceiling.Dwell.desktop"));
        set_entry(config, Some(Path::new("/opt/Dwell/dwell"))).unwrap();
        assert!(enabled(config, "dev.cravenceiling.Dwell.desktop"));
        let path = config.join("autostart/dev.cravenceiling.Dwell.desktop");
        let entry = std::fs::read_to_string(&path).unwrap();
        assert!(entry.contains("Exec=\"/opt/Dwell/dwell\" --background\n"));
        for disabled in ["Hidden=true", "X-GNOME-Autostart-enabled=false"] {
            std::fs::write(&path, format!("{entry}{disabled}\n")).unwrap();
            assert!(!enabled(config, "dev.cravenceiling.Dwell.desktop"));
        }
        set_entry(config, Some(Path::new("/opt/new.AppImage"))).unwrap();
        assert!(enabled(config, "dev.cravenceiling.Dwell.desktop"));
        assert_eq!(
            std::fs::read_dir(path.parent().unwrap()).unwrap().count(),
            1
        );
        set_entry(config, None).unwrap();
        set_entry(config, None).unwrap();
        assert!(!enabled(config, "dev.cravenceiling.Dwell.desktop"));
    }

    #[test]
    fn migrates_enabled_legacy_entries_and_preserves_disabled_ones() {
        for disabled in ["", "Hidden=true", "X-GNOME-Autostart-enabled=false"] {
            let config = tempfile::tempdir().unwrap();
            let old = config.path().join("autostart/day.spent.SpentDay.desktop");
            std::fs::create_dir_all(old.parent().unwrap()).unwrap();
            std::fs::write(&old, format!("[Desktop Entry]\n{disabled}\n")).unwrap();
            migrate(config.path(), &[]).unwrap();
            migrate(config.path(), &[]).unwrap();
            assert_eq!(autostart_enabled(config.path()), disabled.is_empty());
            assert_eq!(old.exists(), !disabled.is_empty());
        }
    }

    #[test]
    fn foreign_entry_is_not_removed() {
        let config = tempfile::tempdir().unwrap();
        let path = config
            .path()
            .join("autostart/dev.cravenceiling.Dwell.desktop");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, "[Desktop Entry]\nExec=another-app\n").unwrap();
        assert!(
            set_entry(config.path(), None)
                .unwrap_err()
                .contains("another app")
        );
        assert!(path.exists());
    }

    #[test]
    fn unsupported_binary_paths_are_refused() {
        let config = tempfile::tempdir().unwrap();
        for bad in [
            "relative", "/tmp/%", "/tmp/$", "/tmp/\"", "/tmp/'", "/tmp/\\", "/tmp/`", "/tmp/\n",
            "/tmp/\t",
        ] {
            assert!(
                set_entry(config.path(), Some(Path::new(bad))).is_err(),
                "{bad:?}"
            );
        }
        assert!(!config.path().join("autostart").exists());
    }

    #[test]
    fn enabled_service_counts_even_when_entry_is_hidden() {
        use std::os::unix::fs::symlink;
        let config = tempfile::tempdir().unwrap();
        let wants = config
            .path()
            .join("systemd/user/graphical-session.target.wants");
        std::fs::create_dir_all(&wants).unwrap();
        let link = wants.join("dwell.service");
        let unit = config.path().join("systemd/user/dwell.service");
        symlink(&unit, &link).unwrap();
        assert!(!autostart_enabled(config.path()));
        std::fs::write(&unit, "[Service]\nExecStart=/usr/bin/dwell\n").unwrap();
        let entry = config
            .path()
            .join("autostart/dev.cravenceiling.Dwell.desktop");
        std::fs::create_dir_all(entry.parent().unwrap()).unwrap();
        std::fs::write(entry, "Hidden=true\n").unwrap();
        assert!(autostart_enabled(config.path()));
        std::fs::remove_file(link).unwrap();
        assert!(!autostart_enabled(config.path()));
    }
    #[test]
    fn only_a_dangling_legacy_service_counts_as_enabled() {
        let config = tempfile::tempdir().unwrap();
        let wants = config.path().join("systemd/user/default.target.wants");
        std::fs::create_dir_all(&wants).unwrap();
        for unit in ["dwell.service", "spentday.service"] {
            std::os::unix::fs::symlink("/removed/unit", wants.join(unit)).unwrap();
            assert_eq!(
                service_enabled(config.path(), unit),
                unit == "spentday.service"
            );
        }
        assert!(!autostart_enabled(config.path()));
    }
}
