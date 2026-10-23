#!/usr/bin/env bash
# Adapted WRAP-CORE stage A plus exact minute-zero torus founding snapshots.
# Called only inside a labd job: base binary, tip binary, output, config tree.
set -u
unset CUBARIUM_FOUNDING_SAVE
base=$1; tip=$2; R=$3; W=$4
S=$(cd -- "$(dirname -- "$0")" && pwd)
STUDY=$W/scripts/run-study.py
mkdir -p "$R"
{
  echo "base $base sha256 $(sha256sum "$base" | cut -d' ' -f1)"
  echo "tip $tip sha256 $(sha256sum "$tip" | cut -d' ' -f1)"
  echo 'Strip save checkpoint: minute 1. Torus founding save: minute 0, no live ticks.'
  date -Is
} > "$R/arms.txt"
if cmp -s "$base" "$tip"; then
  echo 'FAIL: arms have identical binaries' >> "$R/arms.txt"
  echo 'FAIL: arms have identical binaries' > "$R/DONE"
  exit 1
fi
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
# Sequential children avoid oversubscribing any L3 group. Every instance has one worker.
failed=0
for preset in "${PRESETS[@]}"; do
  IFS='|' read -r name cfg extra <<< "$preset"
  arg="config=$cfg"; [[ "$cfg" == preset=* ]] && arg="$cfg"
  for arm in "base:$base" "tip:$tip" "base2:$base"; do
    a=${arm%%:*}; bin=${arm#*:}; d="$R/parity/$a/$name"; mkdir -p "$d"
    # Intentional splitting of the preset's authored set= arguments.
    # shellcheck disable=SC2086
    timeout 3600 "$STUDY" --slot 0 -- "$bin" 0.02 "$arg" seed=1 threads=1 $extra save="$d" save_min=1 \
      > "$d/census.csv" 2> "$d/census.err"
    rc=$?; echo "$rc" > "$d/rc"
    echo "parity $a $name rc=$rc" >> "$R/arms.txt"
    (( rc == 0 )) || failed=1
  done
done
for seed in 1 2; do
  for arm in "base:$base" "tip:$tip"; do
    a=${arm%%:*}; bin=${arm#*:}; d="$R/torus512/$a/s$seed"; mkdir -p "$d"
    CUBARIUM_FOUNDING_SAVE="$d/save" timeout 3600 "$STUDY" --slot 0 -- "$bin" 0 \
      config="$W/config/desktop/terrarium-512.toml" seed="$seed" threads=1 \
      > "$d/census.csv" 2> "$d/census.err"
    rc=$?; echo "$rc" > "$d/rc"
    echo "torus512 $a s$seed rc=$rc" >> "$R/arms.txt"
    (( rc == 0 )) || failed=1
  done
done
python3 -I "$S/compare.py" "$R" > "$R/report.txt" 2> "$R/compare.err"
rc=$?; (( rc == 0 )) || failed=1
echo "compare rc=$rc" >> "$R/arms.txt"
if (( failed )); then echo 'FAIL; read report.txt, compare.err and arms.txt' > "$R/DONE"; exit 1; fi
echo 'PASS: 9/9 strip presets and 2/2 zero-tick torus founding saves; read report.txt' > "$R/DONE"
