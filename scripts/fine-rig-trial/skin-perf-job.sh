#!/usr/bin/env bash
# FINE-SKIN-PERF: one detached 5090 job (labd, submitted by submit-skin-perf.sh).
#   skin-perf-job.sh JOB_OUT COMMIT RIG_DIR
# A release build; the perf mode at a 24th the size first (kernels at <= 160 x 90); then the
# whole-frame matrix, probes and film at full size, with nvidia-smi logging every process on
# the 5090 throughout (pmon.log, gpu.csv), joined to each measurement's window (contention.txt).
# Outputs: art/gen/runs/fine-skin-perf-2026-10-24/{smoke/,cost.txt,contention.txt,herd-4px-vs-8px.mp4,...}
# DONE in JOB_OUT once everything passed.
set -euo pipefail
job_out="$1"
expected_commit="$2"
rig_dir="$3"
root=/home/wrysk/wryskware/cubarium/art/gen/runs/fine-skin-perf-2026-10-24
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
args=(--config config/desktop/terrarium-wide.toml --save fresh --rig "$rig_dir" --n 300)
bin=target/release/examples/fine_voxel_capture
here="$(dirname "$0")"
idx="$(nvidia-smi --query-gpu=index,name --format=csv,noheader | awk -F', ' '/5090/ {print $1; exit}')"
[[ -n "$idx" ]]
cargo build --release -p cubarium --example fine_voxel_capture --features rtx > "$root/build.log" 2>&1
# Small first.
scripts/run-study.py --slot 0 -- "$bin" skin-perf-smoke "$root/smoke" "${args[@]}" > "$root/smoke.log" 2>&1
[[ -f "$root/smoke/DONE" ]]
# The 5090's other processes while we measure.
nvidia-smi pmon -i "$idx" -s um -d 1 -o DT > "$root/pmon.log" 2>&1 &
mon+=($!)
nvidia-smi -i "$idx" --query-gpu=timestamp,utilization.gpu,memory.used,memory.total --format=csv,noheader,nounits -lms 500 > "$root/gpu.csv" 2>&1 &
mon+=($!)
nvidia-smi --query-compute-apps=pid,process_name,used_memory --format=csv > "$root/apps-before.csv" 2>&1 || true
scripts/run-study.py --slot 0 -- "$bin" skin-perf "$root" "${args[@]}" > "$root/capture.log" 2>&1
[[ -f "$root/DONE" ]]
for p in "${mon[@]}"; do kill "$p" 2>/dev/null || true; done
mon=()
python3 "$here/contention.py" "$root/rows.csv" "$root/pmon.log" "$root/gpu.csv" "$(cat "$root/pid.txt")" > "$root/contention.txt"
printf '%s\n' "$root/DONE" > "$job_out/DONE"
