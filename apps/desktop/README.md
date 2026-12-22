# Dwell desktop

One Rust app on [Rune](https://github.com/anomalyco/rune) for macOS and Linux, linked directly to `dwell-core`. The desktop crate has its own workspace and lockfile so server and CLI builds do not compile Rune.

## Build and install

Use Rust stable and a C compiler. Rune is pinned in `Cargo.toml` and `Cargo.lock`.

On Apple Silicon, install Apple's Command Line Tools. The app runs on macOS 14 or later. From the repository root:

```sh
apps/desktop/macos/make-dev-cert.sh   # optional, see Signing
apps/desktop/macos/bundle.sh
apps/desktop/macos/install.sh
```

`bundle.sh` builds `apps/desktop/macos/build/Dwell.app`. `install.sh` copies it to `/Applications` and opens it. A first install also turns on start at login; set `DWELL_NO_AUTOSTART=1` to skip that. After a reinstall, Settings > Launch at login or `"/Applications/Dwell.app/Contents/MacOS/Dwell" --enable-autostart` turns it on. The scripts target arm64; Intel Macs are not supported yet.

On Linux x86_64, install the latest release:

```sh
curl -fsSL https://github.com/cravenceiling/dwell/releases/latest/download/install.sh | sh
```

The installer chooses an Arch package, a Debian package on glibc 2.39 or later, or an AppImage on other distributions. Without sudo, it uses the AppImage. The AppImage requires glibc 2.35 or later.

Dwell draws its window with Vulkan. When no Vulkan driver is installed, the installer names the package it would add on Arch, Debian or Ubuntu and asks before installing it. Without a terminal to ask on, it skips the driver and prints the install command. Tracking runs without a driver, but the dashboard does not open.

The installer enables start at login and starts tracking. On Sway, i3 or Hyprland without an active XDG autostart target, it prints the compositor startup line to add instead. Hyprland under uwsm, including Omarchy, uses the normal autostart entry. Settings > Launch at login turns off the XDG autostart entry. Remove a manually added compositor startup line from its config to turn that off.

Set `DWELL_VERSION=v0.1.0` or `DWELL_VERSION=0.1.0` to choose a release, `DWELL_INSTALL=appimage` to choose AppImage, `DWELL_NO_AUTOSTART=1` to skip start at login, or `DWELL_INSTALL_DRIVER=1` to install a missing Vulkan driver without asking. When piping the installer, pass these variables to `sh`.

To build from source on Debian 13 or Ubuntu with recent Mesa:

```sh
sudo apt install build-essential pkg-config libxkbcommon-dev libwayland-dev libxkbcommon-x11-0 libx11-6 libx11-xcb1 libxcursor1 libxi6 mesa-vulkan-drivers libvulkan1
apps/desktop/linux/install.sh
# Or install a systemd user service instead of an autostart entry:
apps/desktop/linux/install.sh --systemd
```

Linux needs a Vulkan driver. Mesa lavapipe supports machines without a GPU; use trixie or newer for headless renders. Arch build packages are `base-devel git rust libxkbcommon libxkbcommon-x11 wayland vulkan-icd-loader libx11 libxcursor libxi hicolor-icon-theme`. Install a Vulkan driver for the machine too.

`PREFIX` changes the Linux install location from `~/.local` and must be absolute. After helper updates, log out and back in to reload the GNOME extension or KWin script. On GNOME enable `dwell@cravenceiling.dev`; on KDE enable Dwell Focus under System Settings > Window Management > KWin Scripts.

For an unbundled development build:

```sh
cd apps/desktop
cargo build --locked
./target/debug/dwell --demo --dashboard
```

## Linux release downloads

For manual installation, download an x86_64 artifact from [Releases](https://github.com/cravenceiling/dwell/releases).

| Artifact | Build base and glibc floor | Install or launch |
|---|---|---|
| `.deb` | Ubuntu 24.04, glibc 2.39 | `sudo apt install ./dwell_<version>-1_amd64.deb` |
| AppImage | Ubuntu 22.04, glibc 2.35 | `chmod +x Dwell-*.AppImage`, then `./Dwell-<version>-x86_64.AppImage` |
| Arch package | Rolling Arch Linux | `sudo pacman -U ./dwell-<version>-1-x86_64.pkg.tar.zst` |

The GNOME and KDE Wayland focus helpers require GNOME 45+ or Plasma 6, regardless of the glibc floor. Older GNOME and Plasma versions do not support these helpers.

### Debian and Ubuntu

The `.deb` installs `/usr/bin/dwell`, the desktop entry, icon, systemd user unit, and system-wide GNOME and KWin helper files. It depends on the runtime libraries and recommends `mesa-vulkan-drivers`. Debian 13 and Ubuntu 24.04 or later meet its libc floor. Install the Vulkan driver for the GPU if Mesa is not appropriate.

Before moving from `linux/install.sh` to the `.deb`, quit Dwell and run `systemctl --user disable --now dwell` if the source install used `--systemd`. Remove the files below so the old binary, unit and helpers do not shadow the package. These are the default paths; substitute your `PREFIX`, `XDG_CONFIG_HOME` and `XDG_DATA_HOME` if customized.

```sh
rm -f ~/.local/bin/dwell \
  ~/.local/share/applications/dev.cravenceiling.Dwell.desktop \
  ~/.local/share/icons/hicolor/scalable/apps/dev.cravenceiling.Dwell.svg \
  ~/.config/autostart/dev.cravenceiling.Dwell.desktop \
  ~/.config/systemd/user/dwell.service
rm -rf ~/.local/share/gnome-shell/extensions/dwell@cravenceiling.dev \
  ~/.local/share/kwin/scripts/dwell-focus
systemctl --user daemon-reload
```

Keep `~/.local/share/dwell`, which holds your data. Install the `.deb` after removing the old files.

Start the app with `dwell`. For manual installs, turn on Settings > Launch at login. The toggle also recognizes an enabled `dwell.service` user unit and disables it when turned off. To use that unit instead of a desktop entry, run `systemctl --user enable --now dwell` as your desktop user. The unit needs the environment described under [Linux sessions](#linux-sessions).

On GNOME 45+, enable the packaged system-wide extension with `gnome-extensions enable dwell@cravenceiling.dev`, then log out and back in. If GNOME does not see the newly installed extension yet, log out and back in before running the command too.

On Plasma 6, enable the packaged KWin script with the same command as `install.sh`:

```sh
kwriteconfig6 --file kwinrc --group Plugins --key dwell-focusEnabled true
```

Then log out and back in. Repeat the logout after helper updates. The Arch package uses the same helper setup. Debian and Arch packages ship these helpers system-wide. The one-command installer only enables the packaged copies. Use `--install-helpers` for AppImage and source builds; its user copies shadow packaged helpers.

### AppImage

The AppImage bundles the release binary, desktop entry, SVG icon, license and embedded helper sources. Rust dependencies, including Rune and SQLite, are linked into the binary. No shared libraries from the build host are bundled. The host supplies glibc, libgcc, Vulkan and its drivers, Wayland, xkbcommon and X11. This follows the [AppImage exclude-list conventions](https://github.com/AppImage/pkg2appimage/blob/master/excludelist) so graphics drivers use their matching system libraries.

On Ubuntu, install the runtime libraries and a Vulkan driver:

```sh
sudo apt install libxkbcommon0 libxkbcommon-x11-0 libwayland-client0 libvulkan1 libx11-6 libx11-xcb1 libxcursor1 libxi6 mesa-vulkan-drivers
```

Use recent Mesa for rendering. The glibc floor alone does not guarantee that an older Vulkan driver supports Rune. Normal AppImage launch needs FUSE. Without it, run:

```sh
./Dwell-<version>-x86_64.AppImage --appimage-extract-and-run
```

From a GNOME 45+ or Plasma 6 Wayland session, install and enable the focus helper:

```sh
./Dwell-<version>-x86_64.AppImage --install-helpers
# Without FUSE:
./Dwell-<version>-x86_64.AppImage --appimage-extract-and-run --install-helpers
```

`dwell --install-helpers` also works with a source-built binary. It writes the GNOME extension to `$XDG_DATA_HOME/gnome-shell/extensions/dwell@cravenceiling.dev` or installs the KWin package at `$XDG_DATA_HOME/kwin/scripts/dwell-focus`, using `~/.local/share` when `XDG_DATA_HOME` is unset. GNOME uses `gnome-extensions enable`; KDE needs `kpackagetool6`, `kwriteconfig6` and `qdbus6`, as with `linux/install.sh`. It enables the KWin script, unloads the previous copy and starts it again. Follow any printed logout instructions. Helper updates may need a logout and login.

Turn on Settings > Launch at login to track at login. Keep the AppImage at the same absolute path after enabling it.

## Launch and quit

| Argument | Effect |
|---|---|
| No launch flag | macOS stays in the menu bar, except for first-launch onboarding. Linux opens the dashboard and adds a system tray icon. |
| `--background`, `-b` | Track without opening the dashboard. Keep the macOS menu bar item or Linux system tray icon available. |
| `--dashboard` | Open the dashboard. |
| `--settings` | Open the dashboard with its Settings overlay. |
| `--day YYYY-MM-DD` | Select a local date. A missing or invalid date falls back to today. |
| `--install-helpers` | Install and enable the current user's GNOME 45+ or Plasma 6 focus helper for AppImage or source builds, then exit. |
| `--demo` | Use fixed sample data, without opening the database, tracking, listening for the extension or auto syncing. |

The last launch flag wins. Arguments the app does not consume go to Rune, including `--snap`, `--scene`, `--window` and `--tree`.

Closing the dashboard keeps tracking and retains the selected day and drill. Quit Dwell or Cmd/Ctrl+Q stops the process and flushes the current span. SIGTERM and SIGINT use the same shutdown path. A startup failure opens a fatal window even in background mode; dismissing it exits with code 3. A missing display logs an error and exits with code 1. Before a Linux window launch, including one forwarded to a running instance, Dwell checks for Vulkan adapters without creating a device. If none is available, it prints installation instructions, attempts a desktop notification and exits with code 4. Background tracking skips this check, and headless tools use Rune's own errors.

On Linux, left-click the hourglass tray icon to show Today, its wall-clock total and up to three apps with their durations. Click the total, an app or Open Dashboard to open or raise the dashboard. The menu also offers Sync Now, Settings… and Quit Dwell. Sync Now is disabled until sync is configured and shows Syncing… while running. After a startup failure, the menu shows no totals, dashboard actions show the fatal window, and Sync Now and Settings are disabled. Quit uses the same shutdown path as SIGTERM.

A second Linux launch forwards its activation token and whether to show the dashboard to the running process. Demo uses a separate instance name. On macOS, reopening the app opens the retained dashboard.

The dashboard refreshes every 30 seconds. Automatic sync runs after 10 seconds, then every 5 minutes, and when another device appears nearby. Demo data covers 28 October 2026 and four earlier Wednesdays; other days are empty.

On macOS, launches without a terminal on stderr append diagnostics to `~/Library/Logs/Dwell/dwell.log`. At startup, a file larger than 5 MiB is truncated. The log records break display assignments, quit reasons, the final exit code, and panics with thread names and backtraces. Terminal launches keep stderr in the terminal. Linux keeps stderr for the systemd journal.

## Day view

The headline counts overlapping screens once; each device shows its own total. Details lists simultaneous device time, longest stretches, time after 23:00 and each device's apps and sites. Browser time belongs to its site or the browser app, without counting both.

Use the header arrows or Cmd/Ctrl+Left and Right to change days. Next stops at today. A dashboard showing today follows midnight; a past day stays selected. The comparison needs at least two of the previous four matching weekdays with data. Today compares only up to the current local time.

Click a device label to show only that device, and a browser tile to show its websites. Clicking any other tile pins its card with the day's sessions; clicking again closes it. Breadcrumbs and Escape go back. Tab and arrows move focus; Return and Space activate tiles. Hover shows sessions after 300 ms, with immediate changes between tiles. Items below 0.3% of the day total share an Other tile.

Appearance and reduced motion follow the system. App colours come from installed icons; sites and missing icons use stable colours. No favicons are fetched. Labels appear only when the whole text fits.

## Look-away reminders

Turn on Settings > General > Look-away reminders to dim every screen after continuous screen time. The default is every 20 minutes for 20 seconds. Choose every 20, 30, 45 or 60 minutes and a break of 20 seconds, 1, 2 or 5 minutes. Reminders start off and stay on this device; they never sync. Media playback counts as screen time, including full-screen video. Three minutes away restarts the interval. Skip restarts it too. Lock and sleep dismiss a break; a short pause keeps an interval already counting, and three minutes paused restarts it. A break that comes due during a call or a screen share, or while breaks are paused from the menu, waits until a minute after it ends; a call or share that starts during a break hides it. An app on the microphone, a running camera and any screen capture count. On X11, apps capture the screen without PipeWire, so only the microphone and camera hold breaks there.

| Platform | Escape | Fade | Display coverage |
|---|---|---|---|
| macOS | Yes | Yes | All Spaces, including full-screen apps |
| KDE, Sway, Hyprland with layer-shell | Layer-shell v4 or later | No | Sway and Hyprland bars may stay undimmed |
| GNOME Wayland | No, use Skip | No | Requires XWayland for clickable overlays |
| X11 | No, use Skip | No | Full display |

On macOS, each break remaps overlays to the currently connected displays, primary first. The startup pool reserves six overlays for a laptop plus five external displays, or the startup display count if larger. Unused overlays stay hidden without GPU surfaces. Displays beyond that pool remain uncovered and produce a log message. On Linux, only displays connected at launch are covered; restart Dwell after adding a monitor. Linux sends a desktop notification if the overlay cannot appear. Demo and headless runs do not start reminders.

## Hidden sites

Settings > Hidden Sites accepts a domain or web address. Dwell records time for that browser without the site's name, including its subdomains. Adding one removes existing names on all synced devices and deletes matching site goals. A site's card also offers Never Record This Site. Removing a filter only lets new time record the name again. The filter list is stored locally as plain text and syncs encrypted.

## Data and permissions

`DWELL_DB` selects another database on both platforms, including release builds. Without it, macOS uses `~/Library/Application Support/Dwell/dwell.db`; Linux uses `$XDG_DATA_HOME/dwell/dwell.db`, with `~/.local/share` as the fallback. The default data folder is created and reset to mode `0700` on startup. Failure to make it private is a startup error. An override leaves its parent folder alone. The core keeps database files and sidecars at `0600` because they contain the sync code.

`apps/desktop/macos/bundle.sh --dev` builds `macos/build/dev/Dwell.app` with bundle id `dev.cravenceiling.Dwell.dev` and the separate `Dwell Dev` data folder. `--demo` is a runtime flag; `DWELL_DEMO` is no longer used.

macOS reads the front app through `NSWorkspace`, idle time through `CGEventSource`, media assertions through IOKit and the front window number through `CGWindowListCopyWindowInfo`. These need no Accessibility access. AppleScript reads the front browser window's private flag, id and active tab URL. Automation permission is requested once per scripted browser. Window and page titles are never read by these scripts. The core immediately reduces a URL to its domain and never stores or syncs a full address.

Chrome, Brave, Helium, Edge, Vivaldi and Opera use the front window's incognito flag. Arc uses its private flag. Chrome was tested live; Arc and the other forks still need live checks. Safari cannot identify private windows, so Safari sites stay off by default. Enabling Record Safari sites in Settings > General also records sites in private Safari windows. Firefox uses the [extension](../../extension/README.md), which reports no page for private windows. Other unscripted browsers use the extension or record app time without a site.

The extension listener binds only `127.0.0.1:7853`. It receives origins, never paths or titles. A private or non-web tab sends no page and ends the prior site's time. Another local program can send reports too; see [Privacy](../../docs/PRIVACY.md).

## Linux sessions

The system tray uses StatusNotifierItem and dbusmenu, with `ItemIsMenu` set so a left click opens the Today menu. The menu reloads today's data before it opens. It appears in Waybar's `tray` module on Omarchy and other Hyprland setups, and in KDE Plasma's system tray. GNOME needs the AppIndicator extension, which Ubuntu ships. The symbolic hourglass follows Waybar's foreground colour. App rows use desktop-entry theme icons or PNG files when available.

Without a tray host, Dwell logs a line each time the host goes away and keeps tracking. The icon registers when a host starts or restarts, including Waybar. Use `dwell --dashboard` to open a background instance without a tray host. The app writes its embedded icon on every start to `$XDG_RUNTIME_DIR/dwell/icons/dwell-symbolic.svg` and to `hicolor/scalable/apps/` below that folder. GTK hosts such as Waybar before 0.16 find only the first; KDE and newer Waybar look in `hicolor` first. Without `XDG_RUNTIME_DIR`, it uses an `icons` folder beside the database.

| Session | App in front | Idle source |
|---|---|---|
| X11 | `_NET_ACTIVE_WINDOW`, `WM_CLASS`, or process name | XScreenSaver |
| Sway | `swaymsg -t get_tree` | `ext-idle-notify-v1`, else ScreenSaver D-Bus |
| Hyprland | `hyprctl activewindow -j` | Same as Sway |
| GNOME Wayland | Installed GNOME Shell extension, app id only | Mutter IdleMonitor |
| KDE Wayland | Installed KWin script | ScreenSaver D-Bus |

Sway and Hyprland replies include window titles. The collector parses them in memory, takes the app id and drops the rest. No title reaches the core.

After 180 seconds without input, away time starts at the last input. Idle inhibitors or media in the focused app keep the user present. Checks run every 5 seconds on a worker, with a 2-second deadline per round. A positive check lasts 30 seconds; failed or missing checks do not renew it. Music in another app does not count. Sleep and lock close the open span. Without an idle source, time away from the keyboard counts as focused-app time and the app logs a warning. `DWELL_AWAY_AFTER_SECS` shortens the threshold for tests; `DWELL_COLLECTOR` selects `x11`, `sway`, `hyprland`, `gnome` or `kde`.

The systemd user service needs `DISPLAY` or `WAYLAND_DISPLAY` in the user manager environment and `graphical-session.target`. GNOME and KDE provide these. Sway needs configuration to run autostart entries. Hyprland runs them only under uwsm, which Omarchy uses. Without uwsm, add `exec-once = dwell --background` to `hyprland.conf`. A compositor startup line is often simpler:

```text
# Sway
exec ~/.local/bin/dwell --background
# Hyprland
exec-once = ~/.local/bin/dwell --background
```

For a Sway systemd setup, import the compositor environment with `exec systemctl --user import-environment WAYLAND_DISPLAY SWAYSOCK XDG_CURRENT_DESKTOP` and configure the graphical session target as described by the compositor.

The GNOME helper answers only Dwell's focus-bus owner. KWin reports are accepted only from KWin's connection. Unsandboxed programs running as the same user can read the database or load KWin scripts; these checks do not isolate them. Sway and Hyprland command timeouts stop their process group, but wrappers that create another session can leave child processes running. Presence sampling can miss a few seconds around media changes. Wayland idle watches the first seat, so input on another seat may count as away.

Real GNOME, KDE and Hyprland sessions remain manual checks. Tests use GNOME and KWin stand-ins and a recorded Hyprland reply. See [Testing](../../docs/TESTING.md).

## Signing

An existing "Spent Day Dev" certificate is no longer used; run `apps/desktop/macos/make-dev-cert.sh` again to create "Dwell Dev".

`bundle.sh` uses `DWELL_SIGN_IDENTITY`, otherwise a valid local `Dwell Dev` identity, otherwise ad-hoc signing. The bundle uses the hardened runtime with the Apple-events entitlement. Stable identity, bundle id and executable name preserve Automation grants across updates; ad-hoc rebuilds ask again.

`make-dev-cert.sh` creates and trusts a self-signed identity and lets `/usr/bin/codesign` use its key without a password prompt. Any program running as the same user can then sign with that identity and reuse its Automation grants. Use it only on a Mac that is not shared. Remove it with `security delete-identity -c "Dwell Dev" -t`; Keychain Access labels its key "Imported Private Key". An Apple Development identity offers a prompt per signing operation only if its key's access controls require one; Always Allow removes that distinction.

## Releases

Run `scripts/make-release-cert.sh` once. It writes a ten-year `Dwell Release` identity to `~/.dwell-release/macos/` and never replaces an existing one, because every release must keep the same identity. Keep that folder in a private backup.

To release, bump the version in `Info.plist`, `apps/desktop/Cargo.toml` and `packaging/arch/PKGBUILD`, commit, then tag and push:

```sh
git tag -a v0.2.0 -m "Dwell 0.2.0" && git push origin v0.2.0
apps/desktop/macos/release.sh v0.2.0
```

`release.sh` builds the Apple Silicon DMG from the pushed tag on this Mac, signs it with `Dwell Release` and adds it to the GitHub release. While it signs it trusts the certificate for code signing, which asks for your login password, and it removes the trust and its temporary keychain afterwards. The tag also starts the Release workflow, which adds the Linux packages and the Android APK. Both sides merge their checksums into `SHA256SUMS`, so the order doesn't matter.

The app is not notarized. After every download, including updates, allow the blocked launch in System Settings > Privacy & Security > Open Anyway. Check a downloaded DMG's mounted app with:

```sh
codesign --verify --strict '/Volumes/Dwell/Dwell.app'
codesign -dv --verbose=2 '/Volumes/Dwell/Dwell.app' 2>&1 | grep Authority
```

Verification must pass and the authority must be `Dwell Release`.

## Checks and screenshots

The app icon is an orange grid-built "d" with a cyan full stop on near-black. On macOS, run `scripts/make-icons.sh` from the repository root to regenerate the macOS, Linux and extension assets from `apps/desktop/icon/dwell.svg`; install the renderer with `brew install librsvg`. The script does not touch Android: `ic_launcher_foreground.xml` and `ic_launcher_monochrome.xml` repeat the master's paths inside the adaptive icon's 66dp safe zone, so update them by hand when the master changes.

From the repository root:

```sh
(cd apps/desktop && cargo fmt --check && cargo clippy --locked --all-targets -- -D warnings && cargo test --locked && cargo build --locked)
apps/desktop/macos/test.sh
apps/desktop/macos/verify.sh
apps/desktop/linux/verify.sh
apps/desktop/snapshot.sh            # current OS
apps/desktop/snapshot.sh --linux    # Linux in Docker
```

Snapshots render every dashboard, settings, panel and fatal scene offscreen into `screenshots/macos/` or `screenshots/linux/`, plus light and 720x560 day views. Headless tooling always uses the demo store, even without `--demo`, and never opens the user's database. See [Testing](../../docs/TESTING.md) for commands and manual gaps.

## Local network sync

In Settings, choose Create Sync Code or Join and paste a code or `dwell://join?v=1&code=<code>` link from another device. Show QR Code lets a phone join by scanning. The Devices list shows nearby devices and when others were last seen.

Devices sharing a sync code discover each other on the home LAN without a relay URL. The desktop hosts and connects while Dwell is running, including when its windows are closed. Expand Relay server (optional) to sync across networks through your own relay. Clear its address to use LAN only. The last sync shows LAN and relay status separately; sent and received counts include both.

On macOS, allow the Local Network prompt so other devices can find and connect to Dwell. If it was denied, enable Dwell under System Settings > Privacy & Security > Local Network. The app declares `_dwell-sync._tcp` in `NSBonjourServices` and explains the use in `NSLocalNetworkUsageDescription`.

On Linux, allow multicast UDP 5353 for discovery and TCP 7854 for incoming sync on the home LAN. If 7854 is busy, Dwell advertises an OS-assigned port, which must also be reachable. Wi-Fi client isolation can prevent devices from connecting. Discovery excludes VPN and tunnel interfaces. Authenticated peer addresses are cached locally for retry when multicast is blocked.
