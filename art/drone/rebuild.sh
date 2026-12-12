#!/bin/sh
# rebuild.sh RUN [--blank-screen]: the GLB and the FRIG1 folder into RUN. With --blank-screen
# the eye film is lifted off the glass (the game draws the face itself; DRONE-THIRD).
set -eu
export UV_OFFLINE=1 OPENBLAS_NUM_THREADS=1 PYTHONDONTWRITEBYTECODE=1
exec timeout 240 uv run --no-project --with numpy --with scipy --with pillow \
    python -B "$(dirname "$0")/build.py" "${1:?give an output folder}" ${2:-}
