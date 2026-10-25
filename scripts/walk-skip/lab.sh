#!/usr/bin/env bash
# WALK-SKIP on the 5090, one labd job: checks and GPU tests, ring strip parity (main vs tip
# with the skip off vs on), steps per pixel with the skip off and on, then main / tip / main
# walk timing at four projections. Main is the branch's base (fixed-walk's base, 1355c3c7) with
# the probe example copied in, as scripts/fixed-walk/lab.sh builds it.
set -euo pipefail
out=${1:?lab output}
tip=${2:?pinned tip commit}
root=$(pwd -P)
R=/home/wrysk/wryskware/cubarium/runs/walk-skip-2026-10-23
base=1355c3c7
scratch=$root/.walk-skip-lab
stage=initializing
export CARGO_BUILD_JOBS=8 CUBARIUM_GPU=5090 MESA_VK_DEVICE_SELECT=10de:2b85!
unset CUBARIUM_WALK_DIAG CUBARIUM_WALK_SKIP CUBARIUM_SHADER_INLINE
mkdir -p "$R"
finish() {
    local rc=$?
    trap - EXIT
    printf 'rc=%s stage=%s base=%s tip=%s\n' "$rc" "$stage" "$base" "$tip" > "$R/DONE"
    cp "$R/DONE" "$out/DONE" 2>/dev/null || true
    if [[ -d $scratch && -f $scratch/OWNED ]]; then rm -rf "$scratch"; fi
    if [[ -d $R/bin ]]; then rm -rf "$R/bin"; fi
    if [[ -d $R/cache ]]; then rm -rf "$R/cache"; fi
    exit "$rc"
}
trap finish EXIT
[[ $(git rev-parse HEAD) == "$tip" ]]
git diff --quiet "$tip" -- crates scripts/walk-skip
[[ ! -e $scratch ]]
mkdir -p "$scratch/main" "$R/bin" "$R/spec" "$R/counts" "$R/cli" "$R/cache"
touch "$scratch/OWNED"
printf 'base=%s\ntip=%s\n' "$(git rev-parse "$base")" "$tip" > "$R/commits.txt"
: > "$R/parity.txt"

cargo_bounded() {
    local log=$1; shift
    local rc=0
    for attempt in 1 2 3; do
        timeout 900 cargo "$@" >> "$R/$log" 2>&1 && return 0 || rc=$?
        [[ $rc == 124 ]] || return "$rc"
        printf 'build timeout, attempt %s/3\n' "$attempt" >> "$R/$log"
    done
    return "$rc"
}
save_bins() {
    local label=$1
    for name in voxel_specimens fixed_walk_probe; do
        objcopy --strip-debug "$root/target/release/examples/$name" "$R/bin/$label-$name"
    done
}

# The base's sources are a temporary child of this worktree, so the target's ownership guard
# accepts them; refresh a common GPU source before every switch between the two roots.
stage=main-build
git archive "$base" Cargo.toml Cargo.lock crates vendor game/data | tar -x -C "$scratch/main"
ln -s "$root/assets" "$scratch/main/assets"
ln -s "$root/config" "$scratch/main/config"
cp crates/cubarium/examples/fixed_walk_probe.rs "$scratch/main/crates/cubarium/examples/"
touch "$scratch/main/crates/cubarium-gpu/src/lib.rs"
CUBARIUM_BUILD_REV="$base" CARGO_TARGET_DIR="$root/target" cargo_bounded build-main.log build \
    --manifest-path "$scratch/main/Cargo.toml" --release -p cubarium --example voxel_specimens --example fixed_walk_probe
save_bins main
stage=tip-build
touch crates/cubarium-gpu/src/lib.rs
CUBARIUM_BUILD_REV="${tip:0:8}" cargo_bounded build-tip.log build --release -p cubarium \
    --example voxel_specimens --example fixed_walk_probe
save_bins tip
# Refuse a silent reuse of the other tree's GPU crate: only the tip knows the switch.
for label in main tip; do
    for name in voxel_specimens fixed_walk_probe; do
        if rg -aFq 'CUBARIUM_WALK_SKIP' "$R/bin/$label-$name"; then [[ $label == tip ]]; else [[ $label == main ]]; fi
    done
done

stage=checks
cargo_bounded check.log check --workspace --all-targets
cargo_bounded check-rtx.log check -p cubarium-gpu -p cubarium --features cubarium/rtx --all-targets
cargo_bounded test-build-gpu.log test -p cubarium-gpu --lib --test it --no-run
cargo_bounded test-build-host.log test -p cubarium --lib --no-run
stage=tests
timeout 900 cargo nextest run -p cubarium-gpu --lib --test it --no-fail-fast \
    -E '(kind(test) & test(/^shader_inline::/) & !test(/^shader_inline::subject::/)) | (kind(lib) & (test(/walk_skip::/) | test(/walk_diag/) | test(/inline_tests/) | test(/inline_spirv_tests/) | test(/inline_gpu_tests/) | test(/still_pipelines/) | test(/upload_ring/) | test(/sky_planes_upload/) | test(/upload_stats/) | test(/fog_occlude/) | test(/cord_tests/) | test(/shader::tests/)))' \
    > "$R/tests-gpu.log" 2>&1 || echo "tests-gpu: FAILED (see tests-gpu.log)" >> "$R/parity.txt"
