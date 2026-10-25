#!/usr/bin/env bash
# RAISED-LAKES: labd owns these tasks. This package's cargo invocations are serialized on one
# lock; the lock is released before any probe or parity run; no caller waits on labd.
#   run.sh checks|probe|parity|found512 <tip> <out> <snaprun.py> <cache> [<base>]
# found512 (WATER-SPLIT): one 512² terrarium-wide founding at seed 1, base/tip/base in one job.
set -euo pipefail
mode="$1"; tip="$2"; out="$3"; snaprun="$4"; cache="$5"
W="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/../.." && pwd)"
base="${6:-74f70f847b9736157044ec77019b17c8fb0eac1c}"
mkdir -p "$out" "$cache"
exec 9> "$cache/raised-lakes-build.lock"
flock 9
export CARGO_BUILD_JOBS=4
snap() {
  local commit="$1"; local dest="$2"; shift 2
  python3 "$snaprun" --repo "$W" --commit "$commit" --slots "$cache/slots" --slot-count 4 \
    --seed "$W/target" --out "$dest" "$@"
}
case "$mode" in
  checks)
    snap "$tip" "$out/check-snapshot" --profile debug -- bash "$W/scripts/raised-lakes/checks.sh" "$out/readouts"
    cp "$out/readouts/DONE" "$out/DONE"
    exit 0 ;;
  probe)
    snap "$tip" "$out/tip" --profile release --artifact raised_lakes_probe=release/examples/raised_lakes_probe \
      -- cargo build --release -j 4 -p cubarium-voxel-sim --example raised_lakes_probe ;;
  parity)
    snap "$tip" "$out/tip" --profile release --artifact voxel_census=release/examples/voxel_census \
      -- cargo build --release -j 4 -p cubarium --example voxel_census
    snap "$base" "$out/base" --profile release --artifact voxel_census=release/examples/voxel_census \
      -- cargo build --release -j 4 -p cubarium --example voxel_census ;;
  found512)
    snap "$tip" "$out/tip" --profile release --artifact tick_profile=release/examples/tick_profile \
      -- cargo build --release -j 4 -p cubarium --example tick_profile
    snap "$base" "$out/base" --profile release --artifact tick_profile=release/examples/tick_profile \
      -- cargo build --release -j 4 -p cubarium --example tick_profile ;;
  *) echo "unknown mode: $mode" >&2; exit 2 ;;
esac
flock -u 9
exec 9>&-
case "$mode" in
  probe)
    exec bash "$W/scripts/raised-lakes/probe.sh" "$out/tip/artifact/raised_lakes_probe" "$out" ;;
  parity)
    printf 'base=%s\ntip=%s\n' "$base" "$tip" > "$out/commits.txt"
    exec bash "$W/scripts/raised-lakes/parity.sh" "$out/base/artifact/voxel_census" "$out/tip/artifact/voxel_census" "$out" ;;
  found512)
    printf 'base=%s\ntip=%s\n' "$base" "$tip" > "$out/commits.txt"
    for arm in base tip base2; do
      bin="$out/${arm%2}/artifact/tick_profile"
      rc=0
      timeout 1800 python3 "$W/scripts/run-study.py" --slot 0 -- "$bin" \
        --config "$W/config/desktop/terrarium-wide.toml" --size 512x128x512 --seeds 1 --threads 12 \
        --warmup 0 --ticks 1 --windows 1 > "$out/$arm.jsonl" 2> "$out/$arm.err" || rc=$?
      echo "$arm rc=$rc" >> "$out/arms.txt"
    done
    printf 'found512 finished; read arms.txt and {base,tip,base2}.jsonl (startup rows: founding_s, roster)\n' > "$out/DONE" ;;
esac
