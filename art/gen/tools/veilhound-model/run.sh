#!/bin/sh
# Rebuild the five Veilhound models and their registered review sheets.
set -eu
cd "$(dirname "$0")"
export VEILHOUND_PER_WORLD=16 PYTHONDONTWRITEBYTECODE=1 OPENBLAS_NUM_THREADS=1
export TMPDIR="$PWD/work/temp" TMP="$PWD/work/temp" TEMP="$PWD/work/temp"
export XDG_CACHE_HOME="$TMPDIR/cache" BLENDER_USER_CONFIG="$TMPDIR/config"
mkdir -p "$TMPDIR"
timeout 270 python3 build.py
timeout 270 python3 standing.py jobs
timeout 270 python3 portrait.py trace
timeout 270 python3 portrait.py evaluate
timeout 270 python3 review.py jobs
timeout 270 python3 sheets.py jobs
for group in model mane face individuals game body-0 body-1 body-2 portrait-0 portrait-1 portrait-2 portrait-3 portrait-4 portrait-5 portrait-front; do
    ./render-batch.sh "work/jobs-$group.json"
done
timeout 270 python3 standing.py score
timeout 270 python3 sheets.py compose
timeout 270 python3 review.py
timeout 270 python3 verify.py
timeout 270 python3 veilhound-audit.py