timeout 600 cargo nextest run -p cubarium --lib -E 'test(/voxel::/) & !test(/sink::gpu::/)' \
    > "$R/tests-host.log" 2>&1 || echo "tests-host: FAILED (see tests-host.log)" >> "$R/parity.txt"

stage=environment
GI=$(nvidia-smi --query-gpu=index,name --format=csv,noheader | awk -F', ' '/5090/{print $1; exit}')
[[ -n $GI ]]
{ date -Is; hostname; nvidia-smi; taskset -pc $$; } > "$R/environment.txt"
slot=0
idle() {
    nvidia-smi -i "$GI" --query-gpu=utilization.gpu,pstate,clocks.sm,temperature.gpu --format=csv,noheader > "$1"
}
# One pipeline cache per binary and diagnostic setting: cold compiles once, not per probe.
caches() {
    local key=$1
    mkdir -p "$R/cache/$key"
    printf '%s\n' XDG_CACHE_HOME="$R/cache/$key/xdg" CUBARIUM_PIPELINE_CACHE="$R/cache/$key/pipelines" \
        __GL_SHADER_DISK_CACHE_PATH="$R/cache/$key/nv"
}
specimen() {
    local tag=$1 label=$2 skip=$3 lit=$4
    local dir=$R/spec/$tag
    mkdir -p "$dir"
    idle "$dir/idle.txt"
    local skipenv=()
    [[ $skip == - ]] || skipenv=(CUBARIUM_WALK_SKIP="$skip")
    # shellcheck disable=SC2046
    timeout 600 env "${skipenv[@]}" $(caches "$label") \
        scripts/run-study.py --slot "$slot" -- "$R/bin/$label-voxel_specimens" "$dir/strip.png" --gpu --px 7 $lit \
        > "$dir/run.log" 2>&1
    slot=$((slot + 1))
    find "$dir" -name 'strip-*.png' -delete
}
stage=parity
specimen main-a main - --lit
specimen tip-off tip 0 --lit
specimen tip-on tip 1 --lit
specimen main-b main - --lit
specimen main-flat main - ''
specimen tip-on-flat tip 1 ''
for pair in 'main-a tip-off' 'main-a tip-on' 'main-a main-b' 'main-flat tip-on-flat'; do
    read -r a b <<< "$pair"
    if cmp -s "$R/spec/$a/strip.png" "$R/spec/$b/strip.png"; then
        printf 'PASS: strip %s vs %s byte-identical\n' "$a" "$b" >> "$R/parity.txt"
    else
        printf 'FAIL: strip %s vs %s differ\n' "$a" "$b" >> "$R/parity.txt"
    fi
done

python3 - "$R" <<'PY'
from pathlib import Path
import re, sys
root = Path(sys.argv[1])
top = Path('config/desktop/terrarium.toml').read_text().split('[world]', 1)[0]
for px in (7, 14):
    (root / f'present-{px}.toml').write_text(re.sub(r'^px_per_voxel\s*=.*$', f'px_per_voxel = {px}', top, flags=re.M))
PY
probe() {
    local tag=$1 label=$2 px=$3 screen=$4 zoom=$5 diag=$6 skip=$7 group=$8
    local dir=$R/$group/$tag
    mkdir -p "$dir"
    idle "$dir/idle.txt"
    local skipenv=()
    [[ $skip == - ]] || skipenv=(CUBARIUM_WALK_SKIP="$skip")
    # Cold pipeline compiles take 35-70 s at 4K: the bound is the job's, not a tool call's.
    # shellcheck disable=SC2046
    timeout 600 env CUBARIUM_WALK_DIAG="$diag" "${skipenv[@]}" $(caches "$label-diag$diag") \
        scripts/run-study.py --slot "$slot" -- "$R/bin/$label-fixed_walk_probe" \
        --present "$R/present-$px.toml" --screen "$screen" --zoom "$zoom" --seconds 20 \
        > "$dir/run.log" 2>&1 || printf 'probe %s/%s: rc=%s\n' "$group" "$tag" "$?" >> "$R/probe-failures.txt"
    slot=$((slot + 1))
}
PROJECTIONS=('7 1920x1080 1' '7 1920x1080 4' '14 3840x2160 1' '14 3840x2160 4')
stage=step-counts
for entry in "${PROJECTIONS[@]}"; do
    read -r px screen zoom <<< "$entry"
    probe "$px-z$zoom-off" tip "$px" "$screen" "$zoom" 1 0 counts
    probe "$px-z$zoom-on" tip "$px" "$screen" "$zoom" 1 1 counts
done
stage=timing
for entry in "${PROJECTIONS[@]}"; do
    read -r px screen zoom <<< "$entry"
    probe "$px-z$zoom-main-a" main "$px" "$screen" "$zoom" 0 - cli
    probe "$px-z$zoom-tip" tip "$px" "$screen" "$zoom" 0 - cli
    probe "$px-z$zoom-main-b" main "$px" "$screen" "$zoom" 0 - cli
done
stage=summary
python3 scripts/walk-skip/summary.py "$R" > "$R/summary.md" 2> "$R/summary.err"
stage=measurement-complete
