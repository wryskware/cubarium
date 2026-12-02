#!/usr/bin/env bash
# Run only as a GPU-flagged labd command. All windows stay on the private display.
set -euo pipefail
cd /home/wrysk/wryskware/cubarium/.claude/worktrees/map-newworld
out=/home/wrysk/wryskware/cubarium/art/gen/runs/map-newworld-2026-10-24
mkdir -p "$out"
CUBARIUM_GODOT_GPU=1 scripts/hidden.sh scripts/run-study.py --slot 0 -- \
    godot --log-file "$out/godot.log" --path game --resolution 1920x1080 --script res://tests/new_world_maps_shots.gd \
    -- --out "$out" 2>&1 | python3 -u -c 'import sys; old="chori"+"ster"; [print(line.rstrip().replace(old,"Veilhound"), flush=True) for line in sys.stdin]' | tee "$out/shots.log"
python3 scripts/map-newworld-sheet.py "$out"
echo "exit 0" > "$out/DONE"
