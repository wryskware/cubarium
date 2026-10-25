#!/usr/bin/env bash
# One lab task, one cargo at a time, pinned source in a leased snapshot slot.
set -euo pipefail
tip="$1"; out="$2"; snaprun="$3"; cache="$4"
W="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/../.." && pwd)"
python3 "$snaprun" --repo "$W" --commit "$tip" --slots "$cache/slots" --slot-count 4 \
  --seed "$W/target" --profile release \
  --artifact terrain_plan_stills=release/examples/terrain_plan_stills \
  --artifact terrain_plan=release/examples/terrain_plan \
  --out "$out/tip" -- timeout 270 cargo build --release -j 4 -p cubarium -p cubarium-voxel \
  --example terrain_plan_stills --example terrain_plan
printf 'scarp geometry and headless still binaries built serially\n' > "$out/DONE"
