#!/usr/bin/env bash
# Called only by the eidolon labd harness, with a serialized Cargo target.
set -eu
out=$1
mkdir -p "$out"
export CARGO_BUILD_JOBS=4
for check in workspace rtx build; do
    case "$check" in
        workspace) args=(check --workspace --all-targets) ;;
        rtx) args=(check -p cubarium-gpu -p cubarium --features cubarium/rtx --all-targets) ;;
        build) args=(build --release -p cubarium --example tick_profile) ;;
    esac
    timeout 270 cargo "${args[@]}" > "$out/$check.log" 2>&1
 done
