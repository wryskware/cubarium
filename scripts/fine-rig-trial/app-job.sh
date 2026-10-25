#!/usr/bin/env bash
# FINE-SKIN-APP: one detached 5090 job (labd, submitted by submit-app.sh).
#   app-job.sh JOB_OUT COMMIT RIG_DIR MODELS_DIR ROOT
# A release build; the app mode at 160 x 90 first; then the 10 s 4K film (normal beside fine)
# and the one-pass timing at 4K and 1080 on the founded 512 x 512 world, with nvidia-smi logging
# every process on the 5090 throughout (pmon.log, gpu.csv), joined to each timing's window
# (contention.txt, written even when the capture's checks fail).
# Outputs: ROOT/{smoke/,fine-skin-app-normal-vs-fine.mp4,cost.txt,contention.txt,log.txt}
# DONE in JOB_OUT once everything passed (the capture's herd checks included).
set -euo pipefail
job_out="$1"
expected_commit="$2"
rig_dir="$3"
models_dir="$4"
root="$5"
[[ "$(git rev-parse HEAD)" == "$expected_commit" ]]
mkdir -p "$job_out" "$root"
mon=()
cleanup() {
  rc=$?
  for p in "${mon[@]}"; do kill "$p" 2>/dev/null || true; done
  if (( rc != 0 )); then echo "failed rc=$rc" > "$job_out/FAILED"; fi
}
trap cleanup EXIT
export CARGO_BUILD_JOBS=4
export RAYON_NUM_THREADS=4
args=(--config config/desktop/terrarium-512.toml --rig "$rig_dir" --models "$models_dir")
bin=target/release/examples/fine_voxel_capture
here="$(dirname "$0")"
idx="$(nvidia-smi --query-gpu=index,name --format=csv,noheader | awk -F', ' '/5090/ {print $1; exit}')"
[[ -n "$idx" ]]
cargo build --release -p cubarium --example fine_voxel_capture --features rtx > "$root/build.log" 2>&1
# Small first.
scripts/run-study.py --slot 0 -- "$bin" app-smoke "$root/smoke" "${args[@]}" > "$root/smoke.log" 2>&1
[[ -f "$root/smoke/DONE" ]]
nvidia-smi pmon -i "$idx" -s um -d 1 -o DT > "$root/pmon.log" 2>&1 &
mon+=($!)
nvidia-smi -i "$idx" --query-gpu=timestamp,utilization.gpu,memory.used,memory.total --format=csv,noheader,nounits -lms 500 > "$root/gpu.csv" 2>&1 &
mon+=($!)
nvidia-smi --query-compute-apps=pid,process_name,used_memory --format=csv > "$root/apps-before.csv" 2>&1 || true
capture=0
scripts/run-study.py --slot 0 -- "$bin" app "$root" "${args[@]}" > "$root/capture.log" 2>&1 || capture=$?
for p in "${mon[@]}"; do kill "$p" 2>/dev/null || true; done
mon=()
if [[ -f "$root/rows.csv" && -f "$root/pid.txt" ]]; then
  python3 "$here/contention.py" "$root/rows.csv" "$root/pmon.log" "$root/gpu.csv" "$(cat "$root/pid.txt")" > "$root/contention.txt"
fi
(( capture == 0 ))
[[ -f "$root/DONE" ]]
printf '%s\n' "$root/DONE" > "$job_out/DONE"
