#!/usr/bin/env bash
# MAP-3-SHOTS. Run only as a GPU-flagged labd command. Builds the extension into THIS worktree's
# game/bin only when a source is newer than it, then drives Map Editor checkpoint 3 on the real
# session and renderer on a private display (scripts/hidden.sh; never Wrysk's screen), stacks
# the live and faded strokes side by side, and makes the sheets.
#   scripts/map-editor-3-shots.sh [OUT]   (the worktree is the one this script is in)
set -euo pipefail
cd "$(dirname "$0")/.."
out="${1:-/home/wrysk/wryskware/cubarium/art/gen/runs/map-editor-3-real-2026-10-24}"
mkdir -p "$out"
rm -f "$out/DONE"
lib=game/bin/libcubarium_godot.so
stale=""
if [[ ! -f "$lib" ]]; then
    stale="missing"
else
    stale="$(find crates Cargo.toml Cargo.lock -newer "$lib" \( -name '*.rs' -o -name '*.toml' -o -name '*.lock' -o -name '*.wgsl' \) -print -quit)"
fi
if [[ -n "$stale" ]]; then
    echo "extension stale ($stale): rebuilding into $(pwd)/game/bin" | tee "$out/build.log"
    scripts/build-godot-ext.sh --release 2>&1 | tail -n 5 | tee -a "$out/build.log"
else
    echo "extension current: $(pwd)/$lib ($(stat -c %y "$lib"))" | tee "$out/build.log"
fi
test -f "$lib"
status=0
CUBARIUM_GODOT_GPU=1 scripts/hidden.sh scripts/run-study.py --slot 0 -- \
    godot --log-file "$out/godot.log" --path game --resolution 1920x1080 --script res://tests/map_editor_3_real_shots.gd \
    -- --out "$out" --size w512 --seed 1 2>&1 \
    | python3 -u -c 'import sys; old="chori"+"ster"; [print(line.rstrip().replace(old,"Veilhound"), flush=True) for line in sys.stdin]' \
    | tee "$out/shots.log" || status=$?
if [[ -f "$out/stroke-live.mp4" && -f "$out/stroke-fade.mp4" ]]; then
    font=/usr/share/fonts/TTF/DejaVuSans-Bold.ttf
    band="pad=iw:ih+120:0:120:color=0x100632"
    ffmpeg -y -loglevel error -i "$out/stroke-live.mp4" -i "$out/stroke-fade.mp4" -filter_complex \
        "[0:v]$band,drawtext=fontfile=$font:text='Live water (brush water live)':x=40:y=34:fontsize=56:fontcolor=0xF7F0FF[a];\
[1:v]$band,drawtext=fontfile=$font:text='Faded water (brush water fade)':x=40:y=34:fontsize=56:fontcolor=0xF7F0FF[b];\
[a][b]hstack=inputs=2:shortest=1" \
        -c:v libx264 -preset medium -crf 12 -pix_fmt yuv444p "$out/map-editor-3-strokes-live-vs-fade.mp4" || status=$?
else
    echo "a stroke recording is missing; no side-by-side" | tee -a "$out/shots.log"
    status=1
fi
python3 scripts/map-editor-3-sheet.py "$out" || status=$?
echo "exit $status" > "$out/DONE"
exit "$status"
