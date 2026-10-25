#!/usr/bin/env bash
# Measurement first: baseline 1355c3c7, unchanged tip, then diagnostic counts.
# Every renderer is headless and pinned separately; the launcher can use both L3s.
set -euo pipefail
out=${1:?lab output}
root=$(pwd -P)
R=/home/wrysk/wryskware/cubarium/runs/fixed-walk-2026-10-23
base=1355c3c7
tip=${2:?pinned tip commit}
scratch=$root/.fixed-walk-lab
stage=initializing
export CARGO_BUILD_JOBS=4 CUBARIUM_GPU=5090 MESA_VK_DEVICE_SELECT=10de:2b85!
unset CUBARIUM_WALK_DIAG CUBARIUM_SHADER_INLINE
mkdir -p "$R"
finish() {
    local rc=$?
    trap - EXIT
    printf 'rc=%s stage=%s base=%s tip=%s\n' "$rc" "$stage" "$base" "$tip" > "$R/DONE"
    cp "$R/DONE" "$out/DONE"
    if [[ -d $scratch && -f $scratch/OWNED ]]; then rm -rf "$scratch"; fi
    if [[ -d $R/bin ]]; then rm -rf "$R/bin"; fi
    exit "$rc"
}
trap finish EXIT
[[ $(git rev-parse HEAD) == "$tip" ]]
git diff --quiet "$tip" -- crates scripts/fixed-walk
[[ ! -e $scratch ]]
mkdir -p "$scratch/main" "$R/bin" "$R/spec" "$R/cli" "$R/counts"
touch "$scratch/OWNED"
printf 'base=%s\ntip=%s\n' "$(git rev-parse "$base")" "$tip" > "$R/commits.txt"

# Reuse the existing target in place. The baseline sources are a temporary child of
# this worktree, so the target's ownership guard accepts them. No target is copied.
stage=baseline-build
git archive "$base" Cargo.toml Cargo.lock crates vendor game/data | tar -x -C "$scratch/main"  # game/data: include_str! in cubarium-session
ln -s "$root/assets" "$scratch/main/assets"
ln -s "$root/config" "$scratch/main/config"
cp crates/cubarium/examples/fixed_walk_probe.rs "$scratch/main/crates/cubarium/examples/"
cargo_bounded() {
    local log=$1; shift
    local rc=0
    for attempt in 1 2 3; do
        timeout 270 cargo "$@" >> "$R/$log" 2>&1 && return 0 || rc=$?
        [[ $rc == 124 ]] || return "$rc"
        printf 'incremental build timeout, attempt %s/3\n' "$attempt" >> "$R/$log"
    done
    return "$rc"
}
save_bins() {
    local label=$1
    for name in voxel_specimens fixed_walk_probe; do
        objcopy --strip-debug "$root/target/release/examples/$name" "$R/bin/$label-$name"
    done
}
# Cargo fingerprints collide between these two source roots in the shared target.
# Refresh a common GPU source before EVERY switch: changing only BUILD_REV rebuilds
# the host, which can otherwise link the other tree's GPU crate (no diagnostics).
stage=counter-smoke-build
touch crates/cubarium-gpu/src/lib.rs
CUBARIUM_BUILD_REV="${tip:0:8}" cargo_bounded build-smoke.log build --release -p cubarium --example fixed_walk_probe
rg -aFq 'CUBARIUM_WALK_DIAG' target/release/examples/fixed_walk_probe
mkdir -p "$R/smoke"
python3 - "$R/smoke/present.toml" <<'PY'
from pathlib import Path
import re, sys
top = Path('config/desktop/terrarium.toml').read_text().split('[world]', 1)[0]
Path(sys.argv[1]).write_text(re.sub(r'^px_per_voxel\s*=.*$', 'px_per_voxel = 7', top, flags=re.M))
PY
stage=counter-smoke
timeout 270 env CUBARIUM_WALK_DIAG=1 XDG_CACHE_HOME="$R/smoke/cache" \
    CUBARIUM_PIPELINE_CACHE="$R/smoke/pipelines" __GL_SHADER_DISK_CACHE_PATH="$R/smoke/nv" \
    scripts/run-study.py --slot 0 -- target/release/examples/fixed_walk_probe \
    --present "$R/smoke/present.toml" --screen 1920x1080 --zoom 1 --seconds 5 \
    > "$R/smoke/run.log" 2>&1
python3 - "$R/smoke/run.log" > "$R/smoke/check.txt" <<'PY'
from pathlib import Path
import re, sys
text = Path(sys.argv[1]).read_text()
projection = re.search(r'^fixed-walk-probe: screen=.*raster=(\d+x\d+) zoom=1 s=(\d+) ', text, re.M)
if projection is None:
    raise RuntimeError('smoke: no lit projection')
raster, scale = projection.groups()
samples = re.findall(rf'^walk-diag: raster={raster} s={scale} .*pixels=(\d+) steps=(\d+) ', text, re.M)
if not samples or not all(int(pixels) > 0 and int(steps) > 0 for pixels, steps in samples):
    raise RuntimeError('smoke: no nonzero walk counters for the lit projection')
print(f'smoke: PASS raster={raster} s={scale} samples={len(samples)}')
PY
rm -rf "$R/smoke/cache" "$R/smoke/pipelines" "$R/smoke/nv"

stage=baseline-build
touch "$scratch/main/crates/cubarium-gpu/src/lib.rs"
CUBARIUM_BUILD_REV="$base" CARGO_TARGET_DIR="$root/target" cargo_bounded build-main.log build --manifest-path "$scratch/main/Cargo.toml" \
    --release -p cubarium --example voxel_specimens --example fixed_walk_probe
