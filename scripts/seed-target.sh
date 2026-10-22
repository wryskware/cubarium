#!/usr/bin/env bash
# Give a worktree its own cargo target, seeded from another tree's.
#
#   scripts/seed-target.sh <worktree-path> [--from <tree>] [--profiles debug,release]
#
# With the build drive mounted (/build, btrfs; WRYSK_BUILD_ROOT overrides it for tests) the
# target lives at /build/targets/<project>/<worktree-name> and <worktree>/target is a symlink to
# it. Without it, <worktree>/target is a real directory beside the source, as before.
#
# The source is the main checkout's target (--from takes a tree path or a worktree name). When
# it is a btrfs subvolume (scripts/host/migrate-target-subvol.sh makes one), the new target is
# a writable snapshot of it: one metadata operation, whatever its size. The snapshot keeps every
# profile and incremental/ and examples/ (they share the source's blocks, and deleting files in
# a snapshot costs as much metadata work as a reflink copy); --profiles, when given, deletes the
# profiles it does not name. When the source is not a subvolume, the new target is an empty
# subvolume filled by a reflink copy of each --profiles profile (default debug,release) without
# incremental/ and examples/, as before; it never becomes a full data copy, and a source on
# another filesystem leaves the target empty (a cold first build).
# The work runs inside background-build.slice when it exists (a transient systemd scope).
# After a seed, the tree's source mtimes are aligned with the source tree's so cargo rebuilds
# every crate whose sources differ (see align_mtimes in scripts/lab/labkit/snaprun.py).
#
# Remove a worktree with scripts/remove-worktree.sh: it deletes the target subvolume at once.
# Never `cp -a target <worktree>/target`: with a linked target that copies the symlink and two
# trees share one target (stale rlibs). rustc-gentle (scripts/host/rustc-gentle.sh) refuses to compile into such a target.
set -euo pipefail

here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
# shellcheck source=host/build-lib.sh
source "$here/host/build-lib.sh"

usage() { sed -n '2,25p' "${BASH_SOURCE[0]}" | sed 's/^# \{0,1\}//'; exit "${1:-2}"; }

worktree=
from=
profiles=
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
# The snapshot or copy (and the mtime alignment) run inside background-build.slice.
reexec_in_build_slice /usr/bin/bash "${BASH_SOURCE[0]}" "$worktree" ${from:+--from "$from"} ${profiles:+--profiles "$profiles"}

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

# reflink_profiles <source target> <dest>: copy the source's top-level files and each wanted
# profile (without incremental/ and examples/) by reflink. Fails if any copy fails.
reflink_profiles() {
    local source=$1 into=$2 failed=0 profile src sub
    find "$source" -maxdepth 1 -type f ! -name "$BUILD_MARKER" -print0 \
        | xargs -0 -r cp -a --reflink=always -t "$into" -- || failed=1
    for profile in "${wanted[@]}"; do
        src=$source/$profile
        [[ -d $src ]] || continue
        mkdir -p "$into/$profile"
        # Large flat directories are split across parallel cp batches (reflink time scales
        # with extents, not bytes); everything else at the profile's top level in one go.
        for sub in deps build .fingerprint; do
            [[ -d $src/$sub ]] || continue
            mkdir -p "$into/$profile/$sub"
            find "$src/$sub" -mindepth 1 -maxdepth 1 -print0 \
                | xargs -0 -r -n 64 -P 8 cp -a --reflink=always -t "$into/$profile/$sub" -- \
                || failed=1
        done
        find "$src" -mindepth 1 -maxdepth 1 \
            ! -name incremental ! -name examples ! -name deps ! -name build ! -name .fingerprint \
            ! -name '.cargo-*lock' -print0 \
            | xargs -0 -r cp -a --reflink=always -t "$into/$profile" -- || failed=1
    done
    return "$failed"
}

seeded=cold
if [[ -n $profiles ]]; then
    IFS=, read -ra wanted <<< "$profiles"
else
    wanted=(debug release)
fi
if [[ -n $source_target && -d $source_target ]] && is_subvol "$source_target" \
    && mkdir -p -- "$(dirname -- "$dest")" \
    && btrfs subvolume snapshot -- "$source_target" "$dest" > /dev/null 2>&1; then
    seeded="snapshot of $source_target"
    if [[ -n $profiles ]]; then
        # A profile is a directory holding .fingerprint/; drop the ones not asked for.
        dropped=()
        for dir in "$dest"/*/ "$dest"/*/*/; do
            dir=${dir%/}
            [[ -d $dir/.fingerprint ]] || continue
            keep=0
            for profile in "${wanted[@]}"; do
                [[ ${dir#"$dest"/} == "$profile" || ${dir#"$dest"/} == */"$profile" ]] && keep=1
            done
            ((keep)) || dropped+=("$dir")
        done
        if ((${#dropped[@]})); then
            "${BG_IONICE[@]}" nice -n 19 rm -rf -- "${dropped[@]}"
            seeded="$seeded, dropped ${#dropped[@]} profile(s) not in --profiles"
        fi
    fi
else
    make_target_dir "$dest"
    if [[ -n $source_target && -d $source_target ]]; then
        # Probe one file: a reflink across filesystems fails at once, and the target stays empty.
        probe=$(find "$source_target" -maxdepth 1 -type f -print -quit)
        if [[ -n $probe ]] && cp --reflink=always -p -- "$probe" "$dest/" 2>/dev/null; then
            [[ -n $root ]] && printf 'seed-target: %s is not a btrfs subvolume, so this is a reflink copy (slow, heavy metadata IO); convert it with scripts/host/migrate-target-subvol.sh\n' "$source_target" >&2
            if reflink_profiles "$source_target" "$dest"; then
                seeded="reflink copy of $source_target"
            else
                # Only what this script just created is removed.
                remove_target "$dest" > /dev/null
                make_target_dir "$dest"
                seeded="cold: reflink copy from $source_target failed part way"
            fi
        else
            seeded="cold: $source_target is on another filesystem (no reflink)"
        fi
    else
        seeded="cold: ${from}/target does not exist"
    fi
fi
if [[ $seeded != cold* ]]; then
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
else
    rm -f -- "$dest/$BUILD_MARKER"   # a snapshot carries the source's marker
fi
elapsed=$(awk -v a="$started" -v b="$(date +%s.%N)" 'BEGIN { printf "%.1f", b - a }')
printf 'seed-target: %s -> %s (%s) in %ss\n' "$link" "$dest" "$seeded" "$elapsed"
