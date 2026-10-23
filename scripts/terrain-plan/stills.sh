#!/usr/bin/env bash
set -euo pipefail
bin="$1"; lab_out="$2"
W="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/../.." && pwd)"
R="$W/art/gen/runs/terrain-plan-2026-10-23"
cd "$W"
for seed in 1 2; do
  out="$R/seed-$seed"
  mkdir -p "$out"
  "$W/scripts/run-study.py" --slot "$((seed-1))" -- "$bin" "$out" "$W/config/desktop/terrain-plan-512.toml" "$seed" 960 540 > "$out/stdout.log" 2> "$out/stderr.log"
  python3 -I "$W/scripts/terrain-plan/sheet.py" "$out"
done
printf 'stills and labelled sheets complete; read seed-*/stills.txt for gates and stage timings\n' > "$R/DONE"
cp "$R/DONE" "$lab_out/DONE"
