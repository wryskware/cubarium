#!/usr/bin/env bash
# FOUNDING-FAST-B: one lab-owned task builds both voxel_census arms serially in labd's leased
# snapshot slots (TERRAIN-P01's builds.sh): base = main before the change, tip = this branch.
set -euo pipefail
base="$1"; tip="$2"; out="$3"; snaprun="$4"; cache="$5"
W="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/../.." && pwd)"
python3 "$snaprun" --repo "$W" --commit "$base" --slots "$cache/slots" --slot-count 4 \
  --seed "$W/target" --profile release --artifact voxel_census=release/examples/voxel_census \
  --out "$out/base" -- timeout 3000 cargo build --release -j 8 -p cubarium --example voxel_census
python3 "$snaprun" --repo "$W" --commit "$tip" --slots "$cache/slots" --slot-count 4 \
  --seed "$W/target" --profile release --artifact voxel_census=release/examples/voxel_census \
  --out "$out/tip" -- timeout 3000 cargo build --release -j 8 -p cubarium --example voxel_census
printf 'base and tip voxel_census built serially\n' > "$out/DONE"
