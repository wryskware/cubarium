#!/usr/bin/env bash
set -euo pipefail
bin="$1"; lab_out="$2"
W="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/../.." && pwd)"
R="$W/art/gen/runs/terrain-plan-2026-10-23/timing"
mkdir -p "$R"
printf 'seed\texit_code\n' > "$R/seed-status.tsv"
failed=0
for seed in 1 2; do
  rc=0
  "$W/scripts/run-study.py" --slot "$((seed-1))" -- "$bin" "$seed" > "$R/seed-$seed.log" 2>&1 || rc=$?
  printf '%s\t%s\n' "$seed" "$rc" >> "$R/seed-status.tsv"
  if ((rc != 0)); then failed=1; fi
done
printf 'geometry timing finished; failed=%s; read seed-status.tsv and seed-*.log\n' "$failed" > "$R/DONE"
cp "$R/DONE" "$lab_out/DONE"
exit "$failed"
