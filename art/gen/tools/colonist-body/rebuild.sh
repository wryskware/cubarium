#!/bin/sh
# Build the approved compact bodies and fit their field kit. Run through labd at the checkout root.
#   lab quick --name colonist-body --threads 1 --mem-gb 3 -- sh art/gen/tools/colonist-body/rebuild.sh RUN [DEST]
# Pass 'bodies' or 'dress' after RUN to run one stage. With both stages or dress alone, DEST
# defaults to assets/fine-rigs/colonist. Give a scratch destination to inspect a fitting first.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
studio="$here/../colonist-study"
run=${1:?give a scratch folder}
shift
case ${1:-} in
  bodies|dress) stages=$1; shift ;;
  *) stages="bodies dress" ;;
esac
run_colonist_tool() {
    UV_OFFLINE=1 OPENBLAS_NUM_THREADS=1 PYTHONDONTWRITEBYTECODE=1 \
        timeout 250 uv run --no-project --with scipy --with numpy --with pillow python -B "$@"
}
for stage in $stages; do
    case "$stage" in
        bodies) run_colonist_tool "$studio/models.py" "$run" ;;
        dress) run_colonist_tool "$studio/install.py" "$run" --dress \
                   --dest "${1:-$here/../../../../assets/fine-rigs/colonist}" ;;
    esac
done
