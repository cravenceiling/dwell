#!/usr/bin/env bash
# Copies the built app to /Applications, replacing any running copy.
set -euo pipefail

legacy_login_enabled() {
  awk '
    function finish() { if (entry && bundle == "day.spent.SpentDay" && enabled) found = 1 }
    /^[[:space:]]*#[0-9]+:/ { finish(); entry = 1; bundle = ""; enabled = 0 }
    /^[[:space:]]*Bundle Identifier:/ { sub(/^[[:space:]]*Bundle Identifier:[[:space:]]*/, ""); sub(/[[:space:]]*$/, ""); bundle = $0 }
    /^[[:space:]]*Disposition:/ { enabled = ($0 ~ /[[(,[:space:]]enabled[],)[:space:]]/) }
    END { finish(); exit !found }
  '
}

here="$(cd "$(dirname "$0")" && pwd)"
app="$here/build/Dwell.app"
dest="/Applications/Dwell.app"

if [ ! -d "$app" ]; then
  echo "No build found. Run apps/desktop/macos/bundle.sh first." >&2
  exit 1
fi
if [ ! -x "$app/Contents/MacOS/Dwell" ]; then
  echo "$app has no executable. Run apps/desktop/macos/bundle.sh again." >&2
  exit 1
fi
if ! codesign --verify --strict "$app"; then
  echo "$app fails signature verification. Run apps/desktop/macos/bundle.sh again." >&2
  exit 1
fi
if codesign -dv "$app" 2>&1 | grep -q "Signature=adhoc"; then
  echo "warning: this build is signed ad hoc, so permissions reset on every reinstall. See make-dev-cert.sh." >&2
fi

# Copied and checked beside the installed app first, so a failed copy leaves it in place.
staged="$(mktemp -d /Applications/.Dwell.XXXXXX)"
trap 'rm -rf "$staged"' EXIT
ditto "$app" "$staged/Dwell.app"
codesign --verify --strict "$staged/Dwell.app"

if pgrep -xq Dwell; then
  osascript -e 'tell application id "dev.cravenceiling.Dwell" to quit' || true
  for _ in 1 2 3 4 5 6 7 8 9 10; do pgrep -xq Dwell || break; sleep 0.5; done
fi

legacy_autostart=false
if [ -d "/Applications/Spent Day.app" ]; then
  if btm=$(sfltool dumpbtm 2>/dev/null); then
    if printf '%s\n' "$btm" | legacy_login_enabled; then legacy_autostart=true; fi
    echo "Read the old login item; preserving its enabled setting."
  else
    legacy_autostart=true
    echo "Could not read the old login item; using first-install launch-at-login defaults."
  fi
  osascript -e 'tell application id "day.spent.SpentDay" to quit' || true
  for _ in 1 2 3 4 5 6 7 8 9 10; do pgrep -xq SpentDay || break; sleep 0.5; done
  if pgrep -xq SpentDay; then
    echo "Quit Spent Day, then run this installer again." >&2
    exit 1
  fi
fi

was_installed=false
if [ -d "$dest" ] || [ -d "/Applications/Spent Day.app" ]; then was_installed=true; fi
"$here/publish.sh" "$staged/Dwell.app" "$dest"
if [ -d "/Applications/Spent Day.app" ]; then
  rm -rf "/Applications/Spent Day.app"
fi
echo "Installed $dest"
# Preserve the old login choice during an upgrade; a Dwell reinstall keeps its current choice.
if { [ "$was_installed" = false ] || [ "$legacy_autostart" = true ]; } && [ "${DWELL_NO_AUTOSTART:-}" != 1 ]; then
  "$dest/Contents/MacOS/Dwell" --enable-autostart \
    || echo "Launch at login could not be enabled. Turn it on in Settings > Launch at login." >&2
fi
open "$dest"
