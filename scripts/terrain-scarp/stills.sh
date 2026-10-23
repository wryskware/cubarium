#!/usr/bin/env bash
# P01 fixed cameras and water stage, including a same-seed torus translation.
set -euo pipefail
bin="$1"; lab_out="$2"
W="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/../.." && pwd)"
R="$W/art/gen/runs/terrain-scarp-2026-10-23"
cd "$W"
mkdir -p "$R"
printf 'seed\tvariant\trender_exit\tsheet_exit\tmechanical_gate_exit\n' > "$R/stills-status.tsv"
failed=0
slot=0
for entry in 1:seed-1 2:seed-2 1:seed-1-translated; do
  seed="${entry%%:*}"
  name="${entry#*:}"
  out="$R/$name"
  mkdir -p "$out"
  config="$W/config/desktop/terrain-scarp-512.toml"
  if [[ "$name" == *-translated ]]; then
    # Whole-voxel shift of the entire recipe (same layout/detail/geology seed).
    cp "$config" "$out/config.toml"
    printf '\n[world.landform.plan]\norigin_m = [32.0, 28.0]\n' >> "$out/config.toml"
    config="$out/config.toml"
  fi
  render_rc=0; sheet_rc=skipped; gate_rc=skipped
  "$W/scripts/run-study.py" --slot "$slot" -- "$bin" "$out" "$config" "$seed" 960 540 > "$out/stdout.log" 2> "$out/stderr.log" || render_rc=$?
  if ((render_rc == 0)); then
    sheet_rc=0; gate_rc=0
    python3 -I "$W/scripts/terrain-scarp/sheet.py" "$out" > "$out/sheet.log" 2>&1 || sheet_rc=$?
    python3 - "$out/stills.txt" <<'PY' || gate_rc=$?
from pathlib import Path
import sys
log = Path(sys.argv[1]).read_text()
if 'walk_gate=true' not in log or 'settled_water_gate=true' not in log:
    raise SystemExit('mechanical gate failed; requested seed retained with all views')
PY
  fi
  printf '%s\t%s\t%s\t%s\t%s\n' "$seed" "$name" "$render_rc" "$sheet_rc" "$gate_rc" >> "$R/stills-status.tsv"
  if [[ "$render_rc" != 0 || "$sheet_rc" != 0 || "$gate_rc" != 0 ]]; then failed=1; fi
  slot=$((slot+1))
done
printf 'stills finished; failed=%s; inspect seed-*/{bare,populated}-sheet.png, stills.txt, stderr.log and stills-status.tsv\n' "$failed" > "$R/DONE"
cp "$R/DONE" "$lab_out/DONE"
exit "$failed"
