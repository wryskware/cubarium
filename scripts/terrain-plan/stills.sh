#!/usr/bin/env bash
set -euo pipefail
bin="$1"; lab_out="$2"
W="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/../.." && pwd)"
R="$W/art/gen/runs/terrain-plan-2026-10-23"
cd "$W"
mkdir -p "$R"
printf 'seed\trender_exit\tsheet_exit\n' > "$R/stills-status.tsv"
failed=0
for seed in 1 2; do
  out="$R/seed-$seed"
  mkdir -p "$out"
  render_rc=0
  sheet_rc=skipped
  "$W/scripts/run-study.py" --slot "$((seed-1))" -- "$bin" "$out" "$W/config/desktop/terrain-plan-512.toml" "$seed" 960 540 > "$out/stdout.log" 2> "$out/stderr.log" || render_rc=$?
  if ((render_rc == 0)); then
    sheet_rc=0
    python3 -I "$W/scripts/terrain-plan/sheet.py" "$out" > "$out/sheet.log" 2>&1 || sheet_rc=$?
  fi
  printf '%s\t%s\t%s\n' "$seed" "$render_rc" "$sheet_rc" >> "$R/stills-status.tsv"
  if [[ "$render_rc" != 0 || "$sheet_rc" != 0 ]]; then failed=1; fi
done
printf 'stills finished; failed=%s; read stills-status.tsv and seed-*/stills.txt for gates and stage timings\n' "$failed" > "$R/DONE"
cp "$R/DONE" "$lab_out/DONE"
exit "$failed"
