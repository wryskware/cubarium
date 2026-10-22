#!/usr/bin/env bash
# Run the live world on this host, as its profile config/hosts/<host>.env says: the
# CPUs the process keeps to (RUN_CPUS, through taskset; the machine's placement lives
# here, not in the program), the arguments (RUN_ARGS) and, if it names one, the state
# directory the world persists in (STATE).
# Extra arguments are forwarded to cubarium. A service's ExecStart calls this.
#
#     scripts/run-live.sh voidrunner
#     scripts/run-live.sh voidrunner --empty
#
# The window it opens is the host's own screen: never run this under an agent on the
# development machine (use scripts/run-voxel.sh, which hides it).
set -euo pipefail
host=${1:?usage: run-live.sh <host> [cubarium args...]}
shift
repo_dir=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)
cd -- "$repo_dir"
# shellcheck source=/dev/null
. "config/hosts/$host.env"
read -r -a args <<<"$RUN_ARGS"
if [ -n "${STATE:-}" ]; then
  mkdir -p "$STATE"
  args+=(--state "$STATE")
fi
# NVIDIA's shader disk cache in a folder of cubarium's own, so other apps' shaders never
# evict cubarium's (its default is shared by every OpenGL/Vulkan app and capped at 1 GB, and
# raising the cap is lost to any app run without it); a launch puts ~7 MB there. An existing
# __GL_SHADER_DISK_CACHE_PATH is kept.
export __GL_SHADER_DISK_CACHE_PATH="${__GL_SHADER_DISK_CACHE_PATH:-${XDG_CACHE_HOME:-$HOME/.cache}/cubarium/nvidia}"
mkdir -p -- "$__GL_SHADER_DISK_CACHE_PATH"
cmd=("$repo_dir/target/release/cubarium" "${args[@]}" "$@")
if [ -n "${RUN_CPUS:-}" ]; then
  exec taskset -c "$RUN_CPUS" "${cmd[@]}"
fi
exec "${cmd[@]}"
