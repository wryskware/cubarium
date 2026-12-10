#!/bin/sh
set -eu
export UV_OFFLINE=1 OPENBLAS_NUM_THREADS=1 PYTHONDONTWRITEBYTECODE=1
exec timeout 240 uv run --no-project --with numpy --with scipy --with pillow \
    python -B "$(dirname "$0")/build.py" "${1:?give an output folder}"
