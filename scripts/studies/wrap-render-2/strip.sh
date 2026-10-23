#!/usr/bin/env bash
# WRAP-CORE ring-unchanged evidence and the torus preset's first founding, one labd job, chained.
#   $1 base voxel_census (main 095797ee), $2 tip voxel_census (wrap-core), $3 labd {out}.
# Stage A, strip parity: every shipped strip preset founded + 1 sim minute at threads=1 (serial,
#   so deterministic), base / tip / base again, saved at minute 1: world.bin, flora.bin, fauna.bin
#   and the per-minute CSV compared byte for byte (compare.py). base vs base2 says whether the run
#   is deterministic at all; base vs tip is the parity.
# Stage B, a save written by main loaded by the tip: base's terrarium save (stage A) loaded by
#   base and by tip, 1 more minute, saved at minute 2; the tip's stderr names the topology it loaded.
# Stage C, the torus preset: tip founds config/desktop/terrarium-512.toml (512x128x512, torus) and
#   runs 5 sim minutes (8 threads, its own L3 group), saved at minute 5.
# Stage D, the ring census: config/desktop/terrarium.toml, seeds 1-8 x 60 sim minutes, arms base,
#   tip, base2 (threads=4 each, four at a time across both L3 groups), saved at minute 60.
# Then compare.py writes report.txt; DONE last.
set -eu
base="$1"; tip="$2"; lab_out="$3"
R=${R_OUT:?set R_OUT}
STAGES=A
W=/home/wrysk/wryskware/cubarium/.claude/worktrees/wrap-render-2
STUDY=/home/wrysk/wryskware/cubarium/scripts/run-study.py
S=/home/wrysk/wryskware/cubarium/.claude/worktrees/wrap-render-2/scripts/studies/wrap-render-2
mkdir -p "$R"
cd /home/wrysk/wryskware/cubarium
{
  echo "base $base sha256 $(sha256sum "$base" | cut -c1-16)"
  echo "tip  $tip sha256 $(sha256sum "$tip" | cut -c1-16)"
  date -Is
} > "$R/arms.txt"
if cmp -s "$base" "$tip"; then echo "ARMS IDENTICAL" >> "$R/arms.txt"; touch "$R/DONE" "$lab_out/DONE"; exit 1; fi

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

# Stage C runs beside stage A (8 threads on group 1; stage A's serial runs on group 0).
torus_pid=
if [[ $STAGES == *C* ]]; then (
  d="$R/torus512"; mkdir -p "$d"
  timeout 7200 "$STUDY" --slot 1 -- "$tip" 0.09 config="$W/config/desktop/terrarium-512.toml" seed=1 threads=8 \
    save="$d/save" save_min=5 > "$d/census.csv" 2> "$d/census.err"
  echo "torus512 rc=$?" >> "$R/arms.txt"
) &
torus_pid=$!
fi

# Stage A: four presets at a time, one thread each, all on group 0 (even slots).
pids=()
i=0
for p in "${PRESETS[@]}"; do
  parity_one $(( (i % 4) * 2 )) "$p" &
  pids+=($!)
  i=$((i + 1))
  if (( ${#pids[@]} == 4 )); then wait "${pids[@]}"; pids=(); fi
done
(( ${#pids[@]} )) && wait "${pids[@]}"
echo "stage A done $(date -Is)" >> "$R/arms.txt"

python3 -I "$S/compare.py" "$R" > "$R/report.txt"
python3 - "$R/report.txt" <<'CHECK'
import sys
assert 'identical: base=base2 9/9, base=tip 9/9' in open(sys.argv[1]).read(), 'strip parity failed; read report.txt'
CHECK
printf 'all nine strip presets identical in ABA\n' > "$R/STRIP-DONE"
touch "$lab_out/DONE"
