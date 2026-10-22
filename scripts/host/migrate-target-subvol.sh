#!/usr/bin/env bash
# Convert one tree's target on the build drive into a btrfs subvolume, in place.
#
#   scripts/host/migrate-target-subvol.sh <tree | target dir> [--dry-run] [--old keep|delete]
#
# <tree> is a checkout whose `target` links to /build/targets/<project>/<name> (or give that
# directory itself; WRYSK_BUILD_ROOT replaces /build for tests). Run it on main first: once
# main's target is a subvolume, scripts/seed-target.sh snapshots it instead of copying it.
#   1. Refuse when the target is already a subvolume, is not on btrfs, or a cargo/rustc/
#      build-script process or a binary from it is running.
#   2. Create <dir>.subvol-new beside it and copy everything in with `cp -a --reflink=always`.
#      A rename into another subvolume is a cross-device move on btrfs (EXDEV), which mv would
#      turn into a full data copy, so the move is a reflink copy: it shares every data block
#      and writes only metadata, the same IO as one old seed-target run. It never falls back
#      to a data copy: a failed reflink aborts and the new subvolume is deleted.
#   3. Swap the names: <dir> becomes <dir>.pre-subvol-<stamp>, the subvolume becomes <dir>.
#      The tree's `target` link names <dir>, so it keeps working; it is checked, and repaired
#      if it pointed at the old path some other way.
#   4. --old delete (default) removes the old directory with rm -rf at low IO priority, in a
#      transient systemd user unit (detached; logged to the unit's journal); --old keep leaves
#      it for you to delete.
# The whole script runs at idle CPU priority, lowest best-effort IO (not idle: BFQ can starve
# idle-class IO that holds a btrfs commit) and inside background-build.slice when it exists. Run
# it once the drive's IO has calmed, and detached if the target is large, e.g.
#   systemd-run --user --collect --unit=migrate-main-target --slice=background-build.slice \
#       -E WRYSK_IN_BUILD_SLICE=1 /usr/bin/bash scripts/host/migrate-target-subvol.sh <checkout>
set -euo pipefail

here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
# shellcheck source=build-lib.sh
source "$here/build-lib.sh"

usage() { sed -n '2,26p' "${BASH_SOURCE[0]}" | sed 's/^# \{0,1\}//'; exit "${1:-2}"; }

arg=
dry=0
old=delete
while (($#)); do
    case $1 in
        --dry-run) dry=1; shift ;;
        --old) old=${2:?--old needs keep or delete}; shift 2 ;;
        -h|--help) usage 0 ;;
        -*) printf 'unknown option %s\n' "$1" >&2; usage ;;
        *) [[ -z $arg ]] || usage; arg=$1; shift ;;
    esac
done
[[ -n $arg ]] || usage
[[ $old == keep || $old == delete ]] || usage

if [[ -z ${WRYSK_MIGRATE_IDLE:-} ]]; then
    export WRYSK_MIGRATE_IDLE=1
    again=(/usr/bin/chrt -i 0 /usr/bin/nice -n 19 /usr/bin/ionice -c 2 -n 7 /usr/bin/bash "${BASH_SOURCE[0]}"
           "$arg" --old "$old" $( ((dry)) && echo --dry-run || true ))
    reexec_in_build_slice "${again[@]}"
    exec "${again[@]}"
fi

die() { printf 'migrate-target-subvol: %s\n' "$*" >&2; exit 1; }

root=$(build_root) || die '/build is not a mounted btrfs (WRYSK_BUILD_ROOT names a stand-in for tests)'
tree=
if [[ -L $arg/target ]]; then
    tree=$(tree_top "$arg") || die "$arg is not a git tree"
    dir=$(readlink -f -- "$tree/target") || die "$tree/target is a dangling link"
else
    dir=$(readlink -f -- "$arg") || die "no such directory: $arg"
