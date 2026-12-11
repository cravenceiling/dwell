#!/bin/sh
remove_old_install() {
    if [ -e "$1/bin/spentday" ] || [ -L "$1/bin/spentday" ]; then
        rm -rf "$3/gnome-shell/extensions/spentday@spent.day"
        rm -rf "$3/kwin/scripts/spentday-focus"
        rm -f "$1/bin/spentday" "$2/applications/day.spent.SpentDay.desktop"
        if [ -d "$2/icons/hicolor" ]; then
            find "$2/icons/hicolor" \( -type f -o -type l \) \( -name 'day.spent.SpentDay*' -o -name 'spentday-symbolic*' \) -exec rm -f {} +
        fi
    fi
}

main() {
set -eu

fail() { printf '%s\n' "$*" >&2; exit 1; }
case "$(uname -s) $(uname -m)" in
    'Linux x86_64') ;;
    *) fail 'Dwell supports Linux x86_64 only.' ;;
esac
[ "$(id -u)" -ne 0 ] || fail 'Run this installer as your desktop user, not root.'
for tool in curl sha256sum; do
    command -v "$tool" >/dev/null 2>&1 || fail "Install $tool, then run this installer again."
done
ID='' ID_LIKE=''
# shellcheck source=/dev/null
if [ -r /etc/os-release ]; then . /etc/os-release; fi
family=" $ID $ID_LIKE "
format=AppImage
if [ "${DWELL_INSTALL:-}" != appimage ]; then
    case "$family" in
        *' arch '*) format=pkg.tar.zst ;;
        *' debian '*|*' ubuntu '*)
            glibc=$(getconf GNU_LIBC_VERSION 2>/dev/null | awk '{print $2}')
            if printf '%s\n' "$glibc" | awk -F. '{exit !($1 > 2 || ($1 == 2 && $2 >= 39))}'; then
                format=deb
            fi ;;
    esac
fi
if [ "$format" != AppImage ]; then
    sudo_failed=
    if ! command -v sudo >/dev/null 2>&1; then
        sudo_failed='sudo is unavailable'
    elif ! sudo -v </dev/null; then
        sudo_failed='sudo authorization failed'
    fi
    if [ -n "$sudo_failed" ]; then
        # An AppImage beside the package would shadow it in PATH and the app launcher.
        [ ! -e /usr/bin/dwell ] && [ ! -e /usr/bin/spentday ] || fail "$sudo_failed, and updating the installed Dwell package needs it."
        echo "$sudo_failed; installing the AppImage for the current user."
        format=AppImage
    fi
fi
bin=/usr/bin/dwell
if [ "$format" = AppImage ]; then bin="$HOME/.local/bin/dwell"; fi
was_installed=false
if [ -e /usr/bin/dwell ] || [ -e "$HOME/.local/bin/dwell" ] \
    || [ -e /usr/bin/spentday ] || [ -e "$HOME/.local/bin/spentday" ]; then was_installed=true; fi
