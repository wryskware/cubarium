#!/usr/bin/env bash
# Exactly P01's cameras, pixel extent, seed and founding stage, at the same physical scale.
set -euo pipefail
bin="$1"; config="$2"; lab_out="$3"
W="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/../.." && pwd)"
R="$W/art/gen/runs/terrain-ridge-2026-10-23/scarp-comparison"
mkdir -p "$R"
for seed in 1 2; do
  out="$R/seed-$seed"
  mkdir -p "$out"
  "$W/scripts/run-study.py" --slot "$((seed-1))" -- "$bin" "$out" "$config" "$seed" 960 540 > "$out/stdout.log" 2> "$out/stderr.log"
  python3 -I "$W/scripts/terrain-ridge/sheet.py" "$out" > "$out/sheet.log" 2>&1
done
printf 'equal-scale scarp captures complete\n' > "$R/DONE"
cp "$R/DONE" "$lab_out/DONE"
