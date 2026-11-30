#!/usr/bin/env bash
# GPU-ROUTE (2026-11-30): the SHAPE of the tick the app runs on the desktop (water on the RTX
# 5090), beside other load: not a clean timing. One labd `command` job (spec in RES/spec.json):
#   prebuild: bash scripts/sim-bench/gpu-route.sh build RES   (CPU only, no GPU slot)
#   argv:     bash scripts/sim-bench/gpu-route.sh run RES     (the 5090 lane, shared)
# cwd is this worktree; its crates/ must equal BASE (main a502e8c4e), checked before the build.
# Arms, one after another, each through scripts/run-study.py --slot 0 (one L3 group), 8 sim
# threads, the World 5 fixture, 400 warm ticks then 1,200 ticks with one record a tick (window=1):
#   gpu_dry, gpu_steady, cpu_dry, cpu_steady, gpu_dry_again (how much the load moved).
# Outputs in RES: arms/<arm>.{cmd,jsonl,err}, arms.tsv (rc, wall, load before/after), load/,
# nvidia-smi/, host.txt, build.log, report.txt (scripts/sim-bench/gpu_route_reduce.py), and DONE
# last (FAILED with the reasons instead when an arm failed or a GPU arm did not run on the GPU).
set -uo pipefail
mode=${1:?usage: gpu-route.sh build|run RES}
RES=${2:?usage: gpu-route.sh build|run RES}
BASE=a502e8c4e
FIX=/home/wrysk/wryskware/cubarium/runs/sim-bench/fixtures/world5-162129
TREE=$(pwd)
BIN_DIR=$RES/bin
mkdir -p "$RES"

fail() { echo "$*" >> "$RES/FAILED"; echo "gpu-route: FAILED: $*" >&2; exit 1; }

if [ "$mode" = build ]; then
    rm -f "$RES/FAILED" "$RES/DONE"
    # The brief's cap: at most 4 build jobs.
    if [ -z "${CARGO_BUILD_JOBS:-}" ] || [ "${CARGO_BUILD_JOBS}" -gt 4 ]; then export CARGO_BUILD_JOBS=4; fi
    git -C "$TREE" diff --quiet "$BASE" -- crates Cargo.toml Cargo.lock \
        || fail "the tree's crates/ differ from $BASE: this bench measures main $BASE"
    {
        echo "tree $TREE head $(git -C "$TREE" rev-parse HEAD) base $BASE (crates/ equal)"
        echo "CARGO_BUILD_JOBS=$CARGO_BUILD_JOBS"; rustc -V; cargo -V
    } > "$RES/build.log"
    cargo build --release --locked -p cubarium --example gpu_water_probe >> "$RES/build.log" 2>&1 \
        || fail "build: see build.log"
    mkdir -p "$BIN_DIR"
    # A copy: the run phase must not depend on the worktree's target staying put.
    cp "$TREE/target/release/examples/gpu_water_probe" "$BIN_DIR/gpu_water_probe" || fail "copy the probe"
    sha256sum "$BIN_DIR/gpu_water_probe" >> "$RES/build.log"
    exit 0
fi

[ "$mode" = run ] || fail "mode $mode: build|run"
BIN=$BIN_DIR/gpu_water_probe
[ -x "$BIN" ] || fail "no probe at $BIN (the prebuild phase did not finish)"
# The RTX 5090 only, never the 5080 (the owner's display card). labd sets both on the lane.
[ "${MESA_VK_DEVICE_SELECT:-}" = '10de:2b85!' ] || fail "MESA_VK_DEVICE_SELECT is '${MESA_VK_DEVICE_SELECT:-}', not the 5090's 10de:2b85!"
[ "${CUBARIUM_GPU:-}" = 5090 ] || fail "CUBARIUM_GPU is '${CUBARIUM_GPU:-}', not 5090"
mkdir -p "$RES/arms" "$RES/load" "$RES/nvidia-smi"
rm -f "$RES/FAILED" "$RES/DONE"

