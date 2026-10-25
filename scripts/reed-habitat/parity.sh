#!/usr/bin/env bash
# REED-HABITAT: "simulate" unchanged (base and tip both pinned to it), and every strip preset
# founds under the tip's "direct" (founding-fast-b/parity.sh with the base arms on "simulate" too:
# the base, 4d034087, already defaults to "direct").
# Stage A (WRAP-CORE's): the nine strip presets founded + 1 sim minute at threads=1, saved at
# minute 1, base / tip with water_preroll = "simulate" / base again; compared byte for byte
# (world.bin's config document aside: it carries the new [world.founding] table). Then the tip
# at its default ("direct") founds each preset for the same minute. compare.py writes report.txt.
set -uo pipefail
base="$1"; tip="$2"; lab_out="$3"
W="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/../.." && pwd)"
R="${R_OUT:-/home/wrysk/wryskware/cubarium/runs/reed-habitat-2026-10-23/parity}"
STUDY="$W/scripts/run-study.py"
S="$W/scripts/founding-fast-b"
SIM=set=world.founding.water_preroll=simulate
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
  for arm in base:$base:$SIM tip:$tip:$SIM base2:$base:$SIM direct:$tip:; do
    IFS=: read -r a bin mode <<< "$arm"
    local d="$R/$a/$name"; mkdir -p "$d"
    # shellcheck disable=SC2086
    timeout 3600 "$STUDY" --slot "$slot" -- "$bin" 0.02 "$arg" seed=1 threads=1 $extra $mode save="$d" save_min=1 \
      > "$d/census.csv" 2> "$d/census.err"
    echo "$a $name rc=$?" >> "$R/arms.txt"
  done
}
pids=(); i=0
for p in "${PRESETS[@]}"; do
  one $(( i % 4 )) "$p" & pids+=($!); i=$((i + 1))
  if (( ${#pids[@]} == 4 )); then wait "${pids[@]}"; pids=(); fi
done
(( ${#pids[@]} )) && wait "${pids[@]}"
python3 -I "$S/compare.py" "$R" > "$R/report.txt" 2> "$R/compare.err"
echo "compare rc=$?" >> "$R/arms.txt"
printf 'parity finished; read report.txt\n' > "$R/DONE"
cp "$R/DONE" "$lab_out/DONE"
