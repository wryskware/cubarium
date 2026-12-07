#!/bin/bash
# The merge checks' Godot job (scripts/merge-checks/README.md): the app's extension built at a
# commit in a dedicated worktree, then the app's headless shell test, the quit test and
# cubarium-godot's own lib tests against that one debug build.
#
#   godot-shell.sh build <sha> <outdir>   # labd's CPU-only prebuild: checkout, extension, test binary
#   godot-shell.sh test  <sha> <outdir>   # the GPU phase: shell_test, quit_test, cubarium-godot --lib
#
# labd runs both with cwd = the worktree (submit.py's --godot-tree; the parent's pm-shell tree by
# default). The two phases are separate processes and another job may check out another commit
# between them, so each takes the tree's lock and `test` rebuilds when the tree is not at <sha>.
# Results go to <outdir>: build.log, shell_test.log, quit_test.log, godot-lib.log, result.txt, and
# DONE or FAILED. VRAM-FIT: Godot's own log files go to <outdir>/godot-logs/, never to the player's
# app log folder (it keeps a few rotations, and test runs pushed crash logs out). The app's tests open a Vulkan device: labd's 5090 lane sets
# MESA_VK_DEVICE_SELECT for the GPU phase; the build phase opens none.
set -uo pipefail
stage=$1; sha=$2; out=$3
wt=$PWD
mkdir -p "$out"; rm -f "$out/DONE" "$out/FAILED"
git -C "$wt" rev-parse --git-dir >/dev/null 2>&1 || { echo "cwd $wt is not a worktree" > "$out/FAILED"; exit 9; }
main=$(dirname "$(git -C "$wt" rev-parse --path-format=absolute --git-common-dir)")
exec 9>"$wt/.pm-shell.lock"; flock 9   # the older pm-shell.sh's lock too: one Godot job per tree
stamp="$wt/.merge-checks-built"
# The player's folder is never the tests' folder: Godot puts `user://` under XDG_DATA_HOME, so every
# godot run of this job (the import, shell_test's default saves and settings, the extension's
# pipeline cache, a save on SIGTERM) lands on the build drive instead of in
# ~/.local/share/godot/app_userdata/Cubarium. One folder for all runs keeps the pipeline cache warm.
export XDG_DATA_HOME="${CUBARIUM_CHECK_DATA_HOME:-/build/scratch/merge-checks-godot/data}"
mkdir -p "$XDG_DATA_HOME" || { echo "cannot make $XDG_DATA_HOME" > "$out/FAILED"; exit 9; }
[[ "$XDG_DATA_HOME" == /* && "$XDG_DATA_HOME" != "$HOME/.local/share" ]] \
    || { echo "XDG_DATA_HOME $XDG_DATA_HOME is the player's" > "$out/FAILED"; exit 9; }

build() {
    # Generated, uncommitted inputs the app reads: the fine models, the rig and the fonts.
    for d in fine-voxel-2026-10-23/models frondgrazer-rig-2026-10-24/rig; do
        [[ -d art/gen/runs/$d ]] || { mkdir -p "art/gen/runs/$(dirname "$d")"; cp -a --reflink=auto "$main/art/gen/runs/$d" "art/gen/runs/$d"; }
    done
    mkdir -p game/fonts
    for f in "$main"/game/fonts/*.ttf; do [[ -e game/fonts/$(basename "$f") ]] || cp "$f" game/fonts/; done
    rm -f "$stamp"
    git checkout -q --detach "$sha" || { echo "checkout $sha failed" > "$out/FAILED"; return 7; }
    # The extension (debug), its registration, the building models and the import.
    scripts/build-godot-ext.sh >> "$out/build.log" 2>&1 || { echo "extension build failed" > "$out/FAILED"; return 8; }
    # cubarium-godot's test binary from the same debug build's dependencies, so the GPU phase
    # only runs it.
    cargo nextest run -p cubarium-godot --lib --no-run >> "$out/build.log" 2>&1 \
        || { echo "cubarium-godot test build failed" > "$out/FAILED"; return 8; }
    echo "$sha" > "$stamp"
}

cd "$wt" || exit 9
if [[ $stage == build ]]; then
    build || exit $?
    echo "built $sha" > "$out/result.txt"
    echo done > "$out/DONE"
    exit 0
fi
[[ $stage == test ]] || { echo "unknown stage $stage" > "$out/FAILED"; exit 2; }

if [[ "$(git rev-parse HEAD)" != "$sha" || "$(cat "$stamp" 2>/dev/null)" != "$sha" ]]; then
    echo "tree not at $sha after the prebuild (another job took it): building here" >> "$out/build.log"
    build || exit $?
fi

fail=0
mkdir -p "$out/godot-logs"
timeout 600 godot --headless --log-file "$out/godot-logs/shell_test.log" --path game --script res://tests/shell_test.gd > "$out/shell_test.log" 2>&1
shell_rc=$?; shell_fails=$(grep -c '^FAIL' "$out/shell_test.log"); shell_passes=$(grep -c '^PASS' "$out/shell_test.log")
[[ $shell_rc == 0 && $shell_fails == 0 ]] || fail=1

rm -rf "$out/quit-saves"
timeout 300 godot --headless --log-file "$out/godot-logs/quit_test.log" --path game --script res://tests/quit_test.gd -- \
    --saves "$out/quit-saves" --at running --run-s 3 --timeout 200 > "$out/quit_test.log" 2>&1
quit_rc=$?; quit_fails=$(grep -c '^FAIL' "$out/quit_test.log")
[[ $quit_rc == 0 && $quit_fails == 0 ]] || fail=1
rm -rf "$out/quit-saves"

cargo nextest run -p cubarium-godot --lib --no-fail-fast > "$out/godot-lib.log" 2>&1
lib_rc=$?
[[ $lib_rc == 0 ]] || fail=1

{
    echo "godot checks at $sha"
    echo "shell_test rc=$shell_rc passes=$shell_passes fails=$shell_fails"
    grep '^FAIL' "$out/shell_test.log"
    echo "quit_test (running) rc=$quit_rc: $(grep -E '^QUIT TEST' "$out/quit_test.log" | tail -1)"
    grep '^FAIL' "$out/quit_test.log"
    echo "cubarium-godot --lib rc=$lib_rc: $(grep -E 'Summary' "$out/godot-lib.log" | tail -1)"
} > "$out/result.txt"
if [[ $fail == 0 ]]; then echo done > "$out/DONE"; else cat "$out/result.txt" > "$out/FAILED"; fi
exit $fail
