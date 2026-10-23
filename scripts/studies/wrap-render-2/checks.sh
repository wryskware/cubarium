#!/usr/bin/env bash
# CPU-only validation in labd's pinned debug snapshot. GPU tests run in gpu.sh.
set -euo pipefail
R="$1"; mkdir -p "$R/checks"
timeout 270 cargo check --workspace --all-targets > "$R/checks/workspace.stdout.log" 2> "$R/checks/workspace.stderr.log"
timeout 270 cargo check -p cubarium-gpu -p cubarium --features cubarium/rtx --all-targets > "$R/checks/rtx.stdout.log" 2> "$R/checks/rtx.stderr.log"
filter=$(cat scripts/studies/wrap-render-2/cpu-tests.txt)
timeout 270 cargo nextest run -p cubarium-gpu --features rtx -E "$filter" > "$R/checks/tests.stdout.log" 2> "$R/checks/tests.stderr.log"
printf 'workspace check, rtx check and CPU renderer tests passed\n' > "$R/CHECKS-DONE"
cp "$R/CHECKS-DONE" "$2/DONE"
