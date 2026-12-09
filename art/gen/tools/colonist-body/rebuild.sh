#!/bin/sh
# Make both bodies and install them as game rigs. Run it from anywhere as a labd job, e.g.
#   lab quick --name colonist-body --threads 4 --mem-gb 6 -- sh art/gen/tools/colonist-body/rebuild.sh RUN [DEST]
# RUN: a scratch folder for the GLBs and staging (not under art/ or /tmp); DEST: default assets/fine-rigs/colonist.
set -e
here=$(cd "$(dirname "$0")" && pwd)
run=${1:?give a run folder}
py() { UV_OFFLINE=1 OPENBLAS_NUM_THREADS=2 PYTHONDONTWRITEBYTECODE=1 \
  timeout 250 uv run --no-project --with scipy --with numpy --with pillow python -B "$@"; }
for b in man woman; do py "$here/make.py" "$b" "$run"; done
py "$here/install.py" "$run" ${2:+"$2"}
