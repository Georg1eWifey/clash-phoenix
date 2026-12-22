#!/usr/bin/env bash
# Read or stamp the product version in desktop/Cargo.toml and Cargo.lock.
#
# usage: version.sh current            print the current version
#        version.sh resolve <version>  print what <version> stands for
#        version.sh set <version>      write it to both files
#
# <version> is a semantic version with an optional leading "v", "current",
# "alpha", "beta", "rc", "autobuild" or "deploytest". The last two append the
# Asia/Shanghai date and the latest commit that affects the packaged app.
set -euo pipefail

cd "$(dirname "$0")/../.."
readonly MANIFEST=desktop/Cargo.toml LOCKFILE=Cargo.lock
export PACKAGE=clash-phoenix

current() {
  local version
  version="$(perl -0ne 'print $1 if /^version\s*=\s*"([^"]+)"/m' "$MANIFEST")"
  [[ -n "$version" ]] || { echo "No package version in $MANIFEST" >&2; return 1; }
  printf '%s\n' "$version"
}

source_commit() {
  local commit
  commit="$(git log -1 --format=%H -- desktop crates xtask scripts/macos .cargo \
    Cargo.toml Cargo.lock rust-toolchain.toml Changelog.md LICENSE)"
  git rev-parse --short "${commit:-HEAD}"
}

resolve() {
  local version base
  version="$(current)"
  base="${version%%[-+]*}"
  case "$1" in
    current) ;;
    alpha | beta | rc) version="$base-$1" ;;
    autobuild | deploytest)
      version="$base+$1.$(TZ=Asia/Shanghai date +%m%d).$(source_commit)" ;;
    *) version="${1#v}" ;;
  esac
  if [[ ! "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+(-(alpha|beta|rc)(\.[0-9]+)?)?(\+[0-9A-Za-z-]+(\.[0-9A-Za-z-]+)*)?$ ]]; then
    echo "Invalid version: $1" >&2
    return 1
  fi
  printf '%s\n' "$version"
}

stamp() {
  local version
  version="$(resolve "$1")"
  VERSION="$version" perl -0pi -e \
    's/^(version\s*=\s*")[^"]+/$1$ENV{VERSION}/m or die "No package version in $ARGV\n"' "$MANIFEST"
  VERSION="$version" perl -0pi -e \
    's/(\[\[package\]\]\r?\nname = "\Q$ENV{PACKAGE}\E"\r?\nversion = ")[^"]+/$1$ENV{VERSION}/ or die "No $ENV{PACKAGE} entry in $ARGV\n"' "$LOCKFILE"
  echo "Version set to $version"
}

case "${1:-}:$#" in
  current:1) current ;;
  resolve:2) resolve "$2" ;;
  set:2) stamp "$2" ;;
  *) sed -n '4,6s/^# //p' "$0" >&2; exit 2 ;;
esac
