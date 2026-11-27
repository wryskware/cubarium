#!/bin/sh
# ORG-FINE: the whole route for one organism, from its accepted artbook illustration to the sheets
# Wrysk chooses a mesh from (stage 1 of a fine model; nothing here picks a seed):
#
#   art/gen/tools/org_fine.sh NAME [org_fine.py options: --art PNG --head x,y,z --size L,W,H ...]
#
# prep, three TRELLIS.2 meshes one after another on the local ComfyUI (never two at once; a cold
# model load took about 5 minutes a mesh, a warm one under a minute), each seed's fine model,
# today's coarse model in the app's colours, the engine's headless pictures on the RTX 5090, the
# sheets and the .glb files. Writes to $R (default: the main checkout's org-fine run folder).
# An agent bound to short commands runs the stages one at a time instead (org_fine.py's doc).
set -e
cd "$(dirname "$0")/../../.."
NAME=$1
shift
R=${R:-/home/wrysk/wryskware/cubarium/art/gen/runs/org-fine-2026-11-27}
mkdir -p "$R"
cargo build --release -p cubarium --example build_models_r2_capture --example fine_voxel_export --example godot_palette
target/release/examples/godot_palette --write "$R/app-palette.json"
python3 art/gen/tools/org_fine.py "$NAME" prep --run "$R" "$@"
for s in A B C; do
    python3 art/gen/tools/org_fine.py "$NAME" mesh --seed $s --wait 900 --run "$R" "$@"
done
python3 art/gen/tools/org_fine.py "$NAME" model today --app-palette "$R/app-palette.json" --run "$R" "$@"
python3 art/gen/tools/org_fine_sheets.py "$NAME" --run "$R"