smi() { # $1 = label: the 5090's state and every compute process on it
    {
        date -Is
        nvidia-smi --query-gpu=index,name,pci.bus_id,utilization.gpu,utilization.memory,memory.used,memory.total,temperature.gpu,power.draw,clocks.sm,clocks.mem,pstate --format=csv
        nvidia-smi --query-compute-apps=gpu_bus_id,pid,process_name,used_memory --format=csv
    } > "$RES/nvidia-smi/$1.csv" 2>&1
}
load() { # $1 = label: load average, CPU pressure and the busiest processes
    {
        date -Is; cat /proc/loadavg; cat /proc/pressure/cpu 2>/dev/null
        ps -eo pid,pcpu,rss,comm --sort=-pcpu | head -15
    } > "$RES/load/$1.txt" 2>&1
}

(cd "$FIX" && sha256sum -c --quiet SHA256SUMS) || fail "fixture $FIX does not match its SHA256SUMS"
{
    echo "host $(hostname) started $(date -Is)"
    grep -m1 'model name' /proc/cpuinfo; echo "nproc $(nproc)"; taskset -p $$
    python3 "$TREE/scripts/run-study.py" --list
    echo "MESA_VK_DEVICE_SELECT=$MESA_VK_DEVICE_SELECT CUBARIUM_GPU=$CUBARIUM_GPU CUBARIUM_WATER_GPU=${CUBARIUM_WATER_GPU:-}"
    echo "sched: $(chrt -p $$ 2>&1) nice $(nice)"
    echo "probe $(sha256sum "$BIN")"
} > "$RES/host.txt" 2>&1
smi start; load start

# name backend rain
ARMS="gpu_dry gpu dry
gpu_steady gpu steady
cpu_dry cpu dry
cpu_steady cpu steady
gpu_dry_again gpu dry"
printf 'arm\tbackend\train\trc\twall_s\tloadavg_before\tloadavg_after\n' > "$RES/arms.tsv"
bad=()
while read -r name backend rain; do
    # The CPU arms keep the device shut (the guard's kill switch); the GPU arms ask for it.
    wg=on; [ "$backend" = cpu ] && wg=off
    cmd=(python3 "$TREE/scripts/run-study.py" --slot 0 -- env "CUBARIUM_WATER_GPU=$wg" "$BIN"
         "save=$FIX" "arm=$name" "backend=$backend" "rain=$rain" threads=8 warm_ticks=400 ticks=1200
         window=1 max_wall_s=3600)
    printf '%q ' "${cmd[@]}" > "$RES/arms/$name.cmd"; echo >> "$RES/arms/$name.cmd"
    smi "$name-before"; load "$name-before"
    before=$(cut -d' ' -f1-3 /proc/loadavg); t0=$SECONDS
    "${cmd[@]}" > "$RES/arms/$name.jsonl" 2> "$RES/arms/$name.err"
    rc=$?
    wall=$((SECONDS - t0)); after=$(cut -d' ' -f1-3 /proc/loadavg)
    smi "$name-after"; load "$name-after"
    printf '%s\t%s\t%s\t%s\t%s\t%s\t%s\n' "$name" "$backend" "$rain" "$rc" "$wall" "$before" "$after" >> "$RES/arms.tsv"
    echo "gpu-route: arm $name rc $rc in $wall s" >&2
    [ "$rc" = 0 ] || bad+=("arm $name: rc $rc (arms/$name.err)")
    # serde_json writes keys sorted, so the two fields are matched apart on the summary line.
    if [ "$backend" = gpu ] && ! grep '"kind": *"summary"' "$RES/arms/$name.jsonl" | grep -q '"gpu_off": *false'; then
        bad+=("arm $name: the water did not stay on the GPU (gpu_off, or no summary; arms/$name.err)")
    fi
done <<< "$ARMS"

(cd "$FIX" && sha256sum -c --quiet SHA256SUMS) || bad+=("the fixture changed during the run")
smi end; load end
python3 -I "$TREE/scripts/sim-bench/gpu_route_reduce.py" "$RES" > "$RES/report.txt" 2> "$RES/reduce.err" \
    || bad+=("reduce: see reduce.err")
rm -rf "$BIN_DIR"
if [ ${#bad[@]} -gt 0 ]; then
    printf '%s\n' "${bad[@]}" > "$RES/FAILED"
    exit 1
fi
date -Is > "$RES/DONE"
