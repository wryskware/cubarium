#!/bin/sh
# Called from the repo root. Keep Blender scratch separate from the user's settings.
set -eu
here=$(dirname "$0")
tmp="$1/.render"
mkdir -p "$tmp/runtime"
export TMPDIR="$tmp" TEMP="$tmp" TMP="$tmp"
export XDG_CACHE_HOME="$tmp/cache" XDG_CONFIG_HOME="$tmp/config" XDG_DATA_HOME="$tmp/data"
export XDG_RUNTIME_DIR="$tmp/runtime" BLENDER_USER_RESOURCES="$tmp/blender"
export PYTHONDONTWRITEBYTECODE=1 OPENBLAS_NUM_THREADS=1 OMP_NUM_THREADS=4
export CUBARIUM_HIDDEN_SCREEN=1024x768
scripts/hidden.sh blender -b -noaudio --factory-startup -t 4 --python-exit-code 1 \
    --python "$here/turns.py" -- "$@"
