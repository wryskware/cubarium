#!/usr/bin/env bash
# Run inside the lab-owned pinned snapshot; serial cargo commands only.
set -euo pipefail
out="$1"
mkdir -p "$out"
timeout 270 cargo nextest run -p cubarium-voxel -E 'test(/terrain_plan::ridge::/) | binary(terrain_plan) | binary(registry_world) | binary(world_table)' > "$out/tests.log" 2>&1
timeout 270 cargo check --workspace --all-targets > "$out/check-workspace.log" 2>&1
timeout 270 cargo check -p cubarium-gpu -p cubarium --features cubarium/rtx --all-targets > "$out/check-rtx.log" 2>&1
timeout 270 cargo run -p cubarium-voxel-sim --example params -- --write "$out/parameters.md" > "$out/params.log" 2>&1
printf 'focused tests and both cargo checks passed; parameters.md regenerated\n' > "$out/DONE"
