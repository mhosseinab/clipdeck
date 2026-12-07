#!/usr/bin/env bash
# Build ClipDeck.app around a release binary and ad-hoc sign it.
# usage: bundle-macos.sh BINARY VERSION OUT_DIR
# The icon is converted (resized only) from the user-supplied assets/icon.png.
set -euo pipefail
bin=$1 version=$2 out=$3
root="$(cd "$(dirname "$0")/../.." && pwd)"
app="$out/ClipDeck.app"
rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
install -m 0755 "$bin" "$app/Contents/MacOS/clipdeck"

short="${version%%-*}"
sed -e "s/@VERSION@/$version/" -e "s/@SHORT_VERSION@/$short/" \
  "$root/packaging/macos/Info.plist.in" > "$app/Contents/Info.plist"
plutil -lint "$app/Contents/Info.plist"

iconset="$(mktemp -d)/ClipDeck.iconset"
mkdir -p "$iconset"
src="$root/crates/clipdeck-app/assets/icon.png"
for s in 16 32 128 256; do
  sips -z "$s" "$s" "$src" --out "$iconset/icon_${s}x${s}.png" >/dev/null
  d=$((s * 2))
  [ "$d" -le 256 ] && sips -z "$d" "$d" "$src" --out "$iconset/icon_${s}x${s}@2x.png" >/dev/null
done
iconutil -c icns "$iconset" -o "$app/Contents/Resources/ClipDeck.icns"

# Ad-hoc signature so the bundle runs on Apple silicon; replaced when a
# Developer ID is available (sign-macos.sh).
codesign --force --sign - --options runtime "$app"
echo "$app"
