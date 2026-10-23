#!/usr/bin/env bash
set -euo pipefail
bin="$1"; lab_out="$2"
W="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/../.." && pwd)"
R="$W/art/gen/runs/terrain-plan-2026-10-23/timing"
mkdir -p "$R"
for seed in 1 2; do
  "$W/scripts/run-study.py" --slot "$((seed-1))" -- "$bin" "$seed" > "$R/seed-$seed.log" 2>&1
done
printf 'geometry timing complete; read seed-1.log and seed-2.log\n' > "$R/DONE"
cp "$R/DONE" "$lab_out/DONE"
