#!/usr/bin/env bash
# Install GPUI, GTK3 tray and packaging dependencies on an Ubuntu 22.04 runner.
#
# usage: linux-deps.sh [target-triple]
#
# ARM targets are cross-compiled with multiarch libraries. This rewrites the
# runner's apt sources, so do not use it on a personal machine.
set -euo pipefail

target="${1:-x86_64-unknown-linux-gnu}"
case "$target" in
  x86_64-unknown-linux-gnu) arch='' triplet='' ;;
  aarch64-unknown-linux-gnu) arch=arm64 triplet=aarch64-linux-gnu ;;
  armv7-unknown-linux-gnueabihf) arch=armhf triplet=arm-linux-gnueabihf ;;
  *) echo "Unsupported Linux target: $target" >&2; exit 1 ;;
esac

tools=(clang cmake lld pkg-config dpkg-dev rpm)
libraries=(
  libgtk-3-dev libayatana-appindicator3-dev
  libwayland-dev libxkbcommon-dev libxkbcommon-x11-dev
  libx11-dev libx11-xcb-dev libxcb1-dev
  libfontconfig-dev libfreetype-dev libvulkan-dev
)

if [[ -n "$arch" ]]; then
  {
    for suite in jammy jammy-security jammy-updates jammy-backports; do
      echo "deb [arch=amd64,i386] http://archive.ubuntu.com/ubuntu $suite main multiverse universe restricted"
      echo "deb [arch=armhf,arm64] http://ports.ubuntu.com/ubuntu-ports $suite main multiverse universe restricted"
    done
  } | sudo tee /etc/apt/sources.list >/dev/null
  sudo dpkg --add-architecture "$arch"
  tools+=("gcc-$triplet" "g++-$triplet")
  libraries=("${libraries[@]/%/:$arch}")

  # Scoped to the target so host build tools keep their own pkg-config paths.
  suffix="${target//-/_}"
  {
    echo "PKG_CONFIG_ALLOW_CROSS_$suffix=1"
    echo "PKG_CONFIG_LIBDIR_$suffix=/usr/lib/$triplet/pkgconfig:/usr/share/pkgconfig"
  } >> "${GITHUB_ENV:-/dev/stdout}"
fi

sudo apt-get update
sudo apt-get install -y "${tools[@]}" "${libraries[@]}"
