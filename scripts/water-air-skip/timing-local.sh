#!/usr/bin/env bash
# PIPES-LOCAL: derived from timing.sh. ONE labd task, l3=true, sequential arms on the
# same inherited L3 group. base = main minus PIPES-SCAN; main = merged PIPES-SCAN;
# tip = PIPES-LOCAL. Three rotated interleaved rounds for each original scenario.
set -euo pipefail
base="$1"; tip="$2"; main="$3"; out="$4"; snaprun="$5"; cache="$6"
W=/home/wrysk/wryskware/cubarium
H="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
mkdir -p "$out/runs"
export CARGO_BUILD_JOBS=4
printf 'base=%s\ntip=%s\nmain=%s\n' "$base" "$tip" "$main" > "$out/commits.txt"
python3 "$W/scripts/run-study.py" --list > "$out/l3.txt"
for arm in base tip main; do
  case "$arm" in base) sha="$base";; tip) sha="$tip";; main) sha="$main";; esac
  python3 "$snaprun" --repo "$W" --commit "$sha" --slots "$cache/slots" --slot-count 4 \
    --seed "$W/target" --profile release \
    --artifact water_height_cost=release/examples/water_height_cost \
    --out "$out/$arm" -- cargo build --release -j 4 -p cubarium-voxel-sim --features profile \
    --example water_height_cost
done
sha256sum "$H"/cost-h{128,256}.toml "$H/timing-local.sh" "$H/timing-local-affinity.py" "$H/summary-local.py" > "$out/inputs.sha256"
cd "$W"
run() { # arm height mode n
  local arm="$1" h="$2" mode="$3" n="$4" extra=()
  [ "$mode" = water ] && extra=(world_only=1)
  local tag="$mode-h$h-$arm-$n"
  chrt -i 0 nice -n 19 python3 "$H/timing-local-affinity.py" "$out/runs/$tag.affinity" \
    "$W/scripts/run-study.py" --slot 0 -- "$out/$arm/artifact/water_height_cost" \
    config="$H/cost-h$h.toml" seed=1 threads=8 settle_s=10 windows=3 ticks=50 label="$tag" "${extra[@]}" \
    > "$out/runs/$tag.txt" 2> "$out/runs/$tag.err"
}
for mode in sim water; do
  for h in 128 256; do
    # Each arm occupies each position once, reducing monotonic load/thermal drift.
    n=0
    for order in 'base main tip' 'main tip base' 'tip base main'; do
      n=$((n + 1))
      for arm in $order; do run "$arm" "$h" "$mode" "$n"; done
    done
  done
done
python3 "$H/summary-local.py" "$out/runs" > "$out/summary.txt"
printf 'read summary.txt (medians per arm, height and mode); runs/ holds every run\n' > "$out/DONE"
