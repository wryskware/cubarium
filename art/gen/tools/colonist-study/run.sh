#!/bin/sh
set -eu
here=$(dirname "$0")
out=$1
shift
export UV_OFFLINE=1 OPENBLAS_NUM_THREADS=1 PYTHONDONTWRITEBYTECODE=1
run_python() {
    uv run --no-project --with scipy --with numpy --with pillow python -B "$@"
}
for ratio in A B C; do
    BODY_DONOR=man run_python "$here/study.py" "$out" man "$ratio" --hair crop "$@"
    BODY_DONOR=woman run_python "$here/study.py" "$out" woman "$ratio" --hair bun "$@"
done
run_python "$here/plate.py" "$out"
run_python "$here/check.py" "$out" "$@"
