#!/usr/bin/env bash
set -euo pipefail
bin="$1"; lab_out="$2"
W="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/../.." && pwd)"
R="$W/art/gen/runs/terrain-massif-2026-10-23/timing"
mkdir -p "$R"
printf 'seed\texit_code\n' > "$R/seed-status.tsv"
failed=0
for seed in 1 2; do
  rc=0
  "$W/scripts/run-study.py" --slot "$((seed-1))" -- "$bin" "$seed" "$W/config/desktop/terrain-massif-512.toml" > "$R/seed-$seed.log" 2>&1 || rc=$?
  printf '%s\t%s\n' "$seed" "$rc" >> "$R/seed-status.tsv"
  if ((rc != 0)); then failed=1; fi
done
python3 - "$R" <<'PYTIMING' || failed=1
import re,sys
from pathlib import Path
root=Path(sys.argv[1]); failed=False; lines=[]
for seed in (1,2):
    text=(root/f'seed-{seed}.log').read_text()
    found=re.search(r'total_s=([0-9.]+)',text)
    seconds=float(found[1]) if found else float('inf')
    passed=seconds<=45.0 and 'walk_gate=true' in text
    lines.append(f'seed={seed} geometry_plus_static_walk_s={seconds} ceiling_s=45 gate={passed}')
    failed |= not passed
(root/'gates.txt').write_text('\n'.join(lines)+'\n')
raise SystemExit(int(failed))
PYTIMING
printf 'geometry timing finished; failed=%s; read seed-status.tsv and seed-*.log\n' "$failed" > "$R/DONE"
cp "$R/DONE" "$lab_out/DONE"
exit "$failed"
