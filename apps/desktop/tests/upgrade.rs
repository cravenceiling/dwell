use std::fs;
use std::io::Write;
use std::process::{Command, Stdio};

// These path and entry operations use only std, so their Linux tests also run on macOS.
#[cfg(not(target_os = "linux"))]
#[allow(dead_code)]
#[path = "../src/platform/linux/autostart.rs"]
mod autostart;

#[test]
fn installers_remove_only_the_old_user_install_when_its_binary_exists() {
    for script in [
        include_str!("../../../packaging/install.sh"),
        include_str!("../linux/install.sh"),
    ] {
        let function = script
            .split("remove_old_install() {\n")
            .nth(1)
            .unwrap()
            .split("\n}\n")
            .next()
            .unwrap();
        let function = format!(
            "remove_old_install() {{\n{function}\n}}\nremove_old_install \"$1\" \"$2\" \"$2\"\n"
        );
        let root = tempfile::tempdir().unwrap();
        let tools = root.path().join("bin");
        fs::create_dir(&tools).unwrap();
        for command in ["rm", "find"] {
            std::os::unix::fs::symlink(
                if command == "rm" {
                    "/bin/rm"
                } else {
                    "/usr/bin/find"
                },
                tools.join(command),
            )
            .unwrap();
        }
        let prefix = root.path().join("custom-prefix");
        let data = root.path().join("custom-data");
        fs::create_dir_all(prefix.join("bin")).unwrap();
        let files = [
            "applications/day.spent.SpentDay.desktop",
            "icons/hicolor/scalable/apps/day.spent.SpentDay.svg",
            "icons/hicolor/32x32/apps/day.spent.SpentDay.png",
            "icons/hicolor/scalable/status/spentday-symbolic.svg",
            "gnome-shell/extensions/spentday@spent.day/metadata.json",
            "kwin/scripts/spentday-focus/metadata.json",
            "icons/hicolor/scalable/apps/dev.cravenceiling.Dwell.svg",
            "applications/dev.cravenceiling.Dwell.desktop",
        ];
        for file in files {
            let path = data.join(file);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, file).unwrap();
        }
        fs::write(prefix.join("bin/dwell"), "new").unwrap();
        let run = || {
            let result = Command::new("/bin/sh")
                .args(["-c", &function, "test"])
                .arg(&prefix)
                .arg(&data)
                .env("PATH", &tools)
                .env("XDG_DATA_HOME", &data)
                .output()
                .unwrap();
            assert!(result.status.success(), "{result:?}");
        };
        run();
        for file in files {
            assert!(data.join(file).exists());
        }
        fs::write(prefix.join("bin/spentday"), "old").unwrap();
        run();
        run();
        assert_eq!(
            fs::read_dir(prefix.join("bin"))
                .unwrap()
                .map(|entry| entry.unwrap().file_name())
                .collect::<Vec<_>>(),
            ["dwell"]
        );
        for (index, file) in files.iter().enumerate() {
            assert_eq!(data.join(file).exists(), index >= 6, "{file}");
            if index >= 6 {
                assert_eq!(fs::read_to_string(data.join(file)).unwrap(), *file);
            }
        }
        assert_eq!(fs::read_to_string(prefix.join("bin/dwell")).unwrap(), "new");
    }
}

#[test]
fn macos_login_detection_requires_an_enabled_exact_old_bundle_in_one_entry() {
    let script = include_str!("../macos/install.sh");
    let function = script
        .split("legacy_login_enabled() {\n")
        .nth(1)
        .unwrap()
        .split("\n}\n")
        .next()
        .unwrap();
    let function = format!("legacy_login_enabled() {{\n{function}\n}}\nlegacy_login_enabled\n");
    for (dump, enabled) in [
        (
            "#1:\n Bundle Identifier: day.spent.SpentDay\n Disposition: [enabled, allowed]\n",
            true,
        ),
        (
            "#1:\n Disposition: [enabled, allowed]\n Bundle Identifier: day.spent.SpentDay\n",
            true,
        ),
        (
            "#1:\n Bundle Identifier: day.spent.SpentDay\n Disposition: [disabled, allowed]\n",
            false,
        ),
        (
            "#1:\n Bundle Identifier: day.spent.SpentDay.dev\n Disposition: [enabled, allowed]\n",
            false,
        ),
        (
            "#1:\n Bundle Identifier: day.spent.SpentDay\n Disposition: [disabled]\n#2:\n Bundle Identifier: other\n Disposition: [enabled]\n",
            false,
        ),
        (
            "Bundle Identifier: day.spent.SpentDay\nDisposition: [enabled]\n",
            false,
        ),
        ("unrecognized output", false),
        ("", false),
    ] {
        let mut child = Command::new("sh")
            .args(["-c", &function])
            .stdin(Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(dump.as_bytes())
            .unwrap();
        assert_eq!(child.wait().unwrap().success(), enabled, "{dump}");
    }
}

#[test]
fn macos_login_dump_failure_uses_first_install_defaults_and_honors_opt_out() {
    let script = include_str!("../macos/install.sh");
    let detection = script
        .split("  if btm=$(sfltool")
        .nth(1)
        .unwrap()
        .split("  osascript")
        .next()
        .unwrap();
    let enable = script
        .split("if { [ \"$was_installed\" = false ]")
        .nth(1)
        .unwrap()
        .split("\nopen ")
        .next()
        .unwrap();
    let parser = script
        .split("legacy_login_enabled() {\n")
        .nth(1)
        .unwrap()
        .split("\n}\n")
        .next()
        .unwrap();
    for (status, dump, expected) in [
        (1, "", true),
        (
            0,
            "#1:\n Bundle Identifier: day.spent.SpentDay\n Disposition: [enabled]\n",
            true,
        ),
        (
            0,
            "#1:\n Bundle Identifier: day.spent.SpentDay\n Disposition: [disabled]\n",
            false,
        ),
        (0, "", false),
    ] {
        for opt_out in [false, true] {
            let root = tempfile::tempdir().unwrap();
            let bin = root.path().join("Contents/MacOS");
            fs::create_dir_all(&bin).unwrap();
            let binary = bin.join("Dwell");
            fs::write(
                &binary,
                "#!/bin/sh\nprintf '%s\\n' \"$*\" > \"$dest/calls\"\n",
            )
            .unwrap();
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(binary, fs::Permissions::from_mode(0o755)).unwrap();
            let code = format!(
                "legacy_login_enabled() {{\n{parser}\n}}\nsfltool() {{ printf '%s' \"$dump\"; return \"$status\"; }}\nlegacy_autostart=false\nwas_installed=true\nif btm=$(sfltool{detection}\nif {{ [ \"$was_installed\" = false ]{enable}"
            );
            let output = Command::new("/bin/bash")
                .args(["-euc", &code])
                .env("dump", dump)
                .env("status", status.to_string())
                .env("dest", root.path())
                .env("DWELL_NO_AUTOSTART", if opt_out { "1" } else { "0" })
                .output()
                .unwrap();
            assert!(output.status.success(), "{output:?}");
            assert_eq!(
                String::from_utf8(output.stdout).unwrap(),
                if status == 0 {
                    "Read the old login item; preserving its enabled setting.\n"
                } else {
                    "Could not read the old login item; using first-install launch-at-login defaults.\n"
                }
            );
            let calls = root.path().join("calls");
            assert_eq!(calls.exists(), expected && !opt_out);
            if calls.exists() {
                assert_eq!(fs::read_to_string(calls).unwrap(), "--enable-autostart\n");
            }
        }
    }
}
