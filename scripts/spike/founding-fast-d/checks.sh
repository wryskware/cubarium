#!/usr/bin/env bash
# Labd snapshot only; serialize desktop builds with the exact-parity harness.
set -eu
exec 9>/build/labd/founding-fast-a-build.lock
flock 9
export CARGO_BUILD_JOBS=4
cargo check --workspace --all-targets
cargo check -p cubarium-gpu -p cubarium --features cubarium/rtx --all-targets
cargo nextest run -p cubarium-voxel-sim -E 'test(/^habitat::/) | test(/^found::tests::a_terrain_without_dark_faces/)' --no-fail-fast
mkdir -p "$1"
printf '%s\n' 'PASS: both cargo checks; habitat tests and structural dark-food gate fixture' > "$1/DONE"
