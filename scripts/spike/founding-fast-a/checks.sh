#!/usr/bin/env bash
# Run by labd in an immutable snapshot. No GPU tests execute.
set -eu
export CARGO_BUILD_JOBS=4
cargo check --workspace --all-targets
cargo check -p cubarium-gpu -p cubarium --features cubarium/rtx --all-targets
cargo nextest run -p cubarium-voxel -E 'test(/^hydrate::/)' --no-fail-fast
cargo nextest run -p cubarium-voxel-sim -E 'test(/^habitat::/)' --no-fail-fast
cargo nextest run -p cubarium-session --no-fail-fast
# snaprun reports its child's status; it does not create a completion marker itself.
checks_out=${1:-/home/wrysk/wryskware/cubarium/runs/founding-fast-a-2026-10-23/checks/run/verification}
mkdir -p "$checks_out"
printf '%s\n' 'PASS: both cargo checks; hydrate, habitat and session tests' > "$checks_out/DONE"
