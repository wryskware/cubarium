#!/bin/sh
# Everything from the bodies to the sheet: rebuild.sh RUN [STAGE ...]  (stages: bodies make glb views close sheet; all
# by default; `game`: the man and the woman alone, bodies to GLBs, for the colonist-body tool's install). Run it as labd jobs from the checkout root, a stage or two a job (each stays under four minutes), e.g.
#   lab quick --name fit-make --threads 4 --mem-gb 10 -- sh art/gen/tools/colonist-fit/rebuild.sh RUN bodies make glb
# RUN: a scratch folder (not under art/ or /tmp).
set -e
here=$(cd "$(dirname "$0")" && pwd)
run=${1:?give a run folder}; shift
stages=${*:-bodies make glb views close sheet}
py() { UV_OFFLINE=1 OPENBLAS_NUM_THREADS=2 PYTHONDONTWRITEBYTECODE=1 \
  timeout 250 uv run --no-project --with scipy --with numpy --with pillow python -B "$@"; }
mkdir -p "$run/bodies" "$run/renders"
for s in $stages; do case $s in
  bodies) for b in man woman; do [ -f "$run/bodies/colonist-body-$b.bones.npz" ] || \
            py "$here/../colonist-body/make.py" "$b" "$run/bodies"; done
          py "$here/bodies.py" "$run" ;;
  make) py "$here/make.py" "$run" ;;
  game) for b in man woman; do [ -f "$run/bodies/colonist-body-$b.bones.npz" ] || \
          py "$here/../colonist-body/make.py" "$b" "$run/bodies"; done
        py "$here/bodies.py" "$run" man woman
        py "$here/make.py" "$run" man woman
        py "$here/glb.py" "$run" man-gen woman-gen ;;
  glb) py "$here/glb.py" "$run" ;;
  views) sh "$here/render.sh" "$run" man-gen woman-gen woman-hand heavy-gen heavy-hand man-092-gen man-108-gen \
           woman-092-gen woman-108-gen ;;
  close) sh "$here/render.sh" "$run" man-gen:close woman-gen:close woman-hand:close heavy-gen:close heavy-hand:close ;;
  sheet) py "$here/sheet.py" "$run" "$run/fit-look-sheet.png" ;;
  *) echo "unknown stage $s"; exit 1 ;;
esac; done
