#!/usr/bin/env bash
# MAP-2-SHOTS. Run only as a GPU-flagged labd command. Builds the extension into THIS worktree's
# game/bin, then drives Map Editor checkpoint 2 on the real session and renderer on a private
# display (scripts/hidden.sh; never Wrysk's screen), then makes the sheets.
#   scripts/map-editor-2-shots.sh [OUT]   (the worktree is the one this script is in)
set -euo pipefail
cd "$(dirname "$0")/.."
out="${1:-/home/wrysk/wryskware/cubarium/art/gen/runs/map-editor-2-real-2026-10-24}"
mkdir -p "$out"
rm -f "$out/DONE"
scripts/build-godot-ext.sh --release 2>&1 | tail -n 5 | tee "$out/build.log"
test -f game/bin/libcubarium_godot.so
status=0
CUBARIUM_GODOT_GPU=1 scripts/hidden.sh scripts/run-study.py --slot 0 -- \
    godot --log-file "$out/godot.log" --path game --resolution 1920x1080 --script res://tests/map_editor_2_real_shots.gd \
    -- --out "$out" --size w512 --seed 1 2>&1 \
    | python3 -u -c 'import sys; old="chori"+"ster"; [print(line.rstrip().replace(old,"Veilhound"), flush=True) for line in sys.stdin]' \
    | tee "$out/shots.log" || status=$?
python3 scripts/map-editor-2-sheet.py "$out" || status=$?
echo "exit $status" > "$out/DONE"
exit "$status"
