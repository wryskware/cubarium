#!/bin/sh
# Rebuild round 2's models, draw them headless on the RTX 5090 and lay out the sheets.
#   art/buildings/run_r2.sh [GROUP ...]     groups: panels close lod camps film (default: all but film)
# Run from the worktree's root after: cargo build --release -p cubarium --example build_models_r2_capture
set -e
R=${R:-/home/wrysk/wryskware/cubarium/art/gen/runs/build-models-r2-2026-11-26}
FIGURE=${FIGURE:-/home/wrysk/wryskware/cubarium/art/gen/runs/colonist-voxel-2026-10-22/botanist-16.vox}
GROUPS_=${*:-panels close lod camps}
python3 art/buildings/build_r2.py "$R/models"
python3 art/buildings/shots_r2.py "$R/models" "$R/shots.json" $GROUPS_
MESA_VK_DEVICE_SELECT='10de:2b85!' timeout 270 target/release/examples/build_models_r2_capture "$R/models" "$R/shots.json" "$FIGURE" "$R/capture" 2>&1 | grep -v shader-inline
python3 art/buildings/sheets_r2.py "$R/models" "$R/capture" "$R"
cp "$R/capture/models.txt" "$R/models-levels.txt"
if [ -f "$R/capture/camp-wood-zoom.mp4" ]; then cp "$R/capture/camp-wood-zoom.mp4" "$R/camp-wood-zoom.mp4"; fi
# the finest level of every model as .glb (cargo build --release -p cubarium --example fine_voxel_export)
if [ -x target/release/examples/fine_voxel_export ]; then
    python3 -c "import json,sys; print(' '.join(n for n in json.load(open(sys.argv[1])) if n != 'ruler'))" "$R/models/models.json" \
        | xargs target/release/examples/fine_voxel_export "$R/models" "$R/glb" > "$R/glb/files.txt"
fi