tmp=$(mktemp -d)
chmod 755 "$tmp"
trap 'rm -rf "$tmp"' 0
trap 'exit 1' HUP INT TERM
# DWELL_RELEASE_URL points to an asset directory for local release tests.
base=${DWELL_RELEASE_URL:-}
tag=${DWELL_VERSION:-}
if [ -z "$base" ]; then
    releases=https://github.com/cravenceiling/dwell/releases
    if [ -n "$tag" ]; then
        tag=v${tag#v}
    else
        curl -fsS -D "$tmp/headers" -o /dev/null "$releases/latest" </dev/null \
            || fail 'No published release found.'
        tag=$(tr -d '\r' < "$tmp/headers" | sed -n 's|^[Ll][Oo][Cc][Aa][Tt][Ii][Oo][Nn]: https://github.com/cravenceiling/dwell/releases/tag/\([^ /]*\)$|\1|p')
        [ -n "$tag" ] || fail 'Could not resolve the latest release.'
    fi
    base="$releases/download/$tag"
fi
base=${base%/}
fetch() {
    status=$(curl -sSL -w '%{http_code}' "$base/$1" -o "$2" </dev/null) || fail "Could not download $1."
    case "$status" in
        200) ;;
        404) fail "No release ${tag:-at $base} found, or it has no $1 download." ;;
        *) fail "Could not download $1 (HTTP $status)." ;;
    esac
}
fetch SHA256SUMS "$tmp/SHA256SUMS"
download() {
    name=$1
    fetch "$name" "$tmp/$name"
    checksum=$(awk -v name="$name" '$2 == name { print; found=1 } END { if (!found) exit 1 }' "$tmp/SHA256SUMS") \
        || fail "No release checksum for $name."
    printf '%s\n' "$checksum" | (cd "$tmp" && sha256sum -c -) || fail "Checksum failed for $name."
}
asset=$(awk '{print $2}' "$tmp/SHA256SUMS" | grep -E "\.$format\$" | head -n 1)
[ -n "$asset" ] || fail "This release has no $format download."
download "$asset"
driver=
has_icd=false
for icd in /usr/share/vulkan/icd.d/*.json /etc/vulkan/icd.d/*.json /usr/local/share/vulkan/icd.d/*.json; do
    if [ -f "$icd" ]; then has_icd=true; break; fi
done
if [ "$has_icd" = false ]; then
    case "$family" in
        *' arch '*)
            # DWELL_DRM_ROOT allows hybrid-GPU release tests without host GPU passthrough.
            for vendor in "${DWELL_DRM_ROOT:-/sys/class/drm}"/card*/device/vendor; do
                [ -r "$vendor" ] || continue
                case "$(cat "$vendor")" in
                    0x8086) package=vulkan-intel ;;
                    0x1002) package=vulkan-radeon ;;
                    0x10de) package=vulkan-nouveau ;;
                    *) continue ;;
                esac
                case " $driver " in
                    *" $package "*) ;;
                    *) driver="${driver:+$driver }$package" ;;
                esac
            done
            case "$driver" in
                '') driver=vulkan-swrast ;;
                vulkan-nouveau) driver="$driver vulkan-swrast" ;;
            esac
            driver_cmd="sudo pacman -S $driver" ;;
        *' debian '*|*' ubuntu '*)
            driver=mesa-vulkan-drivers
            driver_cmd="sudo apt-get install $driver" ;;
        *' fedora '*) driver_cmd='sudo dnf install mesa-vulkan-drivers' ;;
        *) driver_cmd="your GPU's Vulkan driver" ;;
    esac
    echo 'No Vulkan driver found. Dwell tracks without one, but needs one to open its window.'
    answer=n
    if [ -n "$driver" ] && [ "$format" != AppImage ]; then
        if [ "${DWELL_INSTALL_DRIVER:-}" = 1 ]; then
            answer=y
        elif (: </dev/tty) 2>/dev/null; then
            # curl | sh feeds this script on stdin, so the answer has to come from the terminal.
            printf 'Install %s now? [Y/n] ' "$driver" >/dev/tty
            read -r answer </dev/tty || answer=n
            answer=${answer:-y}
        fi
    fi
    case "$answer" in
        [Yy]*) ;;
        *) driver=
           echo "Install it later with: $driver_cmd" ;;
    esac
