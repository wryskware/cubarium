#!/usr/bin/env bash
# TERRAIN-STACK-5 stills (5080 lane): seeds 1-2 at 512², 32 m tall with landmarks, bare, with
# plants, and after the tarn's feed has run 2400 ticks; contact sheets with readouts in a
# header band; the comparison beside Flux p1 and the terrarium; round 4 beside round 5 camera
# by camera. Then the cost arms: round 4's land (no landmarks) at 16 m and at 32 m, seed 1,
# for the GPU memory and founding time of the taller world. Every run under a 16 GB cap.
set -euo pipefail
bin="$1"; lab_out="$2"
W="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/../.." && pwd)"
A=/home/wrysk/wryskware/cubarium/art/gen/runs/terrain-stack-5-2026-10-24
R=/home/wrysk/wryskware/cubarium/runs/terrain-stack-5-2026-10-24
mkdir -p "$A" "$R"
printf 'seed\trender_exit\tsheet_exit\n' > "$R/stills-status.tsv"
failed=0
for seed in 1 2; do
  out="$A/seed-$seed"
  mkdir -p "$out"
  render_rc=0
  sheet_rc=skipped
  "$W/scripts/terrain-stack-5/cap.sh" "$W/scripts/run-study.py" --slot "$((seed-1))" -- "$bin" "$out" "$W/config/desktop/terrain-stack-512.toml" "$seed" 960 540 2400 \
    > "$R/stills-seed-$seed.stdout.log" 2> "$R/stills-seed-$seed.stderr.log" || render_rc=$?
  if ((render_rc == 0)); then
    sheet_rc=0
    python3 -I "$W/scripts/terrain-stack-5/sheet.py" "$out" "$seed" "round 5" > "$R/sheet-seed-$seed.log" 2>&1 || sheet_rc=$?
  fi
  printf '%s\t%s\t%s\n' "$seed" "$render_rc" "$sheet_rc" >> "$R/stills-status.tsv"
  if [[ "$render_rc" != 0 || "$sheet_rc" != 0 ]]; then failed=1; fi
done
python3 -I "$W/scripts/terrain-stack-5/compare.py" "$A" > "$R/compare.log" 2>&1 || failed=1
# Cost arms: one flow tick (the founding, the stills' pack and the GPU memory are what count).
for arm in h128-round4 h256-round4; do
  out="$A/cost/$arm"
  mkdir -p "$out"
  rc=0
  "$W/scripts/terrain-stack-5/cap.sh" "$W/scripts/run-study.py" --slot 0 -- "$bin" "$out" "$W/scripts/terrain-stack-5/cost-$arm.toml" 1 320 180 1 \
    > "$R/cost-$arm.stdout.log" 2> "$R/cost-$arm.stderr.log" || rc=$?
  printf 'cost-%s\t%s\t-\n' "$arm" "$rc" >> "$R/stills-status.tsv"
  if ((rc != 0)); then failed=1; fi
done
python3 -I - "$A" > "$A/cost/gpu-memory.txt" 2>&1 <<'PY' || failed=1
import re, sys
from pathlib import Path
A = Path(sys.argv[1])
for name, root in (("16 m, round 4 land", A / "cost/h128-round4"), ("32 m, round 4 land", A / "cost/h256-round4"), ("32 m, round 5 (seed-1 stills)", A / "seed-1")):
    t = (root / "stills.txt").read_text() if (root / "stills.txt").exists() else ""
    found = re.search(r"founding_s=([0-9.]+)", t)
    mem = re.search(r"gpu_memory[^\n]*\n(?:[^\n]*\n){0,13}", t)
    print(f"== {name}: founding_s={found[1] if found else '?'}")
    print(mem[0] if mem else "(no gpu_memory line)")
PY
printf 'terrain-stack-5 stills finished; failed=%s; sheets in %s, logs and stills.txt gates in %s\n' "$failed" "$A" "$R" > "$R/stills-DONE"
cp "$R/stills-DONE" "$lab_out/DONE"
exit "$failed"
