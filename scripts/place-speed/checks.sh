#!/usr/bin/env bash
set -uo pipefail
out="$1"
mkdir -p "$out"
failed=0
bash scripts/raised-lakes/checks.sh "$out" || failed=1
cargo nextest run -p cubarium-voxel-fauna --no-fail-fast > "$out/voxel-fauna.log" 2>&1
rc=$?
printf 'voxel-fauna rc=%s\n' "$rc" >> "$out/status.txt"
(( rc == 0 )) || failed=1
if (( failed )); then
  printf 'FAILED: read status.txt and individual logs\n' > "$out/DONE"
  exit 1
fi
printf 'both checks and all touched crate tests passed\n' > "$out/DONE"
