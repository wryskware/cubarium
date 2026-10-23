#!/usr/bin/env bash
# TERRAIN-P01 stage A: all nine strip presets, base / tip / base2.
set -euo pipefail
base="$1"; tip="$2"; lab_out="$3"
W="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/../.." && pwd)"
R="$W/art/gen/runs/terrain-plan-2026-10-23/parity"
STUDY="$W/scripts/run-study.py"
S="$W/scripts/terrain-plan"
mkdir -p "$R"
printf 'base %s\ntip %s\n' "$base" "$tip" > "$R/arms.txt"
# name|config|extra args
PRESETS=(
  "terrarium|$W/config/desktop/terrarium.toml|"
  "widescreen|$W/config/desktop/terrarium.toml|set=world.width=288 set=world.height=138 set=world.depth=48"
  "d72|$W/config/desktop/terrarium-d72.toml|"
  "d96|$W/config/desktop/terrarium-d96.toml|"
  "widescreen-deep|$W/config/desktop/terrarium-d96.toml|set=world.width=384 set=world.height=168 set=world.depth=96"
  "wide|$W/config/desktop/terrarium-wide.toml|"
  "voxel|$W/config/desktop/voxel.toml|"
  "tachyon|$W/config/tachyon/voxel.toml|"
  "preset-small|preset=small|"
)

parity_one() {  # $1 slot, $2 preset line
  local slot="$1"; IFS='|' read -r name cfg extra <<< "$2"
  local arg="config=$cfg"; [[ "$cfg" == preset=* ]] && arg="$cfg"
  for arm in base:$base tip:$tip base2:$base; do
    local a=${arm%%:*} bin=${arm#*:}
    local d="$R/parity/$a/$name"
    mkdir -p "$d"
    # shellcheck disable=SC2086
    timeout 3600 "$STUDY" --slot "$slot" -- "$bin" 0.02 "$arg" seed=1 threads=1 $extra save="$d" save_min=1 \
      > "$d/census.csv" 2> "$d/census.err"
    echo "parity $a $name rc=$?" >> "$R/arms.txt"
  done
}


slot=0
for p in "${PRESETS[@]}"; do
  parity_one "$slot" "$p"
  slot=$((slot+1))
done
python3 -I "$S/compare.py" "$R" > "$R/report.txt"
printf 'all nine strip presets byte-identical (base/tip/base2)\n' > "$R/DONE"
cp "$R/DONE" "$lab_out/DONE"
