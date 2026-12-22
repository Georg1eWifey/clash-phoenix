#!/usr/bin/env bash
# Copy the distributable packages for one target into a directory.
# Fails when an expected package is missing.
#
# usage: collect-packages.sh <target-triple> <output-directory>
set -euo pipefail

target="$1" output="$2"
root="$(cd "$(dirname "$0")/../.." && pwd)"
target_dir="${CARGO_TARGET_DIR:-$root/target}"
case "$target_dir" in
  /* | [A-Za-z]:/* | [A-Za-z]:\\*) ;;
  *) target_dir="$root/$target_dir" ;;
esac
dist="$target_dir/$target/release/dist"
version="$(bash "$root/scripts/release/version.sh" current)"
name="Clash.Phoenix_$version"

case "$target" in
  x86_64-pc-windows-msvc) packages=("${name}_x64-setup.exe") ;;
  aarch64-pc-windows-msvc) packages=("${name}_arm64-setup.exe") ;;
  x86_64-apple-darwin) packages=("${name}_x64.dmg" "${name}_x64.app.tar.gz") ;;
  aarch64-apple-darwin) packages=("${name}_aarch64.dmg" "${name}_aarch64.app.tar.gz") ;;
  x86_64-unknown-linux-gnu) deb=amd64 rpm=x86_64 ;;
  aarch64-unknown-linux-gnu) deb=arm64 rpm=aarch64 ;;
  armv7-unknown-linux-gnueabihf) deb=armhf rpm=armv7hl ;;
  *) echo "No release packages are defined for $target" >&2; exit 1 ;;
esac
if [[ -n "${deb:-}" ]]; then
  packages=("${name}_$deb.deb" "Clash.Phoenix-$version-1.$rpm.rpm")
fi

mkdir -p "$output"
for package in "${packages[@]}"; do
  cp "$dist/$package" "$output/"
  echo "Collected $package"
done
