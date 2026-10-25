#!/usr/bin/env bash
# TERRAIN-STACK-5 stills again without the verification: the release stills binary at a pinned
# commit, then stills.sh (stills, sheets, comparisons, cost arms). Writes {out}/DONE at the end.
set -euo pipefail
tip="$1"; out="$2"; snaprun="$3"; cache="$4"
W="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/../.." && pwd)"
python3 "$snaprun" --repo "$W" --commit "$tip" --slots "$cache/slots" --slot-count 1 \
  --seed "$W/target" --profile release \
  --artifact terrain_plan_stills=release/examples/terrain_plan_stills \
  --out "$out/tip" -- cargo build --release -j 4 -p cubarium --example terrain_plan_stills
mkdir -p "$out/stills"
rc=0
bash "$W/scripts/terrain-stack-5/stills.sh" "$out/tip/artifact/terrain_plan_stills" "$out/stills" || rc=$?
printf 'terrain-stack-5 stills-only finished; rc=%s\n' "$rc" > "$out/DONE"
exit "$rc"
