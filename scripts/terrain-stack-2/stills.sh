#!/usr/bin/env bash
# TERRAIN-STACK-2 stills (5080 lane): seeds 1-2 at 512^2, bare, with plants, and after the
# spring has run 1200 ticks; contact sheets with readouts in a header band; the comparison
# beside Flux p1 and the terrarium; round 1 beside round 2 camera by camera.
set -euo pipefail
bin="$1"; lab_out="$2"
W="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/../.." && pwd)"
A=/home/wrysk/wryskware/cubarium/art/gen/runs/terrain-stack-2-2026-10-23
R=/home/wrysk/wryskware/cubarium/runs/terrain-stack-2-2026-10-23
mkdir -p "$A" "$R"
printf 'seed\trender_exit\tsheet_exit\n' > "$R/stills-status.tsv"
failed=0
for seed in 1 2; do
  out="$A/seed-$seed"
  mkdir -p "$out"
  render_rc=0
  sheet_rc=skipped
  "$W/scripts/run-study.py" --slot "$((seed-1))" -- "$bin" "$out" "$W/config/desktop/terrain-stack-512.toml" "$seed" 960 540 1200 \
    > "$R/stills-seed-$seed.stdout.log" 2> "$R/stills-seed-$seed.stderr.log" || render_rc=$?
  if ((render_rc == 0)); then
    sheet_rc=0
    python3 -I "$W/scripts/terrain-stack/sheet.py" "$out" "$seed" "round 2" > "$R/sheet-seed-$seed.log" 2>&1 || sheet_rc=$?
  fi
  printf '%s\t%s\t%s\n' "$seed" "$render_rc" "$sheet_rc" >> "$R/stills-status.tsv"
  if [[ "$render_rc" != 0 || "$sheet_rc" != 0 ]]; then failed=1; fi
done
python3 -I "$W/scripts/terrain-stack-2/compare.py" "$A" > "$R/compare.log" 2>&1 || failed=1
printf 'terrain-stack-2 stills finished; failed=%s; sheets in %s, logs and stills.txt gates in %s\n' "$failed" "$A" "$R" > "$R/stills-DONE"
cp "$R/stills-DONE" "$lab_out/DONE"
exit "$failed"
