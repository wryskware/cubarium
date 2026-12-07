#!/bin/bash
# The merge checks' Godot job (scripts/merge-checks/README.md): the app's extension built at a
# commit, then the app's headless shell test, the quit test and cubarium-godot's own lib tests
# against that one debug build.
#
#   godot-shell.sh build <sha> <outdir>   # the CPU phase: checkout, extension, test binary
#   godot-shell.sh test  <sha> <outdir>   # shell_test, quit_test, cubarium-godot --lib (builds first
#                                         # when the tree is not built at <sha>)
#
# It runs on any host with a card and Godot (LAB-PORTABLE, Wrysk 2026-12-07: "STOP CONFINING JOBS TO A
# SINGLE MACHINE"). submit.py makes it a labd tree job (scripts/lab/README.md "Tree jobs"):
# - on the desktop labd runs it in the dedicated worktree (submit.py's --godot-tree). Other jobs share
#   that tree, so each phase takes its lock and checks out <sha>;
# - elsewhere labd unpacks <sha>'s source archive (no .git) under its root there and links in the fine
#   models and the fonts, which git leaves out. That tree is this commit's alone: no checkout.
# Results go to <outdir> (labd brings a remote run's home): build.log, shell_test.log,
# quit_test.log, godot-lib.log, result.txt, and DONE or FAILED. VRAM-FIT: Godot's own log files go
# to <outdir>/godot-logs/, never to the player's app log folder. The app's tests open a Vulkan
# device: labd sets the card's MESA_VK_DEVICE_SELECT; the build opens none.
set -uo pipefail
stage=$1; sha=$2; out=$3
wt=$PWD
mkdir -p "$out"; rm -f "$out/DONE" "$out/FAILED"
fail_now() { echo "$1" > "$out/FAILED"; echo "$1" >&2; exit "${2:-9}"; }

# Godot itself: GODOT_BIN, else godot or godot4 on PATH. A host without it cannot run this check: say
# so plainly (labd places the job only on hosts that report Godot; this is the backstop).
godot_bin="${GODOT_BIN:-$(command -v godot || command -v godot4 || true)}"
[[ -n "$godot_bin" ]] || fail_now "this host ($(hostname)) has no Godot (no godot or godot4 on PATH, no GODOT_BIN): run the Godot check on a host that has it" 69
export GODOT_BIN="$godot_bin"

if [[ -e "$wt/.git" ]]; then
    # The desktop's dedicated worktree, shared with other Godot jobs.
    mode=worktree
    main=$(dirname "$(git -C "$wt" rev-parse --path-format=absolute --git-common-dir)")
    exec 9>"$wt/.pm-shell.lock"; flock 9   # the older pm-shell.sh's lock too: one Godot job per tree
    # One user folder for every run here keeps the pipeline cache warm (submit.py names it).
    data="${CUBARIUM_CHECK_DATA_HOME:-$main/runs/merge-checks/godot-data}"
else
    # labd's tree of exactly <sha> on another host (snaprun.py, portrun.py).
    mode=commit
    [[ "${LAB_COMMIT:-$sha}" == "$sha" ]] || fail_now "this tree is $LAB_COMMIT, not $sha" 9
    exec 9>"$wt/.godot-check.lock"; flock 9
    # The job's own folder there (the task's outputs sit in it; labd's job folder is removed with it).
    data="$(dirname "$out")/godot-data"
