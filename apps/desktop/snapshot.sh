#!/usr/bin/env bash
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"

if [ "${1:-}" = --linux ]; then
  [ "$#" -eq 1 ] || { echo 'Usage: snapshot.sh [--linux]' >&2; exit 2; }
  repo="$(cd "$here/../.." && pwd)"
  exec docker run --rm \
    -v "$repo:/src" \
    -v dwell-desktop-target:/target \
    -v dwell-desktop-cargo-registry:/usr/local/cargo/registry \
    -v dwell-desktop-cargo-git:/usr/local/cargo/git \
    -e CARGO_TARGET_DIR=/target/unit6 \
    -w /src/apps/desktop rust:1-trixie bash -c '
      apt-get update -qq &&
      apt-get install -y -qq --no-install-recommends libxkbcommon-dev libwayland-dev pkg-config mesa-vulkan-drivers libvulkan1 &&
      ./snapshot.sh'
fi
[ "$#" -eq 0 ] || { echo 'Usage: snapshot.sh [--linux]' >&2; exit 2; }
case "$(uname -s)" in
  Darwin) os=macos ;;
  Linux) os=linux ;;
  *) echo 'Snapshots support macOS and Linux only.' >&2; exit 1 ;;
esac
cd "$here"
cargo build --locked
dwell="${CARGO_TARGET_DIR:-$here/target}/debug/dwell"
shots="$here/screenshots/$os"
mkdir -p "$shots"
scroll="$(mktemp "${TMPDIR:-/tmp}/dwell-snapshot-scroll.XXXXXX")"
trap 'rm -f "$scroll"' EXIT
cat > "$scroll" <<'JSON'
[{"t":0.2,"type":"wheel","key":"settings-body","dy":-280}]
JSON
for window in dash panel fatal; do
  scenes="$("$dwell" --demo --window "$window" --list-scenes)"
  while IFS= read -r scene; do
    case "$scene" in
      panel) name=menu-demo ;;
      panel-syncing) name=menu-syncing-demo ;;
      panel-no-breaks) name=menu-no-breaks-demo ;;
      settings-*|db-error|track-error) name="$scene-demo" ;;
      *) name="dashboard-$scene-demo" ;;
    esac
    extra=()
    case "$scene" in
      settings-relay|settings-off-invalid) extra=(--script "$scroll" --at 1) ;;
    esac
    "$dwell" --demo --window "$window" --scene "$scene" --theme dark "${extra[@]}" --snap "$shots/$name.png"
  done <<< "$scenes"
done
"$dwell" --demo --scene day --theme light --snap "$shots/dashboard-light-demo.png"
"$dwell" --demo --window panel --scene panel --theme light --snap "$shots/menu-light-demo.png"
"$dwell" --demo --scene day --theme dark --size 720x560 --snap "$shots/dashboard-small-demo.png"

# Look-away snapshots use the opaque Linux ground on both platforms; native blur needs a live overlay.
"$dwell" --demo --window look-away --size 1440x900 --scene dark --theme dark --snap "$shots/look-away-demo.png"
"$dwell" --demo --scene settings-breaks --theme light --snap "$shots/settings-breaks-light-demo.png"

"$dwell" --demo --scene settings-on --theme dark --size 720x560 --snap "$shots/settings-on-small-demo.png"
"$dwell" --demo --scene settings-qr --theme dark --size 720x560 --snap "$shots/settings-qr-small-demo.png"

"$dwell" --demo --scene settings-general-mac --theme dark --size 720x560 --snap "$shots/settings-general-small-demo.png"

for scene in long ten-minutes reduced gnome; do
  "$dwell" --demo --window look-away --size 1440x900 --scene "$scene" --theme dark --snap "$shots/look-away-$scene-demo.png"
done
