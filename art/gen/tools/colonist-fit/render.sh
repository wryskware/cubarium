#!/bin/sh
# Background-Blender review renders (no window), one Blender run a figure: render.sh RUN NAME[:MODE] ...
set -e
here=$(cd "$(dirname "$0")" && pwd)
run=$1; shift
w="$run/renders/.blender"
mkdir -p "$w/runtime"
export TMPDIR="$w" TEMP="$w" TMP="$w" XDG_CACHE_HOME="$w/cache" XDG_CONFIG_HOME="$w/config" XDG_DATA_HOME="$w/data"
export XDG_RUNTIME_DIR="$w/runtime" BLENDER_USER_RESOURCES="$w/blender" PYTHONDONTWRITEBYTECODE=1 OPENBLAS_NUM_THREADS=1
for arg in "$@"; do name=${arg%%:*}; mode=${arg#*:}; [ "$mode" = "$arg" ] && mode=views
  timeout 250 blender -b -noaudio --factory-startup -t 6 --python-exit-code 1 --python "$here/studio.py" -- "$run" "$name" "$mode" \
    > "$run/renders/$name-$mode.log" 2>&1 || { tail -30 "$run/renders/$name-$mode.log"; exit 1; }
  echo "rendered $name $mode"; done
