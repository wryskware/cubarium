#!/usr/bin/env bash
# One detached 5090 job: remaining RTX tests, bounded smoke, then transition pairs.
# Art direction: design/art-direction/Cubarium_Art_Direction_v0.1.md; trial colours unchanged.
set -euo pipefail
job_out="$1"
expected_commit="$2"
run_root=/home/wrysk/wryskware/cubarium/art/gen/runs/fine-lod-transition-2026-10-24
trial_root=/home/wrysk/wryskware/cubarium/art/gen/runs/fine-voxel-2026-10-23
[[ "$(git rev-parse HEAD)" == "$expected_commit" ]]
mkdir -p "$run_root" "$job_out"
trap 'rc=$?; if (( rc != 0 )); then echo "failed rc=$rc" > "$job_out/FAILED"; fi' EXIT
export CARGO_BUILD_JOBS=4
export RAYON_NUM_THREADS=4
# Local checks and CPU tests passed before submit. One cargo invocation at a time;
# all targets are confined to this worker's seeded target.
cargo nextest run -p cubarium-gpu --features rtx --test-threads 1 -E 'not (test(/^fine::tests::/) | test(/^wgpu_backend::render_core::fine::tests::/))' > "$run_root/gpu-tests.log" 2>&1
cargo build --release -p cubarium --example fine_voxel_capture --features rtx > "$run_root/build.log" 2>&1
args=(--config config/desktop/terrarium-wide.toml --save fresh --models "$trial_root/models" --fennec "$trial_root/fennec/vox/fennec-seed1-128.vox")
scripts/run-study.py --slot 0 -- target/release/examples/fine_voxel_capture transitions-smoke "$run_root/smoke" "${args[@]}" > "$run_root/smoke.log" 2>&1
scripts/run-study.py --slot 0 -- target/release/examples/fine_voxel_capture transitions "$run_root/capture" "${args[@]}" --n 300 --seconds 24 > "$run_root/capture.log" 2>&1
# The capture writes its own DONE only after both encoders and fade checks succeed.
[[ -f "$run_root/capture/DONE" ]]
printf '%s\n' "zoom and pan pairs complete at $expected_commit" > "$run_root/DONE"
printf '%s\n' "$run_root/DONE" > "$job_out/DONE"
