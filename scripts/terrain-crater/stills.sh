#!/usr/bin/env bash
set -euo pipefail
bin="$1"; lab_out="$2"
W="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/../.." && pwd)"
R="$W/art/gen/runs/terrain-crater-2026-10-23"
cd "$W"
mkdir -p "$R"
printf 'seed\trender_exit\tsheet_exit\n' > "$R/stills-status.tsv"
failed=0
for seed in 1 2; do
  out="$R/seed-$seed"
  mkdir -p "$out"
  render_rc=0
  sheet_rc=skipped
  "$W/scripts/run-study.py" --slot "$((seed-1))" -- "$bin" "$out" "$W/config/desktop/terrain-crater-512.toml" "$seed" 960 540 > "$out/stdout.log" 2> "$out/stderr.log" || render_rc=$?
  if ((render_rc == 0)); then
    sheet_rc=0
    python3 -I "$W/scripts/terrain-crater/sheet.py" "$out" > "$out/sheet.log" 2>&1 || sheet_rc=$?
  fi
  printf '%s\t%s\t%s\n' "$seed" "$render_rc" "$sheet_rc" >> "$R/stills-status.tsv"
  if [[ "$render_rc" != 0 || "$sheet_rc" != 0 ]]; then failed=1; fi
done
# Same layout seed, translated by half a period plus one voxel in both axes.
translated="$R/translated-config.toml"
python3 - "$W/config/desktop/terrain-crater-512.toml" "$translated" <<'PYCONFIG'
import sys,tomllib
from pathlib import Path
source=Path(sys.argv[1]); text=source.read_text(); c=tomllib.loads(text)['world']
shift=[(c[axis]/2+1)*c['voxel_m'] for axis in ('width','depth')]
Path(sys.argv[2]).write_text(text+f"\n[world.landform.plan]\norigin_m = {shift}\n")
PYCONFIG
out="$R/seed-1-translated"
mkdir -p "$out"
render_rc=0; sheet_rc=skipped
"$W/scripts/run-study.py" --slot 0 -- "$bin" "$out" "$translated" 1 960 540 > "$out/stdout.log" 2> "$out/stderr.log" || render_rc=$?
if ((render_rc == 0)); then
  sheet_rc=0
  python3 -I "$W/scripts/terrain-crater/sheet.py" "$out" > "$out/sheet.log" 2>&1 || sheet_rc=$?
fi
printf '%s\t%s\t%s\n' 1-translated "$render_rc" "$sheet_rc" >> "$R/stills-status.tsv"
if [[ "$render_rc" != 0 || "$sheet_rc" != 0 ]]; then failed=1; fi
python3 - "$R" <<'PYGATES' || failed=1
import re,sys
from pathlib import Path
root=Path(sys.argv[1]); failed=False; lines=[]
for name in ('seed-1','seed-2','seed-1-translated'):
    p=root/name/'stills.txt'
    text=p.read_text() if p.exists() else ''
    good=all(gate in text for gate in ('accepted=true','walk_gate=true','settled_water_gate=true'))
    lines.append(f'{name} founding_water_and_walk_gates={good}')
    failed |= not good
(root/'gates.txt').write_text('\n'.join(lines)+'\n')
raise SystemExit(int(failed))
PYGATES
printf 'stills finished; failed=%s; read stills-status.tsv and seed-*/stills.txt for gates and stage timings\n' "$failed" > "$R/DONE"
cp "$R/DONE" "$lab_out/DONE"
exit "$failed"
