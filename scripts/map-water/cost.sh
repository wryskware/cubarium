#!/usr/bin/env bash
# MAP-WATER cost measurement (map editor 2 contract §1): build map_water_cost at the tip in a
# labd build slot, then run it once small (smoke) and once at w512, each instance pinned to one
# L3 group. labd owns this task; nobody waits on it.
set -euo pipefail
tip="$1"; out="$2"; snaprun="$3"; cache="$4"
W=/home/wrysk/wryskware/cubarium
mkdir -p "$out"
export CARGO_BUILD_JOBS=4
python3 "$snaprun" --repo "$W" --commit "$tip" --slots "$cache/slots" --slot-count 4 \
  --seed "$W/target" --profile release --artifact map_water_cost=release/examples/map_water_cost \
  --out "$out/tip" -- cargo build --release -j 4 -p cubarium --example map_water_cost
bin="$out/tip/artifact/map_water_cost"
cd "$W"
"$W/scripts/run-study.py" --slot 0 -- "$bin" --config config/desktop/terrarium.toml --ticks 10 \
  --threads 16 --out "$out/smoke" > "$out/smoke.txt" 2> "$out/smoke.err"
"$W/scripts/run-study.py" --slot 0 -- "$bin" --config config/desktop/terrarium-512.toml --ticks 60 \
  --threads 16 --out "$out/w512" > "$out/w512.txt" 2> "$out/w512.err"
printf 'read w512/summary.txt (and w512/cost.json); smoke/ is the small terrarium run\n' > "$out/DONE"
