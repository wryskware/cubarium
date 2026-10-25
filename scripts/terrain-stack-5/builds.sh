#!/usr/bin/env bash
# TERRAIN-STACK-5: one serial job on the 5080 lane (one cargo at a time). A pinned release
# build, static geometry readouts for the stack (32 m tall, landmarks) and the four older
# types, the headless stills (bare, plants, and the tarn's fall flowing) with sheets and the
# round-4 comparisons, a GPU-memory still of round 4's land at 16 and 32 m for the cost table,
# then the voxel tests, both cargo checks and the parameter dump in a pinned debug snapshot.
# Every run of a stills or terrain binary is under a hard 16 GB memory cap (cap.sh).
set -euo pipefail
tip="$1"; out="$2"; snaprun="$3"; cache="$4"
W="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/../.." && pwd)"
A=/home/wrysk/wryskware/cubarium/art/gen/runs/terrain-stack-5-2026-10-24
R=/home/wrysk/wryskware/cubarium/runs/terrain-stack-5-2026-10-24
mkdir -p "$A" "$R"
failed=0
python3 "$snaprun" --repo "$W" --commit "$tip" --slots "$cache/slots" --slot-count 1 \
  --seed "$W/target" --profile release \
  --artifact terrain_plan_stills=release/examples/terrain_plan_stills \
  --artifact terrain_plan=release/examples/terrain_plan \
  --out "$out/tip" -- cargo build --release -j 4 -p cubarium -p cubarium-voxel \
  --example terrain_plan_stills --example terrain_plan
bash "$W/scripts/terrain-stack-5/geometry.sh" "$out/tip/artifact/terrain_plan" "$A/geometry" "$R/geometry" || failed=1
mkdir -p "$out/stills"
bash "$W/scripts/terrain-stack-5/stills.sh" "$out/tip/artifact/terrain_plan_stills" "$out/stills" || failed=1
python3 "$snaprun" --repo "$W" --commit "$tip" --slots "$cache/slots" --slot-count 1 \
  --seed "$W/target" --profile debug --out "$out/verification" -- \
  bash scripts/terrain-stack/verify.sh "$out/verification" || failed=1
mkdir -p "$R/verification"
cp "$out"/verification/*.log "$out"/verification/parameters.md "$out"/verification/DONE "$R/verification/" 2>/dev/null || true
printf 'terrain-stack-5 build, geometry readouts, stills and verification finished; failed=%s\n' "$failed" > "$out/DONE"
cp "$out/DONE" "$R/DONE"
exit "$failed"
