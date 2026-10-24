#!/usr/bin/env bash
# Invoked in labd's pinned snapshot, on the 5090. One bounded evidence chain.
set -euo pipefail
R="$1"
BASE=/build/labd/artifacts/binary_d4ef5243a1a425b33fe19c4fcd16f37cc264537a_x86_64
SAVES=/home/wrysk/wryskware/cubarium/runs/wrap-core-2026-10-23
mkdir -p "$R"
export MESA_VK_DEVICE_SELECT='10de:2b85!'
# The lease and gentle build budget belong to snaprun/labd. Build before touching the GPU.
cargo build --release -p cubarium --features rtx --example far512_capture --example wrap_capture
TIP_FAR=target/release/examples/far512_capture
TIP_WRAP=target/release/examples/wrap_capture
BASE_FAR="${BASE}_far512_capture/far512_capture"
BASE_WRAP="${BASE}_wrap_capture/wrap_capture"
# No simulation is stepped here. Stage one saved world, with its pool confined to one L3.
STUDY=/home/wrysk/wryskware/cubarium/scripts/run-study.py
run() { timeout 2400 "$STUDY" --slot 1 -- "$@"; }
# First touch at <=160x90. Fail here before the 4K runs if staging or formats fail.
for arm in base tip; do
    bin="$BASE_WRAP"; [[ $arm == tip ]] && bin="$TIP_WRAP"
    d="$R/smoke/$arm"; mkdir -p "$d"
    run "$bin" "$d" config/desktop/terrarium-512.toml "$SAVES/torus512/save" 160 90 > "$d/stdout.txt" 2> "$d/stderr.txt"
done
# Tests of the two touched crates, once. Cargo config forces the Vulkan selection even
# when cargo-test's task environment replaces the spec environment on older labd versions.
filter=$(cat scripts/studies/wrap-render-2/cpu-tests.txt)
cargo --config 'env.MESA_VK_DEVICE_SELECT={value="10de:2b85!",force=true}' nextest run -p cubarium-gpu -p cubarium --features cubarium/rtx --no-fail-fast -E "not ($filter)" > "$R/tests.stdout.log" 2> "$R/tests.stderr.log"
# Ring ABA, byte/pixel comparison. Same ring save/config for every arm.
for arm in base tip base2; do
    bin="$BASE_FAR"; [[ $arm == tip ]] && bin="$TIP_FAR"
    d="$R/ring-aba/$arm"; mkdir -p "$d"
    run "$bin" "$d" config/desktop/terrarium.toml "$SAVES/census/base/s1/save" wide 3840 2160 > "$d/stdout.txt" 2> "$d/stderr.txt"
done
python3 - "$R" <<'CHECK'
from pathlib import Path
import sys
from PIL import Image
r=Path(sys.argv[1])/'ring-aba'
base=sorted((r/'base/panels').glob('*.png'))
assert base, 'no ring panels'
lines=[]
for p in base:
    a=Image.open(p).convert('RGBA')
    for arm in ['tip','base2']:
        b=Image.open(r/arm/'panels'/p.name).convert('RGBA')
        assert a.size==b.size and a.tobytes()==b.tobytes(), f'{p.name}: {arm} differs'
        lines.append(f'{p.name}: base vs {arm} PIXEL-IDENTICAL')
(r.parent/'ring-aba.txt').write_text('\n'.join(lines)+'\n')
CHECK
# Whole-world 4K timings against d4ef5243 in ABA, plus normal/seam views; tip adds full zoom.
for arm in base tip base2; do
    bin="$BASE_WRAP"; [[ $arm == tip ]] && bin="$TIP_WRAP"
    d="$R/wrap-4k/$arm"; mkdir -p "$d"
    run "$bin" "$d" config/desktop/terrarium-512.toml "$SAVES/torus512/save" 3840 2160 > "$d/stdout.txt" 2> "$d/stderr.txt"
done
python3 scripts/studies/wrap-render-2/sheets.py "$R"
printf 'GPU tests, ring ABA and torus 4K ABA completed; read tests.stderr.log, ring-aba.txt, wrap-4k/*/wrap.txt and sheets. Strip result: STRIP-DONE.\n' > "$R/DONE"
cp "$R/DONE" "$2/DONE"
