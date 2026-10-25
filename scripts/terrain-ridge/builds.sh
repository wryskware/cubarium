#!/usr/bin/env bash
# One job runs verification and release compilation serially in the first slot.
# All later processes use these binaries; no further cargo processes are launched.
set -euo pipefail
tip="$1"; out="$2"; snaprun="$3"; cache="$4"
W="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/../.." && pwd)"
failed=0
python3 "$snaprun" --repo "$W" --commit "$tip" --slots "$cache/slots" --slot-count 1 \
  --seed "$W/target" --profile debug --out "$out/verification" -- \
  bash scripts/terrain-ridge/verify.sh "$out/verification" || failed=1
python3 "$snaprun" --repo "$W" --commit "$tip" --slots "$cache/slots" --slot-count 1 \
  --seed "$W/target" --profile release \
  --artifact terrain_plan_stills=release/examples/terrain_plan_stills \
  --artifact terrain_plan=release/examples/terrain_plan \
  --out "$out/tip" -- timeout 270 cargo build --release -j 4 -p cubarium -p cubarium-voxel \
  --example terrain_plan_stills --example terrain_plan
mkdir -p "$out/timing" "$out/stills"
bash "$W/scripts/terrain-ridge/geometry.sh" "$out/tip/artifact/terrain_plan" "$out/timing" || failed=1
bash "$W/scripts/terrain-ridge/stills.sh" "$out/tip/artifact/terrain_plan_stills" "$out/stills" || failed=1
if [[ $# -ge 6 ]]; then
  mkdir -p "$out/comparison"
  bash "$W/scripts/terrain-ridge/compare.sh" "$5" "$6" "$out/comparison" || failed=1
fi
printf 'ridge build, timing and capture stages finished; failed=%s\n' "$failed" > "$out/DONE"
exit "$failed"
