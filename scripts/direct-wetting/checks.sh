#!/usr/bin/env bash
# Executed by labd's snapshot runner; one compiler/check at a time.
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
check poured cargo nextest run -p cubarium-voxel -E 'test(/poured::|direct_wetting/)'
check founding cargo nextest run -p cubarium-voxel-sim -E 'test(/direct_founding_settles_once/)'
(( failed == 0 )) || exit 1
printf 'both checks and both focused test filters passed\n' > "$out/DONE"
