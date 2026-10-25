#!/usr/bin/env bash
set -euo pipefail
bin="$1"; lab_out="$2"
W="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/../.." && pwd)"
R="$W/art/gen/runs/terrain-scarp-2026-10-23/timing"
mkdir -p "$R"
printf 'seed\texit_code\n' > "$R/seed-status.tsv"
failed=0
for seed in 1 2; do
  rc=0
  "$W/scripts/run-study.py" --slot "$((seed-1))" -- "$bin" "$seed" "$W/config/desktop/terrain-scarp-512.toml" > "$R/seed-$seed.log" 2>&1 || rc=$?
  if ((rc == 0)); then
    python3 - "$R/seed-$seed.log" <<'PY' >> "$R/seed-$seed.log" 2>&1 || rc=$?
from pathlib import Path
import re
import sys
log = Path(sys.argv[1]).read_text()
match = re.search(r'\btotal_s=([0-9.]+)', log)
cost_pass = match is not None and float(match[1]) <= 45.0
walk_pass = 'walk_gate=true' in log
print(f'provisional_45s_geometry_and_static_walk_gate={cost_pass} walk_gate={walk_pass}')
if not cost_pass or not walk_pass:
    raise SystemExit(1)
PY
  fi
  printf '%s\t%s\n' "$seed" "$rc" >> "$R/seed-status.tsv"
  if ((rc != 0)); then failed=1; fi
done
printf 'geometry timing finished; failed=%s; read seed-status.tsv and seed-*.log\n' "$failed" > "$R/DONE"
cp "$R/DONE" "$lab_out/DONE"
exit "$failed"
