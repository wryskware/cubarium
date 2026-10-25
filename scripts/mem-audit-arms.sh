#!/bin/bash
# mem_audit arms (DRIVER-MEM), one after another on one GPU:
#   cold   - empty wgpu pipeline cache and empty NVIDIA shader disk cache;
#   warm   - the same caches, as cold left them (the app's second launch);
#   arena2 - cold again (fresh caches) with glibc held to two malloc arenas.
# Usage: scripts/mem-audit-arms.sh BIN OUT SLOT ARMS SIZE-ARGS...   (ARMS e.g. "cold warm arena2")
# glibc names its own maps (decorate_maps) so SMAPS splits arenas, big allocations and
# everything else (the driver's own mappings) apart.
set -u
bin=$1; out=$2; slot=$3; arms=$4; shift 4
tag=glibc.mem.decorate_maps=1
for arm in $arms; do
    case $arm in
        cold) caches=a; tun=$tag ;;
        warm) caches=a; tun=$tag ;;
        arena2) caches=b; tun=$tag:glibc.malloc.arena_max=2 ;;
        *) echo "unknown arm $arm" >&2; exit 2 ;;
    esac
    mkdir -p "$out/$arm" "$out/cache-$caches/wgpu" "$out/cache-$caches/nv"
    echo "ARM $arm caches=$caches GLIBC_TUNABLES=$tun $(date -Is)"
    GLIBC_TUNABLES=$tun CUBARIUM_RENDER_TIMING=1 \
        CUBARIUM_PIPELINE_CACHE="$out/cache-$caches/wgpu" \
        __GL_SHADER_DISK_CACHE=1 __GL_SHADER_DISK_CACHE_PATH="$out/cache-$caches/nv" \
        __GL_SHADER_DISK_CACHE_SKIP_CLEANUP=1 \
        python3 scripts/run-study.py --slot "$slot" -- "$bin" "$@" \
        >"$out/$arm/stdout.log" 2>"$out/$arm/stderr.log"
    echo "ARM $arm rc=$? $(date -Is)"
done
du -sb "$out"/cache-*/* 2>/dev/null
touch "$out/DONE"
