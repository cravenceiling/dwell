use std::io;
use std::path::Path;
use std::process::{Command, Stdio};

pub(crate) const GNOME: &[(&str, &str)] = &[
    (
        "metadata.json",
        include_str!("../linux/gnome-extension/metadata.json"),
    ),
    (
        "extension.js",
        include_str!("../linux/gnome-extension/extension.js"),
    ),
];
pub(crate) const KWIN: &[(&str, &str)] = &[
    (
        "metadata.json",
        include_str!("../linux/kwin-script/metadata.json"),
    ),
    (
        "contents/code/main.js",
        include_str!("../linux/kwin-script/contents/code/main.js"),
    ),
];

pub(crate) fn remove_legacy_helpers(data: &Path) -> io::Result<()> {
    for legacy in [
        "gnome-shell/extensions/spentday@spent.day",
        "kwin/scripts/spentday-focus",
    ] {
        let path = data.join(legacy);
        if path.is_dir() {
            std::fs::remove_dir_all(path)?;
        }
    }
    Ok(())
}

pub(crate) fn write_package(root: &Path, files: &[(&str, &str)]) -> io::Result<()> {
    for (name, contents) in files {
        let path = root.join(name);
        std::fs::create_dir_all(path.parent().unwrap())?;
        std::fs::write(path, contents)?;
    }
    Ok(())
}

pub fn install() -> io::Result<()> {
    let desktop = std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default();
    let programs: &[&str] = if desktop.contains("GNOME") {
        &["gnome-shell", "gnome-extensions"]
    } else if desktop.contains("KDE") {
        &["kpackagetool6", "kwriteconfig6", "qdbus6"]
    } else {
        return Err(io::Error::other(
            "Run --install-helpers from a GNOME 45+ or Plasma 6 desktop session",
        ));
    };
    // Emulated spawns can report missing commands as failed child exits.
    let search_path = std::env::var_os("PATH").unwrap_or_else(|| "/bin:/usr/bin".into());
    for program in programs {
        if !std::env::split_paths(&search_path).any(|directory| directory.join(program).is_file()) {
            return Err(io::Error::other(format!(
                "Missing command {program}. Focus helpers require GNOME 45+ or Plasma 6"
            )));
        }
    }
    let data = crate::platform::data_dir().map_err(io::Error::other)?;
    if desktop.contains("GNOME") {
        let output = Command::new("gnome-shell")
            .arg("--version")
            .output()
            .map_err(|error| {
                io::Error::other(format!(
                    "gnome-shell: {error}. Focus helpers require GNOME 45+ or Plasma 6"
                ))
            })?;
        let version = String::from_utf8_lossy(&output.stdout);
        let major = version
            .split_whitespace()
            .last()
            .and_then(|version| version.split('.').next())
            .and_then(|major| major.parse::<u32>().ok());
        if !output.status.success() || major.is_none_or(|major| major < 45) {
            return Err(io::Error::other(format!(
                "gnome-shell reported {:?}. Focus helpers require GNOME 45+ or Plasma 6",
                version.trim()
            )));
        }
        remove_legacy_helpers(&data)?;
        write_package(
            &data.join("gnome-shell/extensions/dwell@cravenceiling.dev"),
            GNOME,
        )?;
        if !Command::new("gnome-extensions")
            .args(["enable", "dwell@cravenceiling.dev"])
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|status| status.success())
        {
            println!(
                "Log out and back in, then run: gnome-extensions enable dwell@cravenceiling.dev"
            );
        }
    } else if desktop.contains("KDE") {
        remove_legacy_helpers(&data)?;
        // kpackagetool chooses the user's XDG data directory and handles existing installs.
        let package = tempfile::tempdir()?;
        write_package(package.path(), KWIN)?;
        if !Command::new("kpackagetool6")
            .args(["--type=KWin/Script", "--install"])
            .arg(package.path())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|status| status.success())
            && !Command::new("kpackagetool6")
                .args(["--type=KWin/Script", "--upgrade"])
                .arg(package.path())
                .status()?
                .success()
        {
            return Err(io::Error::other(
                "kpackagetool6 could not install the KWin script",
            ));
        }
        if !Command::new("kwriteconfig6")
            .args([
                "--file",
                "kwinrc",
                "--group",
                "Plugins",
                "--key",
                "dwell-focusEnabled",
                "true",
            ])
            .status()?
            .success()
        {
            return Err(io::Error::other(
                "kwriteconfig6 could not enable the KWin script",
            ));
        }
        let _ = Command::new("qdbus6")
            .args([
                "org.kde.KWin",
                "/Scripting",
                "org.kde.kwin.Scripting.unloadScript",
                "dwell-focus",
            ])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
        if !Command::new("qdbus6")
            .args(["org.kde.KWin", "/Scripting", "org.kde.kwin.Scripting.start"])
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|status| status.success())
        {
            println!("Log out and back in to start the KWin script.");
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn removes_only_old_user_helpers() {
        let data = tempfile::tempdir().unwrap();
        for name in [
            "gnome-shell/extensions/spentday@spent.day",
            "kwin/scripts/spentday-focus",
            "gnome-shell/extensions/dwell@cravenceiling.dev",
            "kwin/scripts/dwell-focus",
        ] {
            let path = data.path().join(name);
            std::fs::create_dir_all(&path).unwrap();
            std::fs::write(path.join("metadata.json"), "keep").unwrap();
        }
        remove_legacy_helpers(data.path()).unwrap();
        remove_legacy_helpers(data.path()).unwrap();
        assert!(
            !data
                .path()
                .join("gnome-shell/extensions/spentday@spent.day")
                .exists()
        );
        assert!(!data.path().join("kwin/scripts/spentday-focus").exists());
        for name in [
            "gnome-shell/extensions/dwell@cravenceiling.dev",
            "kwin/scripts/dwell-focus",
        ] {
            assert_eq!(
                std::fs::read_to_string(data.path().join(name).join("metadata.json")).unwrap(),
                "keep"
            );
        }
    }
}
