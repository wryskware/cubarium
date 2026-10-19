#!/usr/bin/env bash
# GROUNDCOVER-4 captures, detached through labd (headless only; never a window): build the
# capture example, run the wet pair (grow-in film, meadow/pad/grazed stills) and the dry pair
# (cure -> wake film, dry-season stills) side by side, compose the sheets, copy everything to
# art/gen/runs/groundcover-2026-10-19/ in this worktree, then write DONE.
set -euo pipefail
OUT="$1"
WT=/home/wrysk/wryskware/cubarium/.claude/worktrees/groundcover-4
DEST=$WT/art/gen/runs/groundcover-2026-10-19
cd "$WT"
mkdir -p "$OUT"
cargo build --release -p cubarium --example zz_groundcover_capture > "$OUT/build.log" 2>&1
BIN=$WT/target/release/examples/zz_groundcover_capture
GC_THREADS=4 "$BIN" "$OUT/wet" config/desktop/terrarium-wide.toml config/scenarios/groundcover/wide-field.toml \
    1 4 0,15,30 "120:0.05-30" 2> "$OUT/wet.log" &
wet=$!
GC_THREADS=4 "$BIN" "$OUT/dry" config/scenarios/groundcover/wide-dry-off.toml config/scenarios/groundcover/wide-dry-field.toml \
    1 4 0,30,45,60,90,118,130,145 "120:25-50,116-145" 2> "$OUT/dry.log" &
dry=$!
rc=0
wait $wet || rc=$?
wait $dry || rc=$?
python3 -I "$WT/runs/groundcover-4/compose.py" "$OUT/wet" "$OUT/dry" "$DEST" > "$OUT/compose.log" 2>&1 || rc=$?
mkdir -p "$DEST"
[[ -f $OUT/wet/film.mp4 ]] && cp "$OUT/wet/film.mp4" "$DEST/groundcover-grow-in-main-vs-field.mp4"
[[ -f $OUT/dry/film.mp4 ]] && cp "$OUT/dry/film.mp4" "$DEST/groundcover-cure-wake-main-vs-field.mp4"
cp "$OUT"/wet/regions.txt "$DEST/regions-wet.txt" 2>/dev/null || true
cp "$OUT"/dry/regions.txt "$DEST/regions-dry.txt" 2>/dev/null || true
echo "rc=$rc; outputs in $DEST" > "$OUT/DONE"
exit $rc
