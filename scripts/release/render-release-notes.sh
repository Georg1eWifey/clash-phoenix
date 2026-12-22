#!/usr/bin/env bash
# Render the release body from UPDATE_LOGS and the native package names.
#
# usage: VERSION=... DOWNLOAD_URL=... render-release-notes.sh > release.txt
set -euo pipefail

: "${VERSION:?}" "${DOWNLOAD_URL:?}"
package="$DOWNLOAD_URL/Clash.Phoenix"

cat <<NOTES
${UPDATE_LOGS:-More new features are now supported. Check for detailed changelog soon.}

## 下载地址

### Windows (Windows 10 及以上)
- [64位(常用)](${package}_${VERSION}_x64-setup.exe) | [ARM64(不常用)](${package}_${VERSION}_arm64-setup.exe)

### macOS
- [Apple M芯片](${package}_${VERSION}_aarch64.dmg) | [Intel芯片](${package}_${VERSION}_x64.dmg)

### Linux
#### DEB包(Debian系) 使用 apt ./路径 安装
- [64位](${package}_${VERSION}_amd64.deb) | [ARM64](${package}_${VERSION}_arm64.deb) | [ARMv7](${package}_${VERSION}_armhf.deb)

#### RPM包(Redhat系) 使用 dnf ./路径 安装
- [64位](${package}-${VERSION}-1.x86_64.rpm) | [ARM64](${package}-${VERSION}-1.aarch64.rpm) | [ARMv7](${package}-${VERSION}-1.armv7hl.rpm)

Created at $(TZ=Asia/Shanghai date).
NOTES