fi
# The player's folder is never the tests' folder: Godot puts `user://` under XDG_DATA_HOME, so every
# godot run of this job (the import, shell_test's default saves and settings, the extension's
# pipeline cache, a save on SIGTERM) lands there instead of in the player's app_userdata.
export XDG_DATA_HOME="$data"
mkdir -p "$XDG_DATA_HOME" || fail_now "cannot make $XDG_DATA_HOME" 9
[[ "$XDG_DATA_HOME" == /* && "$XDG_DATA_HOME" != "$HOME/.local/share" ]] \
    || fail_now "XDG_DATA_HOME $XDG_DATA_HOME is the player's" 9
stamp="$wt/.merge-checks-built"

build() {
    if [[ $mode == worktree ]]; then
        # Generated, uncommitted inputs the app reads: the fine models, the rig and the fonts.
        for d in fine-voxel-2026-10-23/models frondgrazer-rig-2026-10-24/rig; do
            [[ -d art/gen/runs/$d ]] || { mkdir -p "art/gen/runs/$(dirname "$d")"; cp -a --reflink=auto "$main/art/gen/runs/$d" "art/gen/runs/$d"; }
        done
        mkdir -p game/fonts
        for f in "$main"/game/fonts/*.ttf; do [[ -e game/fonts/$(basename "$f") ]] || cp "$f" game/fonts/; done
        rm -f "$stamp"
        git checkout -q --detach "$sha" || { echo "checkout $sha failed" > "$out/FAILED"; return 7; }
    else
        rm -f "$stamp"
        # labd linked these in (submit.py's tree_files); a run without them is not the app's picture.
        ls game/fonts/*.ttf >/dev/null 2>&1 || echo "warning: no fonts in game/fonts on this host" >> "$out/build.log"
    fi
    # The extension (debug), its registration, the building models and the import.
    scripts/build-godot-ext.sh >> "$out/build.log" 2>&1 || { echo "extension build failed" > "$out/FAILED"; return 8; }
    # cubarium-godot's test binary from the same debug build's dependencies, so the test phase
    # only runs it.
    cargo nextest run -p cubarium-godot --lib --no-run >> "$out/build.log" 2>&1 \
        || { echo "cubarium-godot test build failed" > "$out/FAILED"; return 8; }
    echo "$sha" > "$stamp"
}

cd "$wt" || exit 9
echo "godot check on $(hostname) ($mode tree $wt, $("$godot_bin" --version 2>/dev/null | head -1))" >> "$out/build.log"
if [[ $stage == build ]]; then
    build || exit $?
    echo "built $sha" > "$out/result.txt"
    echo done > "$out/DONE"
    exit 0
fi
[[ $stage == test ]] || fail_now "unknown stage $stage" 2

head_now() { if [[ $mode == worktree ]]; then git rev-parse HEAD; else echo "$sha"; fi; }
if [[ "$(head_now)" != "$sha" || "$(cat "$stamp" 2>/dev/null)" != "$sha" ]]; then
    echo "tree not built at $sha here: building" >> "$out/build.log"
    build || exit $?
fi

fail=0
mkdir -p "$out/godot-logs"
timeout 600 "$godot_bin" --headless --log-file "$out/godot-logs/shell_test.log" --path game --script res://tests/shell_test.gd > "$out/shell_test.log" 2>&1
shell_rc=$?; shell_fails=$(grep -c '^FAIL' "$out/shell_test.log"); shell_passes=$(grep -c '^PASS' "$out/shell_test.log")
[[ $shell_rc == 0 && $shell_fails == 0 ]] || fail=1

rm -rf "$out/quit-saves"
timeout 300 "$godot_bin" --headless --log-file "$out/godot-logs/quit_test.log" --path game --script res://tests/quit_test.gd -- \
    --saves "$out/quit-saves" --at running --run-s 3 --timeout 200 > "$out/quit_test.log" 2>&1
quit_rc=$?; quit_fails=$(grep -c '^FAIL' "$out/quit_test.log")
[[ $quit_rc == 0 && $quit_fails == 0 ]] || fail=1
rm -rf "$out/quit-saves"

cargo nextest run -p cubarium-godot --lib --no-fail-fast > "$out/godot-lib.log" 2>&1
lib_rc=$?
[[ $lib_rc == 0 ]] || fail=1

{
    echo "godot checks at $sha on $(hostname)"
    echo "shell_test rc=$shell_rc passes=$shell_passes fails=$shell_fails"
    grep '^FAIL' "$out/shell_test.log"
    echo "quit_test (running) rc=$quit_rc: $(grep -E '^QUIT TEST' "$out/quit_test.log" | tail -1)"
    grep '^FAIL' "$out/quit_test.log"
    echo "cubarium-godot --lib rc=$lib_rc: $(grep -E 'Summary' "$out/godot-lib.log" | tail -1)"
} > "$out/result.txt"
if [[ $fail == 0 ]]; then echo done > "$out/DONE"; else cat "$out/result.txt" > "$out/FAILED"; fi
exit $fail
