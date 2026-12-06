#!/usr/bin/env bash
# Run the Cubarium app (game/) on the display's GPU and this host's run CPUs.
#
# GPU: Godot on the first GPU the Vulkan driver lists (`--gpu-index 0`, the display's on the
# desktop; CUBARIUM_GODOT_GPU overrides) through its Wayland driver where there is one (the
# project asks for it too; under X11 through XWayland Godot took the 5090). The world's
# renderer follows whatever GPU Godot is on. Agents' hidden captures on Xvfb
# (scripts/hidden.sh without --hyprland): the 5080 cannot present there, so use
# CUBARIUM_GODOT_GPU=1 (the 5090); --hyprland works on the default.
#
# CPUs: a person's run keeps to the CPUs this host's profile names, as scripts/run-voxel.sh
# does (RUN_CPUS in config/hosts/$(hostname).env: the V-cache chiplet on the desktop;
# CUBARIUM_CPUS overrides, CUBARIUM_CPUS= runs unpinned). Every thread Godot and the
# extension start inherits it. An agent's run (CLAUDECODE=1 or CODEX_*) inherits the
# agent's own CPUs.
#
# Extra arguments go to Godot.
set -euo pipefail
repo_dir=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)
godot_bin=${GODOT_BIN:-$(command -v godot || command -v godot4)}
# A hybrid laptop lists its integrated GPU first: the host's profile may name the index of the
# card to use (GODOT_GPU in config/hosts/$(hostname).env; CUBARIUM_GODOT_GPU still overrides).
host_gpu=""
[ -f "$repo_dir/config/hosts/$(hostname).env" ] && host_gpu=$(. "$repo_dir/config/hosts/$(hostname).env"; echo "${GODOT_GPU:-}")
args=(--path "$repo_dir/game" --gpu-index "${CUBARIUM_GODOT_GPU:-${host_gpu:-0}}")
[[ -n "${WAYLAND_DISPLAY:-}" ]] && args+=(--display-driver wayland)

agent=0
[ "${CLAUDECODE:-}" = 1 ] && agent=1
env | grep -q '^CODEX_' && agent=1
cpus=""
profile="$repo_dir/config/hosts/$(hostname).env"
if [ "$agent" = 0 ] && [ -f "$profile" ]; then
  cpus=$(. "$profile"; echo "${RUN_CPUS:-}")
fi
cpus=${CUBARIUM_CPUS-$cpus}

# NVIDIA's shader disk cache in a folder of cubarium's own, so other apps' shaders never
# evict cubarium's (its default is shared by every OpenGL/Vulkan app and capped at 1 GB, and
# raising the cap is lost to any app run without it); a launch puts ~7 MB there. An existing
# __GL_SHADER_DISK_CACHE_PATH is kept.
export __GL_SHADER_DISK_CACHE_PATH="${__GL_SHADER_DISK_CACHE_PATH:-${XDG_CACHE_HOME:-$HOME/.cache}/cubarium/nvidia}"
mkdir -p -- "$__GL_SHADER_DISK_CACHE_PATH"
# MODELS-WORLD: the colony's building models, made when missing or older than their sources.
"$repo_dir/scripts/make-building-models.sh" \
    || echo "warning: the building models were not made; buildings keep today's picture" >&2
# The played game runs under the process name "cubarium-game" (a link to Godot), so priority
# rules and process lists can tell it from headless Godot jobs and from the `cubarium` sim
# binary (config/ananicy/90-cubarium-game.rules). An agent's run keeps Godot's own name.
if [ "$agent" = 0 ]; then
  link_dir="${XDG_CACHE_HOME:-$HOME/.cache}/cubarium/bin"
  mkdir -p -- "$link_dir" && ln -sfn -- "$godot_bin" "$link_dir/cubarium-game" && godot_bin="$link_dir/cubarium-game"
fi
cmd=("$godot_bin" "${args[@]}" "$@")
[ -n "$cpus" ] && cmd=(taskset -c "$cpus" "${cmd[@]}")
exec "${cmd[@]}"
