#!/usr/bin/env bash
# VH-BRAIN-DEATHS chain (design/handoffs/vh-brain-deaths-2026-10-16.md): the Veilhound's
# two-layer clone on RECLONE-V3's recipe with a fullness mix (founded_fullness=own,0.3), then
# the PG-V3 smoke (voxel-live-train, 2 worlds, 2 generations, a seed-21 check every
# generation) on that clone, then OUT/DONE. Run by labd from config/lab/specs/vh-brain-deaths.toml.
#
#   vh_brain_deaths_chain.sh OUT CLONE_BIN SEARCH_BIN LINEAGE -- CLONE_ARGS... -- SMOKE_ARGS...
#
# The clone writes OUT/clone (its centre: OUT/clone/<lineage>-two-layer.json); the smoke runs
# `SEARCH_BIN voxel-live-train --centre <lineage>=<centre> SMOKE_ARGS... --out OUT/smoke/run`
# with stdout in OUT/smoke/stdout.log (its `# check` lines) and OUT/smoke/run/checks.jsonl.
# A failed stage writes OUT/FAILED with the stage's name and stops; DONE only after both exit 0.
set -euo pipefail
out=$1 clone_bin=$2 search_bin=$3 lineage=$4
shift 4
[[ ${1:-} == -- ]] || { echo "want -- CLONE_ARGS -- SMOKE_ARGS" >&2; exit 2; }
shift
clone_args=()
while [[ $# -gt 0 && $1 != -- ]]; do clone_args+=("$1"); shift; done
[[ ${1:-} == -- ]] || { echo "want -- SMOKE_ARGS after the clone's" >&2; exit 2; }
shift
smoke_args=("$@")
mkdir -p "$out" "$out/smoke"
fail() { echo "$1 $(date -Is)" > "$out/FAILED"; exit 1; }
centre="$out/clone/$lineage-two-layer.json"

echo "clone start $(date -Is)" >> "$out/status"
"$clone_bin" "${clone_args[@]}" "out=$out/clone" > "$out/clone.stdout.log" 2> "$out/clone.stderr.log" || fail clone
[[ -s $centre ]] || fail "clone: no $centre"
echo "clone done $(date -Is)" >> "$out/status"

"$search_bin" voxel-live-train --centre "$lineage=$centre" "${smoke_args[@]}" --out "$out/smoke/run" \
  > "$out/smoke/stdout.log" 2> "$out/smoke/stderr.log" || fail smoke
[[ -s $out/smoke/run/checks.jsonl ]] || fail "smoke: no checks.jsonl"
echo "smoke done $(date -Is)" >> "$out/status"
date -Is > "$out/DONE"
