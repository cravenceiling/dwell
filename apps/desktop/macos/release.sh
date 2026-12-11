#!/usr/bin/env bash
# release.sh v<version>: builds the Apple Silicon DMG for a pushed release tag on this Mac,
# signs it with the Dwell Release identity and adds it to the GitHub release. CI adds the
# Linux and Android files to the same release.
set -euo pipefail

[ "$#" -eq 1 ] || { echo "usage: release.sh v<version>" >&2; exit 2; }
tag="$1"
here="$(cd "$(dirname "$0")" && pwd)"
root="$(cd "$here/../../.." && pwd)"
keys="${DWELL_RELEASE_KEYS:-$HOME/.dwell-release/macos}"
fail() { echo "error: $*" >&2; exit 1; }

[ "$(uname -m)" = arm64 ] || fail "the release DMG is built for Apple Silicon, so build it on an Apple Silicon Mac"
for file in signing.p12 password.txt cert.pem; do
  [ -f "$keys/$file" ] || fail "$keys/$file is missing. Run scripts/make-release-cert.sh once, or set DWELL_RELEASE_KEYS."
done
# Fetching the tag from origin proves it was pushed, so the release builds exactly what was tagged.
git -C "$root" fetch --quiet origin "refs/tags/$tag:refs/tags/$tag" \
  || fail "tag $tag isn't on origin. Push it first: git push origin $tag"

work=""
keychain=""
keychains=()
trusted=""
cleanup() {
  if [ -n "$trusted" ]; then
    security remove-trusted-cert "$keys/cert.pem" \
      || echo "warning: remove the trust by hand: security remove-trusted-cert $keys/cert.pem" >&2
  fi
  [ "${#keychains[@]}" -eq 0 ] || security list-keychains -d user -s "${keychains[@]}"
  [ -z "$keychain" ] || security delete-keychain "$keychain" 2>/dev/null || true
  [ -z "$work" ] || rm -rf "$work"
}
trap cleanup EXIT
work="$(mktemp -d)"

src="$work/src"
mkdir "$src"
git -C "$root" archive "$tag" | tar -x -C "$src"
version="$(plutil -extract CFBundleShortVersionString raw "$src/apps/desktop/macos/Info.plist")"
[ "$tag" = "v$version" ] || fail "tag $tag doesn't match version $version in Info.plist"

# Read before create-keychain, which adds itself to the search list.
while IFS= read -r line; do
  line="${line#"${line%%[![:space:]]*}"}"
  line="${line#\"}"
  keychains+=("${line%\"}")
done < <(security list-keychains -d user)
keychain="$work/release.keychain-db"
password="$(openssl rand -hex 32)"
security create-keychain -p "$password" "$keychain"
security set-keychain-settings -lut 3600 "$keychain"
security unlock-keychain -p "$password" "$keychain"
security import "$keys/signing.p12" -k "$keychain" -P "$(cat "$keys/password.txt")" -T /usr/bin/codesign >/dev/null
security set-key-partition-list -S apple-tool:,apple:,codesign: -s -k "$password" "$keychain" >/dev/null
security list-keychains -d user -s "$keychain" "${keychains[@]}"
# codesign only uses a trusted identity. The trust is for this user and goes again in cleanup.
echo "macOS asks for your login password to trust Dwell Release while it signs."
security add-trusted-cert -r trustRoot -p codeSign -k "$keychain" "$keys/cert.pem"
trusted=1

# Dependencies stay compiled between releases.
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$HOME/Library/Caches/dwell/release-target}"
DWELL_SIGN_IDENTITY="Dwell Release" "$src/apps/desktop/macos/bundle.sh"
app="$src/apps/desktop/macos/build/Dwell.app"
signature="$(codesign -dv --verbose=2 "$app" 2>&1)"
[[ "$signature" == *$'\nAuthority=Dwell Release\n'* ]] || fail "Dwell.app isn't signed by Dwell Release"

stage="$work/dmg"
mkdir "$stage"
ditto "$app" "$stage/Dwell.app"
ln -s /Applications "$stage/Applications"
dmg="$work/Dwell-$version-arm64.dmg"
hdiutil create -quiet -volname Dwell -srcfolder "$stage" -format UDZO "$dmg"

(cd "$root" && scripts/upload-release.sh "$tag" "$dmg")
