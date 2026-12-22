#!/usr/bin/env bash
set -euo pipefail
bash scripts/release/linux-deps.sh
cargo fetch --locked
