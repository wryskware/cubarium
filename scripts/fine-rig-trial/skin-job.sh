#!/usr/bin/env bash
# FINE-RIG trial, Arm SKIN: one detached 5090 job (labd, submitted by submit-skin.sh).
#   skin-job.sh JOB_OUT COMMIT smoke|full RIG_DIR
# smoke: the fine GPU tests, a release build, then 160 x 90 skin smokes of the synthetic rig and
#        of RIG_DIR (art/gen/runs/fine-rig-trial-2026-10-24/skin-smoke/{synthetic,rig}).
# full:  a release build, the 160 x 90 smoke of RIG_DIR, then the 4K shots and cost
#        (art/gen/runs/fine-rig-trial-2026-10-24/skin/: walk.mp4 graze.mp4 herd.mp4 cost.txt).
# DONE in JOB_OUT once everything passed.
set -euo pipefail
job_out="$1"
expected_commit="$2"
mode="$3"
rig_dir="$4"
root=/home/wrysk/wryskware/cubarium/art/gen/runs/fine-rig-trial-2026-10-24
[[ "$(git rev-parse HEAD)" == "$expected_commit" ]]
mkdir -p "$job_out" "$root"
trap 'rc=$?; if (( rc != 0 )); then echo "failed rc=$rc" > "$job_out/FAILED"; fi' EXIT
export CARGO_BUILD_JOBS=4
export RAYON_NUM_THREADS=4
args=(--config config/desktop/terrarium-wide.toml --save fresh)
bin=target/release/examples/fine_voxel_capture
if [[ "$mode" == smoke ]]; then
  out="$root/skin-smoke"
  mkdir -p "$out"
  cargo nextest run -p cubarium-gpu --features rtx --test-threads 1 -E 'test(/fine/) | test(/skin/)' > "$out/gpu-tests.log" 2>&1
  cargo build --release -p cubarium --example fine_voxel_capture --features rtx > "$out/build.log" 2>&1
  "$bin" synthetic-rig "$out/synthetic-rig" > "$out/synthetic-rig.log" 2>&1
  scripts/run-study.py --slot 0 -- "$bin" skin-smoke "$out/synthetic" "${args[@]}" --rig "$out/synthetic-rig" > "$out/synthetic.log" 2>&1
  [[ -f "$out/synthetic/DONE" ]]
  scripts/run-study.py --slot 0 -- "$bin" skin-smoke "$out/rig" "${args[@]}" --rig "$rig_dir" > "$out/rig.log" 2>&1
  [[ -f "$out/rig/DONE" ]]
  printf '%s\n' "skin smokes complete at $expected_commit" > "$out/DONE"
else
  out="$root/skin"
  mkdir -p "$out"
  cargo build --release -p cubarium --example fine_voxel_capture --features rtx > "$out/build.log" 2>&1
  scripts/run-study.py --slot 0 -- "$bin" skin-smoke "$out/smoke" "${args[@]}" --rig "$rig_dir" > "$out/smoke.log" 2>&1
  [[ -f "$out/smoke/DONE" ]]
  scripts/run-study.py --slot 0 -- "$bin" skin "$out" "${args[@]}" --rig "$rig_dir" --n 300 > "$out/capture.log" 2>&1
  [[ -f "$out/DONE" ]]
fi
printf '%s\n' "$out/DONE" > "$job_out/DONE"
