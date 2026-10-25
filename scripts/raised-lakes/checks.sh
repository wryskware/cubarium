#!/usr/bin/env bash
# RAISED-LAKES checks, run inside labd's snapshot of the tip; one compiler at a time.
set -uo pipefail
out="$1"
mkdir -p "$out"
failed=0
check() {
  local name="$1"; shift
  "$@" > "$out/$name.log" 2>&1
  local rc=$?
  printf '%s rc=%s\n' "$name" "$rc" | tee -a "$out/status.txt"
  (( rc == 0 )) || failed=1
}
check workspace cargo check --workspace --all-targets
check rtx cargo check -p cubarium-gpu -p cubarium --features cubarium/rtx --all-targets
check voxel cargo nextest run -p cubarium-voxel --no-fail-fast
check voxel-sim cargo nextest run -p cubarium-voxel-sim --no-fail-fast
(( failed == 0 )) || { printf 'a check failed: read status.txt\n' > "$out/DONE"; exit 1; }
printf 'both checks and the voxel and voxel-sim suites passed\n' > "$out/DONE"