fi
[[ -d $dir ]] || die "$dir is not a directory"
[[ $dir == "$root"/targets/*/* ]] || die "$dir is not under $root/targets/<project>/"
[[ -f $dir/$BUILD_MARKER ]] || die "$dir has no $BUILD_MARKER marker"
owner=$(<"$dir/$BUILD_MARKER")
[[ -z $tree || $tree == "$owner" ]] || die "$dir belongs to $owner, not to $tree"
tree=$owner
is_subvol "$dir" && die "$dir is already a subvolume"
[[ $(stat -f -c %T -- "$dir") == btrfs ]] || die "$dir is not on btrfs"

snapshot_procs
tree_busy "$tree" "$dir" && die "a compiler or a binary is running in $tree or $dir; try again when it is idle"

stamp=$(date +%Y%m%d-%H%M%S)
new=$dir.subvol-new
aside=$dir.pre-subvol-$stamp
[[ -e $new || -L $new ]] && die "$new exists (a failed earlier run?); remove it first"

if ((dry)); then
    printf 'would create subvolume %s, reflink-copy %s into it, rename %s -> %s and %s -> %s; old copy: %s\n' \
        "$new" "$dir" "$dir" "$aside" "$new" "$dir" "$old"
    exit 0
fi

started=$(date +%s)
btrfs subvolume create -- "$new" > /dev/null
# Everything but each profile's incremental/ (thousands of small session files, rebuilt quickly):
# copying them would double the metadata work of deleting the old directory.
copy_target() {
    local entry sub
    for entry in "$dir"/* "$dir"/.[!.]*; do
        [[ -e $entry || -L $entry ]] || continue
        if [[ -d $entry && ! -L $entry && -d $entry/incremental ]]; then
            mkdir -p -- "$new/${entry##*/}/incremental"
            for sub in "$entry"/* "$entry"/.[!.]*; do
                [[ -e $sub || -L $sub ]] || continue
                [[ ${sub##*/} == incremental ]] && continue
                cp -a --reflink=always -- "$sub" "$new/${entry##*/}/" || return 1
            done
        else
            cp -a --reflink=always -- "$entry" "$new/" || return 1
        fi
    done
}
if ! copy_target; then
    remove_target "$new" > /dev/null || true
    die "reflink copy into $new failed; $dir is unchanged"
fi
# Recheck: a build that started during the copy wrote to the old directory.
snapshot_procs
if tree_busy "$tree" "$dir"; then
    remove_target "$new" > /dev/null || true
    die "a build started in $tree during the copy; $dir is unchanged, try again"
fi
mv -T -- "$dir" "$aside"
mv -T -- "$new" "$dir"
if [[ -L $tree/target && $(readlink -f -- "$tree/target") != "$dir" ]]; then
    ln -sfn -- "$dir" "$tree/target"
    printf 'migrate-target-subvol: repointed %s/target -> %s\n' "$tree" "$dir"
fi
printf 'migrate-target-subvol: %s is now a subvolume (copied in %ss)\n' "$dir" "$(( $(date +%s) - started ))"

if [[ $old == keep ]]; then
    printf 'migrate-target-subvol: old directory kept at %s; delete it with: ionice -c 2 -n 7 rm -rf %s\n' "$aside" "$aside"
    exit 0
fi
unit=target-pre-subvol-$stamp
slice=()
build_slice_ready && slice=(--slice=background-build.slice)
if systemd-run --user --collect --quiet --unit="$unit" "${slice[@]}" -p CPUSchedulingPolicy=idle -p Nice=19 \
        -p IOSchedulingClass=best-effort -p IOSchedulingPriority=7 -- /usr/bin/rm -rf -- "$aside" 2>/dev/null; then
    printf 'migrate-target-subvol: deleting %s in systemd user unit %s (journalctl --user -u %s)\n' "$aside" "$unit" "$unit"
else
    "${BG_IONICE[@]}" nice -n 19 rm -rf -- "$aside"
    printf 'migrate-target-subvol: deleted %s\n' "$aside"
fi
