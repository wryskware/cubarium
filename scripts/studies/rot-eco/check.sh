#!/usr/bin/env bash
set -euo pipefail
timeout 270 cargo check --workspace --all-targets
timeout 270 cargo check -p cubarium-gpu -p cubarium --features cubarium/rtx --all-targets
