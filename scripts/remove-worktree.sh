#!/usr/bin/env bash
# Remove a worktree and delete its cargo target at once.
#
#   scripts/remove-worktree.sh <worktree-path | worktree-name> [--force] [--dry-run]
#
# Run it instead of `git worktree remove`: git has no hook for worktree removal, so this is the
# one place a removed tree's target goes. In order:
#   - refuse the main checkout, and refuse while a cargo/rustc/build-script process works in the
#     tree or a binary runs out of its target;
#   - `git worktree remove` (with --force, git's --force: uncommitted changes are discarded;
#     without it git refuses a dirty tree, and nothing is deleted);
#   - when <worktree>/target was a link to this tree's own target on the build drive (its
#     .wrysk-tree marker names the tree), delete that target now: `btrfs subvolume delete` for
#     a subvolume (it returns at once; the btrfs cleaner frees the space in the background),
#     else rm -rf at low IO priority. A target that belongs to another tree is left alone.
# The nightly sweep (scripts/host/sweep-build-cache.sh) still catches targets of trees removed
# some other way. --dry-run prints what it would do. WRYSK_BUILD_ROOT replaces /build for tests.
set -euo pipefail

here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
# shellcheck source=host/build-lib.sh
source "$here/host/build-lib.sh"

usage() { sed -n '2,17p' "${BASH_SOURCE[0]}" | sed 's/^# \{0,1\}//'; exit "${1:-2}"; }

worktree=
force=()
dry=0
while (($#)); do
    case $1 in
        --force) force=(--force); shift ;;
        --dry-run) dry=1; shift ;;
        -h|--help) usage 0 ;;
        -*) printf 'unknown option %s\n' "$1" >&2; usage ;;
        *) [[ -z $worktree ]] || usage; worktree=$1; shift ;;
    esac
done
[[ -n $worktree ]] || usage
# The delete runs inside background-build.slice (a transient systemd scope) when it exists.
reexec_in_build_slice /usr/bin/bash "${BASH_SOURCE[0]}" "$worktree" "${force[@]}" $( ((dry)) && echo --dry-run )

main=$(main_root "$here/..")
if [[ ! -d $worktree && -d $main/.claude/worktrees/$worktree ]]; then
    worktree=$main/.claude/worktrees/$worktree
fi
tree=$(tree_top "$worktree") || { printf 'remove-worktree: %s is not inside a git tree\n' "$worktree" >&2; exit 1; }
main=$(main_root "$tree")
if [[ $tree == "$main" ]]; then
    printf 'remove-worktree: %s is the main checkout\n' "$tree" >&2
    exit 1
fi

link=$tree/target
target=
if [[ -L $link ]]; then
    target=$(readlink -f -- "$link" || true)
    if [[ -z $target || ! -f $target/$BUILD_MARKER || $(<"$target/$BUILD_MARKER") != "$tree" ]]; then
        printf 'remove-worktree: %s does not belong to %s; leaving it alone\n' "${target:-$link}" "$tree" >&2
        target=
    fi
fi

snapshot_procs
if tree_busy "$tree" ${target:+"$target"}; then
    printf 'remove-worktree: a compiler or a binary is running in %s%s; stop it first\n' "$tree" \
        "${target:+ or $target}" >&2
    exit 1
fi

if ((dry)); then
    printf 'would run: git worktree remove %s%s\n' "${force[*]:+${force[*]} }" "$tree"
    [[ -n $target ]] && printf 'would delete target %s%s\n' "$target" \
        "$(is_subvol "$target" && echo ' (btrfs subvolume)' || echo ' (rm -rf)')"
    exit 0
fi

ensure_target_ignored "$main"   # an untracked `target` link would make git refuse the removal
git -C "$main" worktree remove "${force[@]}" -- "$tree"
printf 'remove-worktree: removed %s\n' "$tree"
if [[ -n $target ]]; then
    remove_target "$target"
fi
