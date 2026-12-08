#!/usr/bin/env bash
# nextest setup script (.config/nextest.toml `scripts.setup.gpu-shader-cache`), RENDER-PAR 2026-12-07.
#
# Every test process on this machine shares one driver shader cache of its own, big enough for the
# whole render check, so a device test finds the pipelines an earlier run (any tree, any commit
# whose shader is unchanged) compiled, instead of compiling them again. Measured on one render-core
# test: 39.5 s with an empty cache, 3.3 s with a warm one.
#
# Why its own folder: the drivers' default caches (~/.cache/nvidia, ~/.cache/mesa_shader_cache) are
# shared with the app and every other program and capped at about 1 GB; the desktop's was full
# (1019 MB), so the check's pipelines were evicted before the next run could use them, and any
# program with the default cap trims a shared folder back to it.
#
# A variable the caller set already is left as it is (a cold-cache experiment keeps its folder).
# CUBARIUM_TEST_SHADER_CACHE moves the folder; the size cap is CUBARIUM_TEST_SHADER_CACHE_GB.
set -eu
: "${NEXTEST_ENV:?run by nextest as a setup script}"
home=${XDG_CACHE_HOME:-${HOME:+$HOME/.cache}}
base=${CUBARIUM_TEST_SHADER_CACHE:-${home:+$home/cubarium-test-shaders}}
[ -n "$base" ] || exit 0          # nowhere to keep it: the drivers' defaults stand

gb=${CUBARIUM_TEST_SHADER_CACHE_GB:-8}
mkdir -p "$base/nvidia" "$base/mesa"
put() { [ -n "${!1+x}" ] || printf '%s=%s\n' "$1" "$2" >> "$NEXTEST_ENV"; }
put __GL_SHADER_DISK_CACHE_PATH "$base/nvidia"            # NVIDIA's cache, in bytes
put __GL_SHADER_DISK_CACHE_SIZE "$((gb * 1024 * 1024 * 1024))"
put MESA_SHADER_CACHE_DIR "$base/mesa"                     # RADV (eidolon's card)
put MESA_SHADER_CACHE_MAX_SIZE "${gb}G"
# RENDER-FAST: wgpu's pipeline cache (the renderer's own file, `pipeline_cache.rs`) in the same folder,
# never the app's (~/.cache/cubarium/pipeline-cache, which the app tests used to share and grow).
mkdir -p "$base/wgpu"
put CUBARIUM_PIPELINE_CACHE "$base/wgpu"
