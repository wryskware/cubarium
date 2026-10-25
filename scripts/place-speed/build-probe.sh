#!/usr/bin/env bash
# Executed by snaprun in the selected commit's disposable build slot.
set -euo pipefail
source_file="$1"; evidence="$2"
mkdir -p "$evidence"
git rev-parse HEAD > "$evidence/source-commit.txt"
sha256sum "$source_file" > "$evidence/harness.sha256"
# The base has no harness. Overlay only the identical measurement example, never
# implementation code; the base and tip builds both receive this exact file.
cp "$source_file" crates/cubarium-voxel-sim/examples/place_speed_probe.rs
cp config/desktop/terrarium-wide.toml "$evidence/config.toml"
sha256sum config/desktop/terrarium-wide.toml > "$evidence/config.sha256"
exec cargo build --release -j 4 -p cubarium-voxel-sim --example place_speed_probe
