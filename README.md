<p align="center">
  <img src="apps/desktop/linux/data/icons/dev.cravenceiling.Dwell.svg" alt="" width="88" height="88">
</p>

<h1 align="center">Dwell</h1>

<p align="center">
  Screen time for all your devices, in one dashboard.<br>
  Open source, with end-to-end encrypted sync over your home network.
</p>

<p align="center">
  <img src="https://img.shields.io/badge/license-MIT-3584e4?style=flat-square" alt="License: MIT">
  <img src="https://img.shields.io/badge/macOS%20%7C%20Linux%20%7C%20Android-3584e4?style=flat-square" alt="Runs on macOS, Linux and Android">
  <img src="https://img.shields.io/badge/status-early-e5a50a?style=flat-square" alt="Status: early">
</p>

<p align="center">
  <img src="apps/desktop/screenshots/macos/dashboard-day-demo.png" alt="The macOS day treemap across three devices" height="320">
  <img src="apps/desktop/screenshots/linux/dashboard-day-demo.png" alt="The Linux day treemap across three devices" height="320">
  <img src="apps/android/screenshots/dashboard.png" alt="The Android dashboard" height="320">
</p>

Dwell records which app, and which website, is in front of you on your Mac, your Linux machine and your Android phone. Sync puts them all on one dashboard. If your browser had 2 hours today, Dwell shows how much of that went to YouTube, GitHub or the news.

- **All your devices.** Every device shows one dashboard with the time from all of them.
- **Sites, not just apps.** Browser time is split by domain. Private windows report no site. Safari sites stay off unless enabled, because Safari cannot identify private windows.
- **Nothing you didn't ask for.** It keeps app names, domains, times and device names. Never a full web address, a page title or a window title.
- **Your devices, your key.** Devices sharing a sync code sync directly on your home network. An optional self-hosted relay syncs across networks and cannot read your data.
- **Desktop and Android.** One Rust desktop app on Rune for macOS and Linux, and Jetpack Compose on Android, share the Rust core.

## Desktop app

