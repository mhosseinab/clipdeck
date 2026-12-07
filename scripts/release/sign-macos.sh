#!/usr/bin/env bash
# Developer ID sign, package as .dmg, notarize and staple.
# usage: sign-macos.sh APP OUT_DMG
# Env: MACOS_CERT_P12_BASE64, MACOS_CERT_PASSWORD, MACOS_SIGN_IDENTITY
#      APPLE_API_KEY_P8_BASE64, APPLE_API_KEY_ID, APPLE_API_ISSUER_ID
# Secrets are written only to a temp dir that is removed on exit.
set -euo pipefail
app=$1 dmg=$2
root="$(cd "$(dirname "$0")/../.." && pwd)"
work="$(mktemp -d)"
keychain="$work/signing.keychain-db"
kc_pass="$(uuidgen)"
cleanup() {
  security delete-keychain "$keychain" 2>/dev/null || true
  rm -rf "$work"
}
trap cleanup EXIT

printf '%s' "$MACOS_CERT_P12_BASE64" | base64 --decode > "$work/cert.p12"
security create-keychain -p "$kc_pass" "$keychain"
security set-keychain-settings -lut 3600 "$keychain"
security unlock-keychain -p "$kc_pass" "$keychain"
security import "$work/cert.p12" -k "$keychain" -P "$MACOS_CERT_PASSWORD" -T /usr/bin/codesign
security set-key-partition-list -S apple-tool:,apple: -s -k "$kc_pass" "$keychain" >/dev/null
security list-keychains -d user -s "$keychain" $(security list-keychains -d user | tr -d '"')

codesign --force --timestamp --options runtime \
  --entitlements "$root/packaging/macos/entitlements.plist" \
  --keychain "$keychain" --sign "$MACOS_SIGN_IDENTITY" "$app"
codesign --verify --strict --verbose=2 "$app"

stage="$work/dmg"
mkdir -p "$stage"
cp -R "$app" "$stage/"
ln -s /Applications "$stage/Applications"
hdiutil create -volname ClipDeck -srcfolder "$stage" -fs HFS+ -format UDZO -ov "$dmg"
codesign --force --timestamp --keychain "$keychain" --sign "$MACOS_SIGN_IDENTITY" "$dmg"

printf '%s' "$APPLE_API_KEY_P8_BASE64" | base64 --decode > "$work/key.p8"
xcrun notarytool submit "$dmg" --wait --timeout 30m \
  --key "$work/key.p8" --key-id "$APPLE_API_KEY_ID" --issuer "$APPLE_API_ISSUER_ID"
xcrun stapler staple "$dmg"
xcrun stapler validate "$dmg"
spctl --assess --type open --context context:primary-signature --verbose=2 "$dmg"
