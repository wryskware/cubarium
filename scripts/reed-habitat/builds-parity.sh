#!/usr/bin/env bash
# REED-HABITAT: one labd task builds the base and tip voxel_census (founding-fast-b/builds.sh) and
# then runs the strip parity with both arms on "simulate" (reed-habitat/parity.sh).
set -uo pipefail
base="$1"; tip="$2"; out="$3"; snaprun="$4"; cache="$5"
S="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
bash "$S/../founding-fast-b/builds.sh" "$base" "$tip" "$out" "$snaprun" "$cache" || { echo "builds failed" > "$out/FAILED"; exit 1; }
rm -f "$out/DONE"   # builds.sh marks its own end; the job is done when parity is
bash "$S/parity.sh" "$out/base/artifact/voxel_census" "$out/tip/artifact/voxel_census" "$out"