save_bins main
stage=tip-build
touch crates/cubarium-gpu/src/lib.rs
CUBARIUM_BUILD_REV="${tip:0:8}" cargo_bounded build-tip.log build --release -p cubarium --example voxel_specimens --example fixed_walk_probe
save_bins tip
# Refuse another silent baseline reuse before spending time on pictures/counts.
for label in main tip; do
    for name in voxel_specimens fixed_walk_probe; do
        if rg -aFq 'CUBARIUM_WALK_DIAG' "$R/bin/$label-$name"; then
            [[ $label == tip ]]
        else
            [[ $label == main ]]
        fi
    done
done

stage=checks
cargo_bounded check.log check --workspace --all-targets
cargo_bounded check-rtx.log check --workspace --all-targets --features cubarium/rtx
cargo_bounded test-build-gpu.log test -p cubarium-gpu --lib --test it --no-run
cargo_bounded test-build-host.log test -p cubarium --lib --no-run
timeout 270 cargo nextest run -p cubarium-gpu --lib --test it \
    -E '(kind(test) & test(/^shader_inline::/) & !test(/^shader_inline::subject::/)) | (kind(lib) & (test(/walk_diag/) | test(/inline_tests/) | test(/inline_spirv_tests/)))' \
    > "$R/tests-gpu.log" 2>&1
timeout 270 cargo nextest run -p cubarium --lib detail_crop_covers_the_fitted_screen_when_aspects_differ \
    > "$R/tests-host.log" 2>&1

stage=environment
GI=$(nvidia-smi --query-gpu=index,name --format=csv,noheader | awk -F', ' '/5090/{print $1; exit}')
[[ -n $GI ]]
{ date -Is; hostname; nvidia-smi; } > "$R/environment.txt"
slot=0
idle() {
    local path=$1
    { nvidia-smi -i "$GI" --query-gpu=utilization.gpu,pstate,clocks.sm,temperature.gpu --format=csv,noheader
      nvidia-smi -i "$GI" --query-compute-apps=pid,process_name,used_memory --format=csv,noheader
      nvidia-smi -i "$GI"
    } > "$path"
}
specimen() {
    local tag=$1 label=$2 diag=$3
    local dir=$R/spec/$tag
    mkdir -p "$dir"
    idle "$dir/idle.txt"
    timeout 270 env CUBARIUM_WALK_DIAG="$diag" XDG_CACHE_HOME="$dir/cache" \
        CUBARIUM_PIPELINE_CACHE="$dir/pipelines" __GL_SHADER_DISK_CACHE_PATH="$dir/nv" \
        scripts/run-study.py --slot "$slot" -- "$R/bin/$label-voxel_specimens" "$dir/strip.png" --gpu --px 7 --lit \
        > "$dir/run.log" 2>&1
    slot=$((slot + 1))
    find "$dir" -name 'strip-*.png' -delete
    rm -rf "$dir/cache" "$dir/pipelines" "$dir/nv"
}
stage=parity
specimen main-a main 0
specimen tip-off tip 0
specimen main-b main 0
specimen tip-counted tip 1
specimen main-c main 0
for tag in tip-off main-b tip-counted main-c; do
    cmp "$R/spec/main-a/strip.png" "$R/spec/$tag/strip.png"
    printf 'PASS: lit strip main-a vs %s byte-identical\n' "$tag" >> "$R/parity.txt"
done

# The simulation uses its actual shipped config. The presentation file contains
# only its original top-level projection/look settings, with fixed pixel size.
python3 - "$R" <<'PY'
from pathlib import Path
import sys
root = Path(sys.argv[1])
top = Path('config/desktop/terrarium.toml').read_text().split('[world]', 1)[0]
for px in (7, 14):
    import re
    text = re.sub(r'^px_per_voxel\s*=.*$', f'px_per_voxel = {px}', top, flags=re.M)
    (root / f'present-{px}.toml').write_text(text)
PY
probe() {
    local tag=$1 label=$2 px=$3 screen=$4 zoom=$5 diag=$6 group=$7
    local dir=$R/$group/$tag
    mkdir -p "$dir"
    idle "$dir/idle.txt"
    timeout 270 env CUBARIUM_WALK_DIAG="$diag" XDG_CACHE_HOME="$dir/cache" \
        CUBARIUM_PIPELINE_CACHE="$dir/pipelines" __GL_SHADER_DISK_CACHE_PATH="$dir/nv" \
        scripts/run-study.py --slot "$slot" -- "$R/bin/$label-fixed_walk_probe" \
        --present "$R/present-$px.toml" --screen "$screen" --zoom "$zoom" --seconds 20 \
        > "$dir/run.log" 2>&1
    slot=$((slot + 1))
    rm -rf "$dir/cache" "$dir/pipelines" "$dir/nv"
}
stage=step-counts
for entry in '7 1920x1080' '14 3840x2160'; do
    read -r px screen <<< "$entry"
    for zoom in 1 4; do
        probe "$px-z$zoom" tip "$px" "$screen" "$zoom" 1 counts
    done
done
python3 scripts/fixed-walk/summary.py "$R" --counts-only > "$R/steps.txt"
stage=timing
for entry in '7 1920x1080' '14 3840x2160'; do
    read -r px screen <<< "$entry"
    for zoom in 1 4; do
        probe "$px-z$zoom-main-a" main "$px" "$screen" "$zoom" 0 cli
        probe "$px-z$zoom-tip" tip "$px" "$screen" "$zoom" 0 cli
        probe "$px-z$zoom-main-b" main "$px" "$screen" "$zoom" 0 cli
    done
done
stage=summary
python3 scripts/fixed-walk/summary.py "$R" > "$R/summary.md"
stage=measurement-complete
