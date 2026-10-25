#!/usr/bin/env bash
# LIVE-APP: one 5090 job (labd; submitted by submit-live-app.sh), the build done before GPU
# admission by its prebuild (live-app-job.sh build). LIVE-WARM-2: two GPU phases, labd's
# LAB-TIMING: `run` (the GPU tests, the smoke, the films and the switch) shares the 5090;
# `timing` (the one-pass timing rows alone, `--only timing`) has it to itself afterwards.
#   live-app-job.sh build                                     the release capture and the GPU test binaries
#   live-app-job.sh run JOB_OUT COMMIT RIG_DIR MODELS_DIR ROOT
#   live-app-job.sh timing JOB_OUT COMMIT RIG_DIR MODELS_DIR ROOT
# run: the fine GPU tests (the device's LIVE voxels against the CPU reference, the style switch
# in the core, SKIN's), the app mode at 160 x 90, then the 10 s 4K film (SKIN beside LIVE at
# normal) and the switch film on the founded 512 x 512 world (capture.log, log.txt, FILMS-DONE).
# timing: the one-pass timing at 4K and 1080, with nvidia-smi logging every process on the 5090
# throughout (pmon.log, gpu.csv), joined to each timing's window (contention.txt, written even
# when the capture fails; timing.log, timing-log.txt, cost.txt).
# Outputs: ROOT/{gpu-tests.log,smoke/,live-app-skin-vs-live.mp4,live-app-switch.mp4,cost.txt,contention.txt,log.txt,timing-log.txt}
# DONE in JOB_OUT once everything passed (the capture's per-frame checks included).
set -euo pipefail
export CARGO_BUILD_JOBS=4
export RAYON_NUM_THREADS=4
tests=(-p cubarium-gpu --features rtx)
filter='test(/fine/) | test(/skin/)'
if [[ "$1" == build ]]; then
  cargo build --release -p cubarium --example fine_voxel_capture --features rtx
  cargo nextest run "${tests[@]}" --no-run
  exit 0
fi
phase="$1"
[[ "$phase" == run || "$phase" == timing ]]
job_out="$2"
expected_commit="$3"
rig_dir="$4"
models_dir="$5"
root="$6"
[[ "$(git rev-parse HEAD)" == "$expected_commit" ]]
mkdir -p "$job_out" "$root"
mon=()
cleanup() {
  rc=$?
  for p in "${mon[@]}"; do kill "$p" 2>/dev/null || true; done
  if (( rc != 0 )); then echo "failed rc=$rc" > "$job_out/FAILED"; fi
}
trap cleanup EXIT
args=(--config config/desktop/terrarium-512.toml --rig "$rig_dir" --models "$models_dir")
bin=target/release/examples/fine_voxel_capture
here="$(dirname "$0")"
idx="$(nvidia-smi --query-gpu=index,name --format=csv,noheader | awk -F', ' '/5090/ {print $1; exit}')"
[[ -n "$idx" ]]
[[ -x "$bin" ]]
if [[ "$phase" == timing ]]; then
  # Exclusive: the timing rows alone, with every process on the 5090 logged and joined to
  # each row's window (contention.txt).
  nvidia-smi pmon -i "$idx" -s um -d 1 -o DT > "$root/pmon.log" 2>&1 &
  mon+=($!)
  nvidia-smi -i "$idx" --query-gpu=timestamp,utilization.gpu,memory.used,memory.total --format=csv,noheader,nounits -lms 500 > "$root/gpu.csv" 2>&1 &
  mon+=($!)
  nvidia-smi --query-compute-apps=pid,process_name,used_memory --format=csv > "$root/apps-before.csv" 2>&1 || true
  capture=0
  scripts/run-study.py --slot 0 -- "$bin" app "$root" "${args[@]}" --only timing > "$root/timing.log" 2>&1 || capture=$?
  for p in "${mon[@]}"; do kill "$p" 2>/dev/null || true; done
  mon=()
  if [[ -f "$root/rows.csv" && -f "$root/pid.txt" ]]; then
    python3 "$here/contention.py" "$root/rows.csv" "$root/pmon.log" "$root/gpu.csv" "$(cat "$root/pid.txt")" > "$root/contention.txt"
  fi
  (( capture == 0 || capture == 139 ))
  [[ -f "$root/DONE" ]]
  printf '%s\n' "$root/DONE" > "$job_out/DONE"
  exit 0
fi
# The GPU tests, then small first.
cargo nextest run "${tests[@]}" --test-threads 1 -E "$filter" > "$root/gpu-tests.log" 2>&1
# A run that ends before main's background RTX water compile can die in the driver at exit
# (SIGSEGV, rc 139; told colony-sim 10-25): its own DONE marker is what says it finished.
scripts/run-study.py --slot 0 -- "$bin" app-smoke "$root/smoke" "${args[@]}" > "$root/smoke.log" 2>&1 || true
[[ -f "$root/smoke/DONE" ]]
# Shared: the films and the switch (no timing rows; the timing phase follows, exclusive).
capture=0
scripts/run-study.py --slot 0 -- "$bin" app "$root" "${args[@]}" --only films > "$root/capture.log" 2>&1 || capture=$?
(( capture == 0 || capture == 139 ))
[[ -f "$root/FILMS-DONE" ]]
