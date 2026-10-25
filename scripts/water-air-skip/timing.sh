#!/usr/bin/env bash
# WATER-AIR-SKIP timing: one labd job, CPU only. Builds water_height_cost at the base and at
# the tip in labd build slots, then runs base/tip/base/tip/base on one L3 group (run-study.py
# --slot 0, every run on the same CCD) at heights 128 and 256: the founded world as the
# display runs it (Sim, 8 threads, 10 s settle, 3 windows of 50 ticks), then the same with
# the water alone (world_only=1). summary.py writes summary.txt (medians per arm). labd owns
# this task; nobody waits on it.
set -euo pipefail
base="$1"; tip="$2"; out="$3"; snaprun="$4"; cache="$5"
W=/home/wrysk/wryskware/cubarium
H="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
mkdir -p "$out/runs"
export CARGO_BUILD_JOBS=4
for arm in base tip; do
  sha="$base"; [ "$arm" = tip ] && sha="$tip"
  python3 "$snaprun" --repo "$W" --commit "$sha" --slots "$cache/slots" --slot-count 4 \
    --seed "$W/target" --profile release \
    --artifact water_height_cost=release/examples/water_height_cost \
    --out "$out/$arm" -- cargo build --release -j 4 -p cubarium-voxel-sim --features profile \
    --example water_height_cost
done
cd "$W"
run() { # arm height mode n
  local arm="$1" h="$2" mode="$3" n="$4" extra=()
  [ "$mode" = water ] && extra=(world_only=1)
  local tag="$mode-h$h-$arm-$n"
  chrt -i 0 nice -n 19 "$W/scripts/run-study.py" --slot 0 -- "$out/$arm/artifact/water_height_cost" \
    config="$H/cost-h$h.toml" seed=1 threads=8 settle_s=10 windows=3 ticks=50 label="$tag" "${extra[@]}" \
    > "$out/runs/$tag.txt" 2> "$out/runs/$tag.err"
}
for mode in sim water; do
  for h in 128 256; do
    run base "$h" "$mode" 1
    run tip "$h" "$mode" 1
    run base "$h" "$mode" 2
    run tip "$h" "$mode" 2
    run base "$h" "$mode" 3
  done
done
python3 "$H/summary.py" "$out/runs" > "$out/summary.txt"
printf 'read summary.txt (medians per arm, height and mode); runs/ holds every run\n' > "$out/DONE"
