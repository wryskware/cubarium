#!/bin/sh
# install.sh RUN: the blank-screen FRIG1 folder of a build (`rebuild.sh RUN --blank-screen`)
# installed as the game's drone rig, assets/fine-rigs/drone/ (the game reads nothing in art/).
set -eu
run="${1:?give the build's output folder}"
here="$(cd "$(dirname "$0")" && pwd)"
dest="$here/../../assets/fine-rigs/drone"
grep -q '"blank_screen": true' "$run/rig/skin.json" || { echo "install.sh: $run is not a blank-screen build" >&2; exit 1; }
mkdir -p "$dest"
rm -f "$dest"/*
cp "$run/rig/rig.json" "$run/rig/skin.json" "$run/rig"/drone-*.bin "$dest/"
ls -l "$dest"
