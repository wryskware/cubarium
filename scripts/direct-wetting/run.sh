#!/usr/bin/env bash
# DIRECT-WETTING: labd owns these tasks. Serialize this package's cargo invocations,
# then release the build lock before any study/capture; no caller waits on labd.
set -euo pipefail
mode="$1"; tip="$2"; out="$3"; snaprun="$4"; cache="$5"
W="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/../.." && pwd)"
base=d01f7ba624e839c9e184afe3548380ed4291e45a
mkdir -p "$out" "$cache"
exec 9> "$cache/direct-wetting-build.lock"
flock 9
export CARGO_BUILD_JOBS=4
export CUBARIUM_DIRECT_WETTING_TIMING=1
snap() {
  local commit="$1"; local dest="$2"; shift 2
  python3 "$snaprun" --repo "$W" --commit "$commit" --slots "$cache/slots" --slot-count 4 \
    --seed "$W/target" --out "$dest" "$@"
}
case "$mode" in
  checks)
    snap "$tip" "$out/check-snapshot" --profile debug -- bash "$W/scripts/direct-wetting/checks.sh" "$out/readouts"
    cp "$out/readouts/DONE" "$out/DONE"
    exit 0 ;;
  census|parity)
    snap "$tip" "$out/tip" --profile release --artifact voxel_census=release/examples/voxel_census \
      -- cargo build --release -j 4 -p cubarium --example voxel_census
    if [[ "$mode" == parity ]]; then
      snap "$base" "$out/base" --profile release --artifact voxel_census=release/examples/voxel_census \
        -- cargo build --release -j 4 -p cubarium --example voxel_census
    fi ;;
  stills)
    snap "$tip" "$out/tip" --profile release --artifact free_water_capture=release/examples/free_water_capture \
      -- cargo build --release -j 4 -p cubarium --example free_water_capture --features rtx ;;
  probe)
    snap "$tip" "$out/tip" --profile release --artifact reed_site_probe=release/examples/reed_site_probe \
      --artifact wetting_gap_probe=release/examples/wetting_gap_probe \
      -- cargo build --release -j 4 -p cubarium-voxel-sim --example reed_site_probe --example wetting_gap_probe ;;
  *) echo "unknown mode: $mode" >&2; exit 2 ;;
esac
flock -u 9
exec 9>&-
case "$mode" in
  census)
    exec python3 "$W/scripts/founding-fast-b/census.py" --bin "$out/tip/artifact/voxel_census" \
      --c512 "$W/config/desktop/terrarium-512.toml" --wide "$W/config/desktop/terrarium-wide.toml" \
      --study "$W/scripts/run-study.py" --out "$out" ;;
  stills)
    exec bash "$W/scripts/direct-wetting/stills.sh" "$out/tip/artifact/free_water_capture" "$out" ;;
  parity)
    printf 'base=%s\ntip=%s\nboth comparison arms use simulate\n' "$base" "$tip" > "$out/commits.txt"
    exec bash "$W/scripts/reed-habitat/parity.sh" "$out/base/artifact/voxel_census" "$out/tip/artifact/voxel_census" "$out" ;;
  probe)
    for world in wide 512; do
      "$W/scripts/run-study.py" --slot 0 -- "$out/tip/artifact/reed_site_probe" \
        "config=$W/config/desktop/terrarium-$world.toml" seed=1 threads=4 minutes=0 species=umbrellafrond \
        > "$out/$world.txt" 2> "$out/$world.err"
      "$W/scripts/run-study.py" --slot 0 -- "$out/tip/artifact/wetting_gap_probe" \
        "config=$W/config/desktop/terrarium-$world.toml" seed=1 threads=4 \
        > "$out/$world-gap.txt" 2> "$out/$world-gap.err"
    done
    printf 'eligible founder faces: read wide.txt and 512.txt (direct and simulate); root-box gap and stream course: *-gap.txt\n' > "$out/DONE" ;;
esac
