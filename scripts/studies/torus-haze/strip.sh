#!/usr/bin/env bash
# CORE run.sh arm A, adapted to HAZE; serial founders, ABA byte parity.
set -eu
base="$1"; tip="$2"; lab_out="$3"
R=${R_OUT:-/home/wrysk/wryskware/cubarium/runs/haze-relative-2026-10-23}
W=/home/wrysk/wryskware/cubarium/.claude/worktrees/haze-relative
STUDY=/home/wrysk/wryskware/cubarium/scripts/run-study.py
S=/home/wrysk/wryskware/cubarium/.claude/worktrees/haze-relative/scripts/studies/torus-haze
mkdir -p "$R"
cd /home/wrysk/wryskware/cubarium
{
  echo "base $base sha256 $(sha256sum "$base" | cut -c1-16)"
  echo "tip  $tip sha256 $(sha256sum "$tip" | cut -c1-16)"
  date -Is
} > "$R/arms.txt"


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
    timeout 270 "$STUDY" --slot "$slot" -- "$bin" 0.02 "$arg" seed=1 threads=1 $extra save="$d" save_min=1 \
      > "$d/census.csv" 2> "$d/census.err"
    echo "parity $a $name rc=$?" >> "$R/arms.txt"
  done
}

# Stage A: four presets at a time, one thread each, all on group 0 (even slots).
pids=()
i=0
for p in "${PRESETS[@]}"; do
  parity_one $(( (i % 4) * 2 )) "$p" &
  pids+=($!)
  i=$((i + 1))
  if (( ${#pids[@]} == 4 )); then wait "${pids[@]}"; pids=(); fi
done
if (( ${#pids[@]} )); then wait "${pids[@]}"; fi
echo "stage A done $(date -Is)" >> "$R/arms.txt"

python3 "$S/strip-compare.py" "$R" > "$R/strip-parity.txt"
touch "$lab_out/DONE"
