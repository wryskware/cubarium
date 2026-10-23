#!/usr/bin/env bash
# One lab-owned task builds both arms serially in labd's leased snapshot slots.
set -euo pipefail
base="$1"; tip="$2"; out="$3"; snaprun="$4"; cache="$5"
W="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/../.." && pwd)"
python3 "$snaprun" --repo "$W" --commit "$base" --slots "$cache/slots" --slot-count 4 \
  --seed "$W/target" --profile release --artifact voxel_census=release/examples/voxel_census \
  --out "$out/base" -- timeout 270 cargo build --release -j 8 -p cubarium --example voxel_census
python3 "$snaprun" --repo "$W" --commit "$tip" --slots "$cache/slots" --slot-count 4 \
  --seed "$W/target" --profile release \
  --artifact voxel_census=release/examples/voxel_census \
  --artifact terrain_plan_stills=release/examples/terrain_plan_stills \
  --artifact terrain_plan=release/examples/terrain_plan \
  --out "$out/tip" -- timeout 270 cargo build --release -j 8 -p cubarium -p cubarium-voxel \
  --example voxel_census --example terrain_plan_stills --example terrain_plan
printf 'base and tip release binaries built serially\n' > "$out/DONE"
