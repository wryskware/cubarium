#!/usr/bin/env bash
# RECLONE-V3 chain (design/handoffs/reclone-v3-2026-10-15.md): one lineage's two-layer clone
# labelled in the shipped world, then its CHOICE-PROBE on the CALF-ROAM m240 wide saves with
# that clone, then OUT/DONE. Run by labd from config/lab/specs/reclone-v3-{vh,ls}.toml.
#
#   reclone_v3_chain.sh OUT CLONE_BIN PROBE_BIN LINEAGE PROBE_THREADS -- CLONE_ARGS... -- PROBE_ARGS...
#
# The clone writes OUT/clone (its centre: OUT/clone/<lineage>-two-layer.json), the probe
# OUT/probe (its own probe/DONE). A failed stage writes OUT/FAILED with the stage's name and
# stops the chain; DONE is written only after both stages exit 0.
set -euo pipefail
out=$1 clone_bin=$2 probe_bin=$3 lineage=$4 probe_threads=$5
shift 5
[[ ${1:-} == -- ]] || { echo "want -- CLONE_ARGS -- PROBE_ARGS" >&2; exit 2; }
shift
clone_args=()
while [[ $# -gt 0 && $1 != -- ]]; do clone_args+=("$1"); shift; done
[[ ${1:-} == -- ]] || { echo "want -- PROBE_ARGS after the clone's" >&2; exit 2; }
shift
probe_args=("$@")
mkdir -p "$out"
fail() { echo "$1 $(date -Is)" > "$out/FAILED"; exit 1; }
centre="$out/clone/$lineage-two-layer.json"

echo "clone start $(date -Is)" >> "$out/status"
"$clone_bin" "${clone_args[@]}" "out=$out/clone" > "$out/clone.stdout.log" 2> "$out/clone.stderr.log" || fail clone
[[ -s $centre ]] || fail "clone: no $centre"
echo "clone done $(date -Is)" >> "$out/status"

"$probe_bin" "lineage=$lineage" "centre=$centre" "threads=$probe_threads" "${probe_args[@]}" "out=$out/probe" \
  > "$out/probe.stdout.log" 2> "$out/probe.stderr.log" || fail probe
[[ -e $out/probe/DONE ]] || fail "probe: no probe/DONE"
echo "probe done $(date -Is)" >> "$out/status"
date -Is > "$out/DONE"
