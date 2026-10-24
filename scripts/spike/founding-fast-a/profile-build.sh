#!/usr/bin/env bash
# Called only by the eidolon labd harness, with a serialized Cargo target. Both workspace checks run on the desktop
# before submission; eidolon's newer rustc denies deprecations the desktop toolchain doesn't yet warn about, so lints
# are capped here and only the measured binary is built.
set -eu
out=$1
mkdir -p "$out"
export CARGO_BUILD_JOBS=4
export RUSTFLAGS="${RUSTFLAGS:-} --cap-lints=warn"
timeout 3600 cargo build --release -p cubarium --example tick_profile > "$out/build.log" 2>&1
