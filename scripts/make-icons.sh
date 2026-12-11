#!/usr/bin/env bash
set -euo pipefail

repo="$(cd "$(dirname "$0")/.." && pwd)"
for tool in rsvg-convert iconutil; do
  if ! command -v "$tool" >/dev/null 2>&1; then
    case "$tool" in
      rsvg-convert) echo 'Missing rsvg-convert. Install it with: brew install librsvg' >&2 ;;
      iconutil) echo 'Missing iconutil. Run this script on macOS with Apple Command Line Tools: xcode-select --install' >&2 ;;
    esac
    exit 1
  fi
done

work="$(mktemp -d "${TMPDIR:-/tmp}/dwell-icons.XXXXXX")"
trap 'rm -rf "$work"' EXIT
master="$repo/apps/desktop/icon/dwell.svg"
# The artwork is the master minus its <svg> wrapper, so the wrapper must be the first and last line.
if [[ "$(head -n 1 "$master")" != '<svg '* || "$(tail -n 1 "$master")" != '</svg>' ]]; then
  echo "$master must start with an <svg ...> line and end with a </svg> line." >&2
  exit 1
fi
artwork="$(sed '1d;$d' "$master")"

# Keep the full artwork inside Apple's 824 px icon face on a transparent canvas.
cat > "$work/macos.svg" <<EOF
<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1024 1024">
  <defs>
    <clipPath id="face"><rect x="100" y="100" width="824" height="824" rx="185"/></clipPath>
  </defs>
  <g clip-path="url(#face)">
    <g transform="translate(100 100) scale(.8046875)">
$artwork
    </g>
  </g>
</svg>
EOF
mkdir -p "$work/AppIcon.iconset"
for size in 16 32 128 256 512; do
  rsvg-convert -w "$size" -h "$size" "$work/macos.svg" \
    -o "$work/AppIcon.iconset/icon_${size}x${size}.png"
  rsvg-convert -w "$((size * 2))" -h "$((size * 2))" "$work/macos.svg" \
    -o "$work/AppIcon.iconset/icon_${size}x${size}@2x.png"
done
iconutil -c icns "$work/AppIcon.iconset" -o "$repo/apps/desktop/macos/AppIcon.icns"

cat > "$repo/apps/desktop/linux/data/icons/dev.cravenceiling.Dwell.svg" <<EOF
<svg xmlns="http://www.w3.org/2000/svg" width="128" height="128" viewBox="0 0 128 128">
  <defs>
    <clipPath id="face"><rect x="8" y="8" width="112" height="112" rx="24"/></clipPath>
  </defs>
  <g clip-path="url(#face)">
    <g transform="translate(8 8) scale(.109375)">
$artwork
    </g>
  </g>
</svg>
EOF

# A 64-unit radius rounds only the outer corners and keeps the 16 px mark on its grid.
cat > "$work/extension.svg" <<EOF
<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1024 1024">
  <defs>
    <clipPath id="face"><rect width="1024" height="1024" rx="64"/></clipPath>
  </defs>
  <g clip-path="url(#face)">
$artwork
  </g>
</svg>
EOF
for size in 16 32 48 128; do
  rsvg-convert -w "$size" -h "$size" "$work/extension.svg" -o "$repo/extension/icons/$size.png"
done

# The menu bar image is a template: macOS uses only its alpha. The mark sits on a 64-unit grid,
# so 30 px (15 pt at 2x) puts every edge on a whole pixel.
glyph() {
  grep -v '<rect width="1024" height="1024"' "$master" \
    | sed "s/viewBox=\"0 0 1024 1024\"/width=\"16\" height=\"16\" viewBox=\"192 192 640 640\"/; s/fill=\"#[0-9a-fA-F]*\"/fill=\"$1\"/g"
}
glyph '#000' > "$work/menubar.svg"
rsvg-convert -w 30 -h 30 "$work/menubar.svg" -o "$repo/apps/desktop/macos/MenuBarIcon.png"
# Linux tray hosts recolor -symbolic icons drawn in GTK's #bebebe to match the panel.
glyph '#bebebe' > "$repo/apps/desktop/linux/data/icons/dwell-symbolic.svg"

echo 'Generated the macOS, Linux and extension icons from apps/desktop/icon/dwell.svg.'
