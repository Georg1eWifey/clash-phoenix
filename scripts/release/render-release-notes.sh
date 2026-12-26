#!/usr/bin/env bash
# Render the release body from UPDATE_LOGS and the native package names.
#
# usage: VERSION=... DOWNLOAD_URL=... [MACOS=true|arm64|false|none] render-release-notes.sh > release.txt
#
# MACOS=arm64 links only the Apple Silicon package (used by rolling autobuilds).
# MACOS=false announces the macOS packages for later instead of linking to them.
# MACOS=none says that this release has none.
set -euo pipefail

: "${VERSION:?}" "${DOWNLOAD_URL:?}"
package="$DOWNLOAD_URL/Clash.Phoenix"
macos="Not notarized. If macOS blocks the first launch, allow it in System Settings → Privacy & Security.
- [Apple Silicon](${package}_${VERSION}_aarch64.dmg) | [Intel](${package}_${VERSION}_x64.dmg)"
if [[ "${MACOS:-true}" == arm64 ]]; then
  macos="Not notarized. If macOS blocks the first launch, allow it in System Settings → Privacy & Security.
- [Apple Silicon](${package}_${VERSION}_aarch64.dmg)"
elif [[ "${MACOS:-true}" == false ]]; then
  macos="The macOS packages are still being built and will be added to this release later."
elif [[ "${MACOS:-true}" == none ]]; then
  macos="This release has no macOS packages."
fi

cat <<NOTES
${UPDATE_LOGS:-More new features are now supported. Check for detailed changelog soon.}

## Downloads

### Windows 10 and later
- [x64](${package}_${VERSION}_x64-setup.exe) | [ARM64](${package}_${VERSION}_arm64-setup.exe)

### macOS
$macos

### Linux
The ARMv7 packages only run on Wayland.
#### Debian and Ubuntu: \`sudo apt install ./file.deb\`
- [x64](${package}_${VERSION}_amd64.deb) | [ARM64](${package}_${VERSION}_arm64.deb) | [ARMv7](${package}_${VERSION}_armhf.deb)

#### Fedora and RHEL: \`sudo dnf install ./file.rpm\`
- [x64](${package}-${VERSION}-1.x86_64.rpm) | [ARM64](${package}-${VERSION}-1.aarch64.rpm) | [ARMv7](${package}-${VERSION}-1.armv7hl.rpm)

Built $(date -u +"%Y-%m-%d %H:%M UTC").
NOTES
