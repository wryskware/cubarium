#!/usr/bin/env bash
# Move every tree of this repository onto the build drive (one-time; the parent runs it).
#
#   scripts/host/migrate-build-targets.sh [--dry-run] [--sizes] [--repo <checkout>]
#
# For the main checkout and each worktree (`git worktree list`, minus labd's snapshot trees):
#   - skip it while a cargo/rustc/build-script process works in it (cwd or an argument) or a
#     process runs a binary out of its target;
#   - otherwise create /build/targets/<project>/<name> (new and empty: the first build is cold),
#     move the old target/ directory aside (a rename on the same filesystem) and put a symlink
#     in its place;
#   - delete the moved-aside directories afterwards in one background unit at idle CPU and IO
#     priority, logging the bytes freed.
# Trees whose target is already a symlink are left alone. --dry-run lists the actions only.
# --sizes adds a du of every old target (slow on large trees). WRYSK_BUILD_ROOT replaces
# /build for tests.
set -euo pipefail

here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
# shellcheck source=build-lib.sh
source "$here/build-lib.sh"

usage() { sed -n '2,18p' "${BASH_SOURCE[0]}" | sed 's/^# \{0,1\}//'; exit "${1:-2}"; }

# Internal mode: the background deleter. Arguments: <log> <dir>...
if [[ ${1:-} == --delete-moved ]]; then
    log=$2
    shift 2
    total=0
    {
        printf '%s start; avail %s\n' "$(date -Is)" "$(df -B1 --output=avail "$HOME" | tail -1)"
        for dir in "$@"; do
            bytes=$(du -sb -- "$dir" 2>/dev/null | cut -f1) || bytes=0
            rm -rf -- "$dir"
            total=$((total + ${bytes:-0}))
            printf '%s freed %s (%s bytes) %s\n' "$(date -Is)" "$(human "${bytes:-0}")" "${bytes:-0}" "$dir"
            rmdir -- "$(dirname "$dir")" 2>/dev/null || true   # the emptied build-trash/<stamp>
        done
        printf '%s done; du total %s (reflinked data counts in full); avail %s\n' "$(date -Is)" \
            "$(human "$total")" "$(df -B1 --output=avail "$HOME" | tail -1)"
    } >> "$log" 2>&1
    exit 0
fi

dry=0
sizes=0
repo=$here/../..
while (($#)); do
    case $1 in
        --dry-run) dry=1; shift ;;
        --sizes) sizes=1; shift ;;
        --repo) repo=${2:?--repo needs a path}; shift 2 ;;
        -h|--help) usage 0 ;;
        *) printf 'unknown argument %s\n' "$1" >&2; usage ;;
    esac
done

root=$(build_root) || { printf 'migrate: /build is not a mounted btrfs (WRYSK_BUILD_ROOT names a stand-in for tests)\n' >&2; exit 1; }
main=$(main_root "$repo")
labd_cache=${LABD_CACHE:-$HOME/.cache/labd}
stamp=$(date +%Y%m%d-%H%M%S)
trash=$HOME/.cache/build-trash/$stamp

mapfile -t trees < <(git -C "$main" worktree list --porcelain | sed -n 's/^worktree //p')
snapshot_procs

migrated=() linked=() busy=() collide=() moved=() fresh=()
estimate=0
for tree in "${trees[@]}"; do
    case $tree in
        "$labd_cache"/*|"$HOME"/.cache/labd/*|"$root"/labd/*) continue ;;  # labd's snapshot trees
    esac
    [[ -d $tree ]] || continue                                             # prunable
    link=$tree/target
    if [[ -L $link ]]; then
        linked+=("$tree")
        continue
    fi
    name=$(tree_name "$tree" "$main")
    dest=$(target_home "$root" "$main" "$name")
    if [[ -e $dest || -L $dest ]]; then
        collide+=("$tree -> $dest exists")
        continue
    fi
    if tree_busy "$tree" "$link"; then
        busy+=("$tree")
        continue
    fi
    bytes=
    if ((sizes)) && [[ -d $link ]]; then
        bytes=$(du -sb -- "$link" 2>/dev/null | cut -f1) || bytes=0
        estimate=$((estimate + ${bytes:-0}))
        bytes=" ($(human "${bytes:-0}"))"
    fi
    if [[ -d $link ]]; then
        aside=$trash/$name
        # A rename needs the same filesystem; otherwise the old target waits beside the link.
        if [[ $(stat -c %d -- "$link") != $(stat -c %d -- "$HOME/.cache") ]]; then
            aside=$tree/target.migrated-$stamp
        fi
        action="move target/ aside to $aside${bytes}, link -> $dest"
    else
        aside=
        action="link (no target yet) -> $dest"
    fi
    if ((dry)); then
        printf 'would %s: %s\n' "$action" "$tree"
        [[ -n $aside ]] && migrated+=("$tree") || fresh+=("$tree")
        continue
    fi
    mkdir -p "$dest"
    printf '%s\n' "$tree" > "$dest/$BUILD_MARKER"
    if [[ -n $aside ]]; then
        mkdir -p "$(dirname "$aside")"
        mv -T -- "$link" "$aside"
        moved+=("$aside")
        migrated+=("$tree")
    else
        fresh+=("$tree")
    fi
    ln -s -- "$dest" "$link"
    printf '%s: %s\n' "$action" "$tree"
done

if ((!dry)); then
    ensure_target_ignored "$main"
fi

deleter="none"
if ((!dry)) && ((${#moved[@]})); then
    mkdir -p "$trash"
    log=$trash.log
    unit=build-trash-$stamp
    if systemd-run --user --collect --quiet --unit="$unit" -p CPUSchedulingPolicy=idle -p Nice=19 \
            -p IOSchedulingClass=idle -- /usr/bin/bash "$here/migrate-build-targets.sh" --delete-moved \
            "$log" "${moved[@]}" 2>/dev/null; then
        deleter="systemd unit $unit (log $log)"
    else
        setsid nohup /usr/bin/chrt -i 0 /usr/bin/nice -n 19 /usr/bin/ionice -c 3 /usr/bin/bash \
            "$here/migrate-build-targets.sh" --delete-moved "$log" "${moved[@]}" > /dev/null 2>&1 < /dev/null &
        deleter="detached pid $! (log $log)"
    fi
fi

verb=$( ((dry)) && echo "would migrate" || echo "migrated")
printf '\n%s %d tree(s) with a target/ directory, linked %d without one; %d already linked\n' \
    "$verb" "${#migrated[@]}" "${#fresh[@]}" "${#linked[@]}"
for tree in "${busy[@]}"; do printf 'skipped busy: %s\n' "$tree"; done
for item in "${collide[@]}"; do printf 'skipped, name taken: %s\n' "$item"; done
if ((sizes)); then
    printf 'bytes freed estimate: %s by du (reflink-shared data counts in full, so the real gain is lower)\n' \
        "$(human "$estimate")"
else
    printf 'bytes freed estimate: not measured (--sizes runs du first); the deleter logs du per tree\n'
fi
((dry)) || printf 'old targets deleted by: %s\n' "$deleter"
