#!/usr/bin/env bash
# Each test is assigned to one partition; every cargo invocation has a 270 s cap.
set -uo pipefail
out=${1:?output directory required}
mkdir -p "$out"
result=0
check() {
    local name=$1
    shift
    timeout 270 "$@" >"$out/$name.log" 2>&1
    local code=$?
    printf '%s\t%s\n' "$name" "$code" >>"$out/results.tsv"
    if (( code != 0 )); then result=1; fi
}
: >"$out/results.tsv"
for part in 1 2 3 4; do
    check "flora-$part" cargo nextest run -p cubarium-voxel-flora --no-fail-fast --test-threads 4 --partition "count:$part/4"
done
check workspace cargo check --workspace --all-targets
check rtx cargo check -p cubarium-gpu -p cubarium --features cubarium/rtx --all-targets
if (( result == 0 )); then
    touch "$out/DONE"
else
    touch "$out/FAILED"
fi
exit "$result"
