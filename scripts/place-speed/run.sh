#!/usr/bin/env bash
# One labd task: checks, strip parity, 512² editor base/tip timings and byte comparison.
set -uo pipefail
W="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/../.." && pwd)"
tip="$1"; base="$2"; out="$3"; snaprun="$4"; cache="$5"
mkdir -p "$out" "$cache"
sha256sum "$W"/scripts/place-speed/*.sh "$W"/scripts/place-speed/*.py > "$out/runner.sha256"
export CARGO_BUILD_JOBS=4
export CUBARIUM_THREADS=8
failed=0
record() {
  local name="$1"; shift
  "$@" > "$out/$name.log" 2>&1
  local rc=$?
  printf '%s rc=%s\n' "$name" "$rc" | tee -a "$out/status.txt"
  (( rc == 0 )) || failed=1
  return "$rc"
}
snap() {
  local sha="$1"; local dest="$2"; shift 2
  python3 "$snaprun" --repo "$W" --commit "$sha" --slots "$cache/slots" --slot-count 4 \
    --seed "$W/target" --out "$dest" "$@"
}
# Same build lock as the requested strip parity/check runner, one cargo command at a time.
exec 9> "$cache/raised-lakes-build.lock"
flock 9
record checks snap "$tip" "$out/check-snapshot" --profile debug -- \
  bash "$W/scripts/place-speed/checks.sh" "$out/checks"
for arm in base tip; do
  sha="$base"; [[ "$arm" == tip ]] && sha="$tip"
  record "build-editor-$arm" snap "$sha" "$out/editor-build/$arm" --profile release \
    --artifact place_speed_probe=release/examples/place_speed_probe -- \
    bash "$W/scripts/place-speed/build-probe.sh" \
    "$W/crates/cubarium-voxel-sim/examples/place_speed_probe.rs" "$out/editor-build/$arm"
done
flock -u 9
exec 9>&-
printf 'base=%s\ntip=%s\n' "$base" "$tip" > "$out/commits.txt"
# The standard strip runner includes both direct and simulate pre-rolls, nine presets.
record strip-parity bash "$W/scripts/raised-lakes/run.sh" parity "$tip" "$out/parity" "$snaprun" "$cache" "$base"
# The standard report is informational; enforce its complete 18-arm-pair result here.
if ! grep -qx 'identical: 18/18' "$out/parity/results/report.txt" || \
    grep -Eq 'rc=[1-9][0-9]*' "$out/parity/results/arms.txt"; then
  failed=1
  printf 'strip parity incomplete or different\n' >> "$out/status.txt"
fi
record editor-config-parity cmp "$out/editor-build/base/config.toml" "$out/editor-build/tip/config.toml"
for arm in base tip; do
  record "editor-$arm" timeout 3600 python3 "$W/scripts/run-study.py" --slot 1 -- \
    env CUBARIUM_FOUNDING_PROFILE=1 CUBARIUM_THREADS=8 \
    "$out/editor-build/$arm/artifact/place_speed_probe" "$out/editor/$arm" \
    "$out/editor-build/$arm/config.toml" 8
done
record editor-compare python3 "$W/scripts/place-speed/compare.py" "$out/editor"
if (( failed )); then
  printf 'FAILED: read status.txt, checks/status.txt, parity/results/report.txt, editor-compare.log\n' > "$out/DONE"
  exit 1
fi
printf 'PASS: checks, touched crate tests, 18/18 strip pairs, all editor bytes; read editor-compare.log for timings\n' > "$out/DONE"