fi
case "$format" in
    pkg.tar.zst)
        if [ -n "$driver" ]; then
            # pacman -U accepts files only; keep drivers separate so they remain dependencies.
            mkdir "$tmp/drivers"
            # shellcheck disable=SC2086
            sudo pacman -Sw --noconfirm --cachedir "$tmp/drivers" $driver </dev/null
            sudo pacman -U --asdeps --needed --noconfirm "$tmp/drivers"/*.pkg.tar.zst </dev/null
        fi
        sudo pacman -U --needed --noconfirm "$tmp/$asset" </dev/null ;;
    deb)
        sudo apt-get update </dev/null \
            || echo 'apt-get update failed; continuing with cached package lists.'
        # The package and libvulkan1 recommend a Vulkan driver; only the answer above may add one.
        if [ -n "$driver" ]; then
            sudo apt-get install -y --no-install-recommends "$tmp/$asset" "$driver" </dev/null
        else
            sudo apt-get install -y --no-install-recommends "$tmp/$asset" </dev/null
        fi ;;
    AppImage)
        case "$bin" in
            *[%\$\"\'\\\`]*|*[[:cntrl:]]*) fail 'The install path cannot contain %, $, quotes, backslashes, backticks or control characters.' ;;
        esac
        data=${XDG_DATA_HOME:-$HOME/.local/share}
        mkdir -p "$HOME/.local/bin" "$data/applications" "$data/icons/hicolor/scalable/apps"
        download dev.cravenceiling.Dwell.svg
        install -m755 "$tmp/$asset" "$bin"
        install -m644 "$tmp/dev.cravenceiling.Dwell.svg" "$data/icons/hicolor/scalable/apps/dev.cravenceiling.Dwell.svg"
        cat > "$data/applications/dev.cravenceiling.Dwell.desktop" <<DESKTOP
[Desktop Entry]
Type=Application
Name=Dwell
Comment=Screen time across your devices
Exec="$bin"
Icon=dev.cravenceiling.Dwell
Terminal=false
Categories=Utility;
StartupWMClass=dev.cravenceiling.Dwell
DESKTOP
        remove_old_install "$HOME/.local" "$data" "$data"
        case ":$PATH:" in
            *":$HOME/.local/bin:"*) ;;
            *) echo 'Add ~/.local/bin to PATH to open the dashboard with dwell.' ;;
        esac ;;
esac
desktop=$(printf '%s' "${XDG_CURRENT_DESKTOP:-}:${XDG_SESSION_DESKTOP:-}" | tr '[:upper:]' '[:lower:]')
if [ "$was_installed" = false ] && [ "${DWELL_NO_AUTOSTART:-}" != 1 ]; then
    manual=false
    case "$desktop" in
        *hyprland*|*sway*|*i3*)
            # uwsm starts this target to run XDG entries; compositor-only sessions do not.
            if ! systemctl --user is-active --quiet xdg-desktop-autostart.target </dev/null 2>/dev/null; then
                manual=true
            fi ;;
    esac
    if [ "$manual" = true ]; then
        case "$desktop" in
            *hyprland*) printf "To start at login, add to ~/.config/hypr/autostart.conf or hyprland.conf: exec-once = '%s' --background\n" "$bin" ;;
            *sway*) printf "To start at login, add to ~/.config/sway/config: exec '%s' --background\n" "$bin" ;;
            *i3*) printf "To start at login, add to ~/.config/i3/config: exec '%s' --background\n" "$bin" ;;
        esac
    else
        "$bin" --enable-autostart </dev/null || fail 'Launch at login could not be enabled. Open Settings > Launch at login after fixing the error above.'
    fi
fi
case "$desktop" in
    *gnome*|*kde*)
        if [ "$format" = AppImage ]; then
            if ! "$bin" --install-helpers </dev/null; then
                echo 'Desktop helpers could not be installed. Follow the message above, then rerun dwell --install-helpers.'
            fi
        else
            case "$desktop" in
                *gnome*)
                    gnome-extensions enable dwell@cravenceiling.dev </dev/null >/dev/null 2>&1 \
                        || echo 'Log out and back in, then run: gnome-extensions enable dwell@cravenceiling.dev' ;;
                *kde*)
                    kwriteconfig6 --file kwinrc --group Plugins --key dwell-focusEnabled true </dev/null >/dev/null 2>&1 \
                        || echo 'Could not enable the KWin script. Run: kwriteconfig6 --file kwinrc --group Plugins --key dwell-focusEnabled true'
                    qdbus6 org.kde.KWin /Scripting org.kde.kwin.Scripting.unloadScript dwell-focus </dev/null >/dev/null 2>&1 \
                        || echo 'Could not unload the previous KWin script. Log out and back in to reload it.'
                    qdbus6 org.kde.KWin /Scripting org.kde.kwin.Scripting.start </dev/null >/dev/null 2>&1 \
                        || echo 'Log out and back in to start the KWin script.' ;;
            esac
        fi ;;
esac
dbus_call() {
    if command -v busctl >/dev/null 2>&1; then
        busctl --user call org.freedesktop.DBus /org/freedesktop/DBus org.freedesktop.DBus "$1" s "$2" </dev/null
    else
        gdbus call --session --dest org.freedesktop.DBus --object-path /org/freedesktop/DBus \
            --method "org.freedesktop.DBus.$1" "$2" </dev/null
    fi
}
running() {
    dbus_call NameHasOwner "${1:-dev.cravenceiling.Dwell}" 2>/dev/null | grep -q 'true'
}
if running day.spent.SpentDay; then
    pid=$(dbus_call GetConnectionUnixProcessID day.spent.SpentDay | sed -n 's/^u \([0-9][0-9]*\)$/\1/p; s/^(uint32 \([0-9][0-9]*\),)$/\1/p')
    [ -n "$pid" ] || fail 'Could not find the running Spent Day process. Quit it from your desktop session.'
    kill -TERM "$pid" 2>/dev/null || true
    attempts=0
    while kill -0 "$pid" 2>/dev/null; do
        [ "$attempts" -lt 10 ] || fail 'Spent Day is still stopping. Quit it from your desktop session.'
        sleep 0.5
        attempts=$((attempts + 1))
    done
fi
if [ -n "${SSH_CONNECTION:-}" ]; then
    if running; then
        echo 'Restart Dwell from your desktop session to use the new version.'
    else
        echo 'Open Dwell from your desktop session.'
    fi
elif [ -n "${DISPLAY:-}${WAYLAND_DISPLAY:-}" ] && [ -n "${DBUS_SESSION_BUS_ADDRESS:-}" ]; then
    if systemctl --user is-active --quiet dwell.service </dev/null 2>/dev/null; then
        systemctl --user daemon-reload </dev/null || true
        unit_bin=$(systemctl --user show -p ExecStart --value dwell.service </dev/null | sed -n 's/.*path=\(.*\) ; argv\[\].*/\1/p')
        if [ "$unit_bin" != "$bin" ]; then
            echo "dwell.service runs $unit_bin, not $bin. Update its ExecStart, then run: systemctl --user restart dwell"
        else
            systemctl --user restart dwell.service </dev/null \
                || echo 'Could not restart dwell.service. Run: systemctl --user restart dwell'
        fi
    elif dbus_call NameHasOwner dev.cravenceiling.Dwell >/dev/null 2>&1; then
        if running; then
            pid=$(dbus_call GetConnectionUnixProcessID dev.cravenceiling.Dwell | sed -n 's/^u \([0-9][0-9]*\)$/\1/p; s/^(uint32 \([0-9][0-9]*\),)$/\1/p')
            [ -n "$pid" ] || fail 'Could not find the running Dwell process. Restart it from your desktop session.'
            kill -TERM "$pid" 2>/dev/null || true
            attempts=0
            while running; do
                [ "$attempts" -lt 15 ] || fail 'Dwell is still stopping. Restart it from your desktop session.'
                sleep 1
                attempts=$((attempts + 1))
            done
        fi
        nohup "$bin" --background </dev/null >/dev/null 2>&1 &
    else
        echo 'Could not query the desktop session bus. Open Dwell from your desktop session.'
    fi
else
    echo 'No desktop session found. Open Dwell after logging in.'
fi
echo 'Installed Dwell. Open the dashboard with dwell or the app launcher.'
}
main "$@"
