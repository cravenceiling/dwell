#!/usr/bin/env bash
# upload-release.sh <tag> <file>...: adds files to the GitHub release for <tag>, creating the
# release if it doesn't exist yet, and merges their checksums into its SHA256SUMS. CI adds the
# Linux and Android files and a Mac adds the DMG, in either order, so each side merges its own.
set -euo pipefail

[ "$#" -ge 2 ] || { echo "usage: upload-release.sh <tag> <file>..." >&2; exit 2; }
tag="$1"
shift

work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
sums="$work/SHA256SUMS"

gh release view "$tag" >/dev/null 2>&1 \
  || gh release create "$tag" --verify-tag --title "$tag" --generate-notes
# Only a missing SHA256SUMS starts an empty list. A failed download must not drop the other side's sums.
if gh release view "$tag" --json assets -q '.assets[].name' | grep -qx SHA256SUMS; then
  gh release download "$tag" --pattern SHA256SUMS --dir "$work"
else
  : > "$sums"
fi
for file in "$@"; do
  name="$(basename "$file")"
  awk -v name="$name" '$2 != name' "$sums" > "$work/kept"
  mv "$work/kept" "$sums"
  (cd "$(dirname "$file")" && shasum -a 256 "$name") >> "$sums"
done
sort -k2 -o "$sums" "$sums"
gh release upload "$tag" "$@" "$sums" --clobber
echo "Uploaded to $tag: $(printf '%s ' "$@" | xargs -n1 basename | xargs)"
