#!/usr/bin/env bash
# TERRAIN-STACK-5: static geometry + walk timing and the sheet readouts for seeds 1-2 of every planned map
# type (the stack, 32 m tall, and the four older ones); top maps for the stack; every run capped at 16 GB.
set -euo pipefail
bin="$1"; png="$2"; logs="$3"
W="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/../.." && pwd)"
mkdir -p "$png" "$logs"
printf 'map\tseed\texit\n' > "$logs/status.tsv"
failed=0
for map in stack massif crater ridge scarp; do
  for seed in 1 2; do
    rc=0
    extra=()
    if [[ "$map" == stack ]]; then extra=("$png/stack-seed-$seed-top.png"); fi
    "$W/scripts/terrain-stack-5/cap.sh" "$W/scripts/run-study.py" --slot "$((seed-1))" -- "$bin" "$seed" "$W/config/desktop/terrain-$map-512.toml" "${extra[@]}" \
      > "$logs/$map-seed-$seed.log" 2>&1 || rc=$?
    printf '%s\t%s\t%s\n' "$map" "$seed" "$rc" >> "$logs/status.tsv"
    if ((rc != 0)); then failed=1; fi
  done
done
python3 -I - "$logs" "$png" <<'PY' || failed=1
import re, sys
from pathlib import Path
logs, png = Path(sys.argv[1]), Path(sys.argv[2])
rows = ["map\tseed\tgeometry_plus_static_s\twalk_gate\tlargest_round_x\tlargest_round_z\treadouts\tmass_routes"]
for map_ in ("stack", "massif", "crater", "ridge", "scarp"):
    for seed in (1, 2):
        t = (logs / f"{map_}-seed-{seed}.log").read_text()
        g = lambda pat: (re.search(pat, t) or [None, "-"])[1]
        rows.append("\t".join([map_, str(seed), g(r"total_s=([0-9.]+)"), g(r"walk_gate=(\w+)"),
                               g(r"largest_component .*round_x=(\w+)"), g(r"largest_component .*round_z=(\w+)"),
                               g(r"readouts: ([^\n]+)"), g(r"mass_routes=(\S+)")]))
(png / "readouts.tsv").write_text("\n".join(rows) + "\n")
print("\n".join(rows))
PY
printf 'geometry readouts finished; failed=%s\n' "$failed" > "$logs/DONE"
exit "$failed"
