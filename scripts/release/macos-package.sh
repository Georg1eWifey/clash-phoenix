#!/usr/bin/env bash
# Sign, notarize and archive the application bundle made by `xtask package`.
#
# usage: macos-package.sh <target-triple>
#
# With APPLE_CERTIFICATE (base64 .p12) set, every Apple credential is required
# and a failed notarization fails the build. Without it the bundle gets an
# ad-hoc signature, which Gatekeeper reports as an unidentified developer.
# Must stay compatible with the Bash 3.2 that ships with macOS.
set -euo pipefail

target="$1"
root="$(cd "$(dirname "$0")/../.." && pwd)"
case "$target" in
  x86_64-apple-darwin) arch=x64 ;;
  aarch64-apple-darwin) arch=aarch64 ;;
  *) echo "Not a macOS target: $target" >&2; exit 1 ;;
esac
target_dir="${CARGO_TARGET_DIR:-$root/target}"
case "$target_dir" in
  /*) ;;
  *) target_dir="$root/$target_dir" ;;
esac
dist="$target_dir/$target/release/dist"
app="$dist/Clash Phoenix.app"
entitlements="$root/desktop/packages/macos/entitlements.plist"
name="Clash.Phoenix_$(bash "$root/scripts/release/version.sh" current)_$arch"
main="$app/Contents/MacOS/$(plutil -extract CFBundleExecutable raw -o - "$app/Contents/Info.plist")"

work="$(mktemp -d)"
keychain="$work/signing.keychain-db"
cleanup() {
  security delete-keychain "$keychain" 2>/dev/null || true
  rm -rf "$work"
}
trap cleanup EXIT

identity=-
if [[ -n "${APPLE_CERTIFICATE:-}" ]]; then
  : "${APPLE_CERTIFICATE_PASSWORD:?}" "${APPLE_SIGNING_IDENTITY:?}"
  : "${APPLE_ID:?}" "${APPLE_PASSWORD:?}" "${APPLE_TEAM_ID:?}"
  identity="$APPLE_SIGNING_IDENTITY"
  password="$(openssl rand -hex 24)"
  printf '%s' "$APPLE_CERTIFICATE" | base64 --decode > "$work/certificate.p12"
  security create-keychain -p "$password" "$keychain"
  security set-keychain-settings -lut 21600 "$keychain"
  security unlock-keychain -p "$password" "$keychain"
  security import "$work/certificate.p12" -k "$keychain" -f pkcs12 \
    -P "$APPLE_CERTIFICATE_PASSWORD" -T /usr/bin/codesign
  security set-key-partition-list -S apple-tool:,apple:,codesign: \
    -s -k "$password" "$keychain" >/dev/null
  # codesign resolves the certificate chain through the search list.
  security list-keychains -d user -s "$keychain" login.keychain-db
else
  echo '::warning::Apple signing is not configured; packages are ad-hoc signed and not notarized.'
fi

sign() {
  if [[ "$identity" == - ]]; then
    codesign --force --sign - "$@"
  else
    codesign --force --sign "$identity" --keychain "$keychain" --options runtime --timestamp "$@"
  fi
}

# Nested code must be signed before the bundle that seals it.
while IFS= read -r -d '' file; do
  [[ "$file" != "$main" ]] || continue
  case "$(file -b "$file")" in
    *Mach-O*)
      case "$file" in
        */Contents/MacOS/*) sign --entitlements "$entitlements" "$file" ;;
        *) sign "$file" ;;
      esac ;;
  esac
done < <(find "$app/Contents" -type f -print0)
sign --entitlements "$entitlements" "$app"
codesign --verify --deep --strict --verbose=2 "$app"

notarize() {
  local artifact="$1" staple_target="$2" report="$work/notarization.json" status
  xcrun notarytool submit "$artifact" "${credentials[@]}" \
    --wait --output-format json > "$report"
  status="$(plutil -extract status raw -o - "$report")"
  if [[ "$status" != Accepted ]]; then
    echo "::error::Notarization finished with status $status."
    xcrun notarytool log "$(plutil -extract id raw -o - "$report")" "${credentials[@]}" || true
    exit 1
  fi
  xcrun stapler staple "$staple_target"
}

if [[ "$identity" != - ]]; then
  credentials=(--apple-id "$APPLE_ID" --password "$APPLE_PASSWORD" --team-id "$APPLE_TEAM_ID")
  ditto -c -k --keepParent "$app" "$work/notarize.zip"
  notarize "$work/notarize.zip" "$app"
fi

mkdir -m 755 "$work/image"
ditto "$app" "$work/image/${app##*/}"
ln -s /Applications "$work/image/Applications"
hdiutil create -ov -format UDZO -volname 'Clash Phoenix' -srcfolder "$work/image" "$dist/$name.dmg"
if [[ "$identity" != - ]]; then
  codesign --force --sign "$identity" --keychain "$keychain" --timestamp "$dist/$name.dmg"
  notarize "$dist/$name.dmg" "$dist/$name.dmg"
fi
# Keep AppleDouble files out of the archive that the updater extracts.
COPYFILE_DISABLE=1 tar -C "$dist" -czf "$dist/$name.app.tar.gz" "${app##*/}"
