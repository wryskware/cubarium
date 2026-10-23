#!/usr/bin/env bash
# One lab task owns all phases: no custom artifact provider, parallel cargo or polling.
set -euo pipefail
tip="$1"; out="$2"; snaprun="$3"; cache="$4"
W="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/../.." && pwd)"
mkdir -p "$out/verify" "$out/build" "$out/timing" "$out/stills"
verify_rc=0
python3 "$snaprun" --repo "$W" --commit "$tip" --slots "$cache/slots" --slot-count 4 \
  --seed "$W/target" --out "$out/verify/snapshot" -- \
  bash scripts/terrain-scarp/verify.sh "$W" "$out/verify" || verify_rc=$?
bash "$W/scripts/terrain-scarp/builds.sh" "$tip" "$out/build" "$snaprun" "$cache"
geometry_rc=0; stills_rc=0
bash "$W/scripts/terrain-scarp/geometry.sh" "$out/build/tip/artifact/terrain_plan" "$out/timing" || geometry_rc=$?
# Preserve the requested seeds and render them even when the cost/walk readout fails.
bash "$W/scripts/terrain-scarp/stills.sh" "$out/build/tip/artifact/terrain_plan_stills" "$out/stills" || stills_rc=$?
printf 'scarp pipeline complete; verify_exit=%s geometry_exit=%s stills_exit=%s; read verify/status.tsv, timing/DONE and stills/DONE\n' "$verify_rc" "$geometry_rc" "$stills_rc" > "$out/DONE"
[[ "$verify_rc" == 0 && "$geometry_rc" == 0 && "$stills_rc" == 0 ]]
