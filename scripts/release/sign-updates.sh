#!/usr/bin/env bash
# Write a base64 minisign signature (<package>.sig) beside every package the
# application can install as an update.
#
# usage: UPDATER_PRIVATE_KEY=... UPDATER_PRIVATE_KEY_PASSWORD=... sign-updates.sh <directory>
#
# UPDATER_PRIVATE_KEY is the base64-encoded minisign secret key file.
set -euo pipefail

: "${UPDATER_PRIVATE_KEY:?}"
shopt -s nullglob
packages=("$1"/*-setup.exe "$1"/*.app.tar.gz "$1"/*.deb "$1"/*.rpm)
((${#packages[@]})) || { echo "No update packages in $1" >&2; exit 1; }

work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
printf '%s' "$UPDATER_PRIVATE_KEY" | base64 --decode > "$work/key"
minisign -S -s "$work/key" -m "${packages[@]}" <<< "${UPDATER_PRIVATE_KEY_PASSWORD:-}"

for package in "${packages[@]}"; do
  base64 < "$package.minisig" | tr -d '\r\n' > "$package.sig"
  rm "$package.minisig"
done
