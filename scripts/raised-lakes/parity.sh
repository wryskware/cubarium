#!/usr/bin/env bash
# RAISED-LAKES strip parity: the nine strip presets founded + 1 sim minute at threads=1, saved at
# minute 1, under BOTH pre-rolls, base (74f70f84) against tip, compared byte for byte
# (compare.py: world state, flora, fauna, minute, census; the config document only reported).
set -uo pipefail
base="$1"; tip="$2"; lab_out="$3"
W="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/../.." && pwd)"
R="${R_OUT:-$lab_out/results}"
STUDY="$W/scripts/run-study.py"
mkdir -p "$R"
printf 'base %s\ntip %s\n' "$base" "$tip" > "$R/arms.txt"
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
one() {  # $1 slot, $2 preset line
  local slot="$1"; IFS='|' read -r name cfg extra <<< "$2"
  local arg="config=$cfg"; [[ "$cfg" == preset=* ]] && arg="$cfg"
  for arm in base-sim:$base:simulate tip-sim:$tip:simulate base-direct:$base:direct tip-direct:$tip:direct; do
    IFS=: read -r a bin mode <<< "$arm"
    local d="$R/$a/$name"; mkdir -p "$d"
    # shellcheck disable=SC2086
    timeout 3600 "$STUDY" --slot "$slot" -- "$bin" 0.02 "$arg" seed=1 threads=1 $extra \
      set=world.founding.water_preroll=$mode save="$d" save_min=1 > "$d/census.csv" 2> "$d/census.err"
    echo "$a $name rc=$?" >> "$R/arms.txt"
  done
}
pids=(); i=0
for p in "${PRESETS[@]}"; do
  one $(( i % 4 )) "$p" & pids+=($!); i=$((i + 1))
  if (( ${#pids[@]} == 4 )); then wait "${pids[@]}"; pids=(); fi
done
(( ${#pids[@]} )) && wait "${pids[@]}"
python3 -I "$W/scripts/raised-lakes/compare.py" "$R" > "$R/report.txt" 2> "$R/compare.err"
echo "compare rc=$?" >> "$R/arms.txt"
printf 'parity finished; read results/report.txt\n' > "$lab_out/DONE"
