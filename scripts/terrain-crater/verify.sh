#!/usr/bin/env bash
# Run inside the lab-owned pinned snapshot; serial cargo commands only.
set -euo pipefail
out="$1"
mkdir -p "$out"
failed=0
timeout 270 cargo nextest run -p cubarium-voxel --success-output final -E 'test(/terrain_plan::crater::/) | (kind(test) & test(/^terrain_plan::/)) | (kind(test) & test(/^registry_world::/)) | (kind(test) & test(/^world_table::/))' > "$out/tests.log" 2>&1 || failed=1
timeout 270 cargo check --workspace --all-targets > "$out/check-workspace.log" 2>&1 || failed=1
timeout 270 cargo check -p cubarium-gpu -p cubarium --features cubarium/rtx --all-targets > "$out/check-rtx.log" 2>&1 || failed=1
timeout 270 cargo run -p cubarium-voxel-sim --example params -- --write "$out/parameters.md" > "$out/params.log" 2>&1 || failed=1
printf 'focused tests, both cargo checks and parameter dump finished; failed=%s\n' "$failed" > "$out/DONE"
exit "$failed"
