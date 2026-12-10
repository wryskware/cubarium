#!/bin/sh
# Make both bodies, dress them (the colonist-fit tool: the cartographer's shirt, trousers and coat, made on the man and
# generated onto each body) and install them as game rigs. Run it from the checkout root as labd jobs, e.g.
#   lab quick --name colonist-body --threads 4 --mem-gb 6 -- sh art/gen/tools/colonist-body/rebuild.sh RUN bodies
#   lab quick --name colonist-dress --threads 4 --mem-gb 10 -- sh art/gen/tools/colonist-body/rebuild.sh RUN dress [DEST]
# RUN: a scratch folder for the GLBs and staging (not under art/ or /tmp); DEST: default assets/fine-rigs/colonist.
# Stages: bodies (make.py man and woman into RUN/bodies), dress (colonist-fit's game stage, then install.py); both
# by default.
set -e
here=$(cd "$(dirname "$0")" && pwd)
run=${1:?give a run folder}; shift
case ${1:-} in bodies|dress) stages=$1; shift ;; *) stages="bodies dress" ;; esac
py() { UV_OFFLINE=1 OPENBLAS_NUM_THREADS=2 PYTHONDONTWRITEBYTECODE=1 \
  timeout 250 uv run --no-project --with scipy --with numpy --with pillow python -B "$@"; }
for s in $stages; do case $s in
  bodies) for b in man woman; do py "$here/make.py" "$b" "$run/bodies"; done ;;
  dress) sh "$here/../colonist-fit/rebuild.sh" "$run" game
         py "$here/install.py" "$run" ${1:+"$1"} ;;
esac; done
