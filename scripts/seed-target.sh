#!/usr/bin/env bash
# Give a worktree its own cargo target, seeded by reflink from another tree's.
#
#   scripts/seed-target.sh <worktree-path> [--from <tree>] [--profiles debug,release]
#
# With the build drive mounted (/build, btrfs; WRYSK_BUILD_ROOT overrides it for tests) the
# target lives at /build/targets/<project>/<worktree-name> and <worktree>/target is a symlink to
# it. Without it, <worktree>/target is a real directory beside the source, as before.
#
# The seed is a reflink copy of the source tree's target (default: the main checkout's;
# --from takes a tree path or a worktree name) for each profile, skipping incremental/ and
# examples/ (large, rebuilt quickly). Reflink only: if the source is on another filesystem the
# new target starts empty and the first build is cold; it never becomes a full data copy.
# After a seed, the tree's source mtimes are aligned with the source tree's so cargo rebuilds
# every crate whose sources differ (see align_mtimes in scripts/lab/labkit/snaprun.py).
#
# Never `cp -a target <worktree>/target`: with a linked target that copies the symlink and two
# trees share one target (stale rlibs). rustc-gentle (scripts/host/rustc-gentle.sh) refuses to compile into such a target.
set -euo pipefail

here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
# shellcheck source=host/build-lib.sh
source "$here/host/build-lib.sh"

usage() { sed -n '2,18p' "${BASH_SOURCE[0]}" | sed 's/^# \{0,1\}//'; exit "${1:-2}"; }

worktree=
from=
profiles=debug,release
while (($#)); do
    case $1 in
        --from) from=${2:?--from needs a tree}; shift 2 ;;
        --profiles) profiles=${2:?--profiles needs a list}; shift 2 ;;
        -h|--help) usage 0 ;;
        -*) printf 'unknown option %s\n' "$1" >&2; usage ;;
        *) [[ -z $worktree ]] || usage; worktree=$1; shift ;;
    esac
done
[[ -n $worktree ]] || usage

started=$(date +%s.%N)
tree=$(tree_top "$worktree") || { printf '%s is not inside a git tree\n' "$worktree" >&2; exit 1; }
main=$(main_root "$tree")
name=$(tree_name "$tree" "$main")
ensure_target_ignored "$main"

if [[ -z $from ]]; then
    from=$main
elif [[ ! -d $from && -d $main/.claude/worktrees/$from ]]; then
    from=$main/.claude/worktrees/$from
fi
from=$(tree_top "$from") || { printf 'seed-target: --from %s is not a git tree\n' "$from" >&2; exit 1; }
source_target=$(readlink -f -- "$from/target" || true)

link=$tree/target
root=
if root=$(build_root); then
    dest=$(target_home "$root" "$main" "$name")
else
    root=
    dest=$link
fi

if [[ -L $link || -e $link ]]; then
    current=$(readlink -f -- "$link" || true)
    if [[ -n $root && -L $link && $current == "$dest" && -f $dest/$BUILD_MARKER \
          && $(<"$dest/$BUILD_MARKER") == "$tree" ]]; then
        printf 'seed-target: %s already has its own target at %s\n' "$tree" "$dest"
        exit 0
    fi
    printf 'seed-target: %s already exists (%s); remove it yourself first if it should be reseeded\n' \
        "$link" "${current:-dangling link}" >&2
    exit 1
fi
if [[ -n $root && ( -L $dest || -e $dest ) ]]; then
    printf 'seed-target: %s already exists; it may belong to another tree named %s. Remove it or rename the worktree.\n' \
        "$dest" "$name" >&2
    exit 1
fi
if [[ $source_target == "$dest" ]]; then
    printf 'seed-target: the source tree is this tree\n' >&2
    exit 1
fi

mkdir -p "$dest"
seeded=cold
copy_failed=0
if [[ -n $source_target && -d $source_target ]]; then
    # Probe one file: a reflink across filesystems fails at once, and the target stays empty.
    probe=$(find "$source_target" -maxdepth 1 -type f -print -quit)
    if [[ -n $probe ]] && cp --reflink=always -p -- "$probe" "$dest/" 2>/dev/null; then
        seeded="seeded from $source_target"
        find "$source_target" -maxdepth 1 -type f -print0 \
            | xargs -0 -r cp -a --reflink=always -t "$dest" -- || copy_failed=1
        IFS=, read -ra wanted <<< "$profiles"
        for profile in "${wanted[@]}"; do
            src=$source_target/$profile
            [[ -d $src ]] || continue
            mkdir -p "$dest/$profile"
            # Large flat directories are split across parallel cp batches (reflink time scales
            # with extents, not bytes); everything else at the profile's top level in one go.
            for sub in deps build .fingerprint; do
                [[ -d $src/$sub ]] || continue
                mkdir -p "$dest/$profile/$sub"
                find "$src/$sub" -mindepth 1 -maxdepth 1 -print0 \
                    | xargs -0 -r -n 64 -P 8 cp -a --reflink=always -t "$dest/$profile/$sub" -- \
                    || copy_failed=1
            done
            find "$src" -mindepth 1 -maxdepth 1 \
                ! -name incremental ! -name examples ! -name deps ! -name build ! -name .fingerprint \
                ! -name '.cargo-*lock' -print0 \
                | xargs -0 -r cp -a --reflink=always -t "$dest/$profile" -- || copy_failed=1
        done
    else
        seeded="cold: $source_target is on another filesystem (no reflink)"
    fi
else
    seeded="cold: ${from}/target does not exist"
fi
if ((copy_failed)); then
    # Only what this script just created is removed.
    rm -rf -- "$dest"
    mkdir -p "$dest"
    seeded="cold: reflink copy from $source_target failed part way"
fi
if [[ $seeded == seeded* ]]; then
    # Seeded artifacts keep their old mtimes, and this tree's checkout mtimes say nothing about
    # which sources built them: a file that differs from the source tree's but is older than
    # the seeded rlib would let cargo serve the stale rlib. Identical files take the source
    # tree's mtime; every other file is stamped now (scripts/lab/labkit/snaprun.py).
    aligned=$(python3 -I -c 'import sys; sys.path.insert(0, sys.argv[1]); import snaprun
print("%d files as in the source tree, %d stamped now" % snaprun.align_mtimes(sys.argv[2], sys.argv[3]))' \
        "$here/lab/labkit" "$tree" "$from")
    seeded="$seeded; $aligned"
fi
if [[ -n $root ]]; then
    printf '%s\n' "$tree" > "$dest/$BUILD_MARKER"
    ln -s -- "$dest" "$link"
fi
elapsed=$(awk -v a="$started" -v b="$(date +%s.%N)" 'BEGIN { printf "%.1f", b - a }')
printf 'seed-target: %s -> %s (%s) in %ss\n' "$link" "$dest" "$seeded" "$elapsed"
