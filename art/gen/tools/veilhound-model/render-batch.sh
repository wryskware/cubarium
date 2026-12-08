#!/bin/sh
set -eu
cd "$(dirname "$0")"
export TMPDIR="$PWD/work/temp" TMP="$PWD/work/temp" TEMP="$PWD/work/temp"
export XDG_CACHE_HOME="$TMPDIR/cache" BLENDER_USER_CONFIG="$TMPDIR/config"
mkdir -p "$TMPDIR"
timeout 270 blender -b -noaudio -t 10 --factory-startup --python-exit-code 2 --python render.py -- "$1" > "$1.log" 2>&1 || { tail -20 "$1.log"; exit 1; }