The [desktop guide](apps/desktop/README.md) covers macOS 14 or later on Apple Silicon and Linux on GNOME, KDE, Sway, Hyprland and X11. Building needs [Rust](https://rustup.rs) stable and a C compiler. macOS also needs Apple's Command Line Tools. Linux needs pkg-config, libxkbcommon and Wayland development files, plus a Vulkan driver to render.

On macOS, from the repository root:

```sh
apps/desktop/macos/make-dev-cert.sh   # optional stable local signing identity
apps/desktop/macos/bundle.sh
apps/desktop/macos/install.sh
```

On Linux x86_64:

```sh
curl -fsSL https://github.com/cravenceiling/dwell/releases/latest/download/install.sh | sh
```

The installer chooses a package for the distribution, enables start at login and starts tracking. If no Vulkan driver is installed, it asks before adding one. Settings > Launch at login turns off the XDG autostart entry. Remove a manually added compositor startup line from its config to turn that off. On Sway, i3 and Hyprland without an active XDG autostart target, the installer prints the compositor startup line to add. Hyprland under uwsm, including Omarchy, uses the normal autostart entry.

To build from source on Debian 13 or Ubuntu with recent Mesa:

```sh
sudo apt install build-essential pkg-config libxkbcommon-dev libwayland-dev libxkbcommon-x11-0 libx11-6 libx11-xcb1 libxcursor1 libxi6 mesa-vulkan-drivers libvulkan1
apps/desktop/linux/install.sh
```

macOS starts in the menu bar, with onboarding on the first launch. Linux opens the dashboard. Closing the dashboard keeps tracking. `--background` or `-b` starts without a window; `--dashboard` opens it; `--settings` opens its Settings overlay; `--day YYYY-MM-DD` selects a date, with invalid dates falling back to today. `--demo` uses sample data without opening the database or starting tracking, the extension listener or automatic sync. The last launch flag wins. Use Quit Dwell or Cmd/Ctrl+Q to stop and flush tracking.

To sync, create a sync code on one device and join with it on the others. Devices find each other on the same home network; no server is needed. To sync across networks, configure an optional [`dwell-server`](server/README.md) relay URL on a device that can forward the data. Existing sync codes and relay URLs keep working.

## Android and browser extension

[Android 8 or later](apps/android/README.md) has a signed APK in Releases. Building from source needs JDK 21, the Android SDK and NDK. The [browser extension](extension/README.md) reports sites for Firefox on macOS and browsers on Linux. There's no Windows app yet. Apple does not let iOS apps export Screen Time data.

## Releases

Download from [Releases](https://github.com/cravenceiling/dwell/releases):

| Platform | Download | Get started |
|---|---|---|
| macOS 14+, Apple Silicon | `Dwell-<version>-arm64.dmg` | Open it and drag Dwell to Applications. |
| Debian 13 / Ubuntu 24.04+, x86_64 | `dwell_<version>-1_amd64.deb` | `sudo apt install ./dwell_<version>-1_amd64.deb` |
| Linux, x86_64, glibc 2.35+ | `Dwell-<version>-x86_64.AppImage` | `chmod +x Dwell-*.AppImage`, then `./Dwell-<version>-x86_64.AppImage` |
| Arch Linux, x86_64 | `dwell-<version>-1-x86_64.pkg.tar.zst` | `sudo pacman -U ./dwell-<version>-1-x86_64.pkg.tar.zst` |
| Android 8+, arm64 or x86_64 | `Dwell-<version>.apk` | `adb install -r Dwell-<version>.apk`, or open it on your phone and allow installing from the browser. |

The macOS app is not notarized. After each download, allow the blocked launch in System Settings > Privacy & Security > Open Anyway.

The `.deb` is built on Ubuntu 24.04 and requires glibc 2.39 or later. The AppImage is built on Ubuntu 22.04 and requires glibc 2.35 or later. The AppImage includes the app, desktop entry, icon and embedded GNOME/KDE helpers. The GNOME and KDE Wayland focus helpers require GNOME 45+ or Plasma 6, regardless of the glibc floor. Install the host's Vulkan driver, Wayland, xkbcommon and X11 libraries; these are not bundled. See the [Linux release guide](apps/desktop/README.md#linux-release-downloads) for package commands and FUSE-free launch.

Before moving from a source `install.sh` installation to the `.deb`, remove the old user binary, desktop entries, icon, unit and helpers using the [migration commands](apps/desktop/README.md#debian-and-ubuntu). They otherwise shadow the package.

For manual installs, open Dwell and turn on Settings > Launch at login. The toggle also recognizes and can disable an enabled `dwell.service` user unit. To use that unit instead, run `systemctl --user enable --now dwell` as your desktop user. Choose one startup method. The unit needs the compositor environment described under [Linux sessions](apps/desktop/README.md#linux-sessions).

On GNOME 45+ Wayland, run `gnome-extensions enable dwell@cravenceiling.dev`, then log out and back in. If GNOME does not see the new extension, log out and back in before enabling it too. On Plasma 6 Wayland, run `kwriteconfig6 --file kwinrc --group Plugins --key dwell-focusEnabled true`, then log out and back in. AppImage users must first run `./Dwell-<version>-x86_64.AppImage --install-helpers` from that session. Debian and Arch packages ship the helpers system-wide. The one-command installer enables those packaged copies and uses `--install-helpers` only for AppImage installs. After helper updates, log out and back in to reload them.

To cut a release, set the same version in `apps/desktop/macos/Info.plist`, `apps/desktop/Cargo.toml`, and `packaging/arch/PKGBUILD`, push a matching tag, such as `git tag v0.1.0 && git push origin v0.1.0`, then run `apps/desktop/macos/release.sh v0.1.0` on an Apple Silicon Mac. Use `major.minor.patch` with minor and patch below 100. The tag starts the release workflow, which checks the versions, builds the Arch package, `.deb`, AppImage and Android APK on GitHub-hosted Linux runners, and adds them to the release. Android uses that version and derives an increasing version code. `release.sh` builds and signs the DMG on the Mac and adds it to the same release; see [Releases](apps/desktop/README.md#releases). Manual workflow runs upload the Linux and Android downloads as workflow artifacts without publishing a release.

Android builds require the [Android signing secrets](apps/android/README.md#release-workflow-signing). Keep the same key for every release so installed apps can update.

## Docs

- [Privacy](docs/PRIVACY.md): what is stored, what sync sends, and which private windows are skipped.
- [Design](docs/DESIGN.md): the data model, the sync protocol, and how each platform collects.
- [Testing](docs/TESTING.md): what has been tested on real builds, and how to run the checks.

## Repository

| Path | What it is |
|---|---|
| [`core/`](core/README.md) | Rust core for storage, summaries, website attribution and sync. The desktop app links it directly; Kotlin calls it through UniFFI. |
| [`apps/desktop/`](apps/desktop/README.md) | One Rust app on Rune for macOS and Linux. |
| [`apps/android/`](apps/android/README.md) | Kotlin and Jetpack Compose app. |
| [`extension/`](extension/README.md) | WebExtension for Chrome and Firefox. |
| [`server/`](server/README.md) | Optional self-hosted relay that stores encrypted batches only. |
| [`cli/`](cli/README.md) | `dwell-cli`, to inspect a database, simulate a device, or sync from a terminal. |

## License

[MIT](LICENSE)
