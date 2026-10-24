#!/usr/bin/env bash
# TERRAIN-STACK job 1 (CPU): verification in a pinned debug snapshot, one pinned release
# build, then static geometry readouts for the new map type and the four older ones.
# Serial cargo only; the stills job takes the stills binary this job produces.
set -euo pipefail
tip="$1"; out="$2"; snaprun="$3"; cache="$4"
W="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/../.." && pwd)"
A=/home/wrysk/wryskware/cubarium/art/gen/runs/terrain-stack-2026-10-23
R=/home/wrysk/wryskware/cubarium/runs/terrain-stack-2026-10-23
mkdir -p "$A" "$R"
failed=0
python3 "$snaprun" --repo "$W" --commit "$tip" --slots "$cache/slots" --slot-count 1 \
  --seed "$W/target" --profile debug --out "$out/verification" -- \
  bash scripts/terrain-stack/verify.sh "$out/verification" || failed=1
mkdir -p "$R/verification"
cp "$out"/verification/*.log "$out"/verification/parameters.md "$out"/verification/DONE "$R/verification/" 2>/dev/null || true
python3 "$snaprun" --repo "$W" --commit "$tip" --slots "$cache/slots" --slot-count 1 \
  --seed "$W/target" --profile release \
  --artifact terrain_plan_stills=release/examples/terrain_plan_stills \
  --artifact terrain_plan=release/examples/terrain_plan \
  --out "$out/tip" -- cargo build --release -j 4 -p cubarium -p cubarium-voxel \
  --example terrain_plan_stills --example terrain_plan
bash "$W/scripts/terrain-stack/geometry.sh" "$out/tip/artifact/terrain_plan" "$A/geometry" "$R/geometry" || failed=1
printf 'terrain-stack verification, release build and geometry readouts finished; failed=%s\n' "$failed" > "$out/DONE"
cp "$out/DONE" "$R/build-DONE"
exit "$failed"
