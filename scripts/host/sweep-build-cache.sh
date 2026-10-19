#!/usr/bin/env bash
# Weekly sweep of the build drive's cargo targets.
#
#   scripts/host/sweep-build-cache.sh [--dry-run] [--install]
#
# For every /build/targets/<project>/<name> (WRYSK_BUILD_ROOT replaces /build for tests):
#   - its tree (named by the .wrysk-tree marker) no longer exists: delete the whole directory;
#   - its tree is alive: delete incremental sessions older than 7 days, and artifact units
#     (deps/, examples/, build/, .fingerprint/ entries sharing one -<hash>) none of whose files
#     changed in 14 days. The mount is noatime, so mtime is the signal: a dependency compiled
#     long ago and still in use goes too, and rebuilds once;
#   - a cargo/rustc process in the tree or a binary running out of the target: skip it;
#   - no marker, or the tree's target points elsewhere: leave it and say so.
# Runs at idle CPU and IO priority and logs the bytes freed to stdout and
# ${XDG_STATE_HOME:-~/.local/state}/build-sweep.log.
#
# --install writes build-cache-sweep.service and .timer (weekly) into the systemd user
# directory and reloads it. It does not enable the timer:
#   systemctl --user enable --now build-cache-sweep.timer
set -euo pipefail

here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
# shellcheck source=build-lib.sh
source "$here/build-lib.sh"

usage() { sed -n '2,20p' "${BASH_SOURCE[0]}" | sed 's/^# \{0,1\}//'; exit "${1:-2}"; }

dry=0
install=0
for arg in "$@"; do
    case $arg in
        --dry-run) dry=1 ;;
        --install) install=1 ;;
        -h|--help) usage 0 ;;
        *) printf 'unknown argument %s\n' "$arg" >&2; usage ;;
    esac
done

if ((install)); then
    units=${XDG_CONFIG_HOME:-$HOME/.config}/systemd/user
    mkdir -p "$units"
    sed "s|@SWEEP@|$here/sweep-build-cache.sh|" "$here/build-cache-sweep.service" > "$units/build-cache-sweep.service"
    cp -- "$here/build-cache-sweep.timer" "$units/build-cache-sweep.timer"
    systemctl --user daemon-reload 2>/dev/null || true
    printf 'installed %s/build-cache-sweep.{service,timer}; enable with: systemctl --user enable --now build-cache-sweep.timer\n' "$units"
    exit 0
fi

# Idle priority for the whole sweep (the unit sets it too; this covers manual runs).
if [[ -z ${WRYSK_SWEEP_IDLE:-} ]]; then
    export WRYSK_SWEEP_IDLE=1
    exec /usr/bin/chrt -i 0 /usr/bin/nice -n 19 /usr/bin/ionice -c 3 /usr/bin/bash "${BASH_SOURCE[0]}" "$@"
fi

root=$(build_root) || { printf 'sweep: /build is not a mounted btrfs; nothing to do\n'; exit 0; }
state=${XDG_STATE_HOME:-$HOME/.local/state}
mkdir -p "$state"
log=$state/build-sweep.log
mode=$( ((dry)) && echo "dry run" || echo "sweep")
deleted=$( ((dry)) && echo "would delete" || echo "deleted")

say() { printf '%s\n' "$*"; ((dry)) || printf '%s %s\n' "$(date -Is)" "$*" >> "$log"; }

# sum_bytes <path>...: apparent bytes under the paths (reflink-shared data counts in full).
sum_bytes() {
    (($#)) || { echo 0; return; }
    find "$@" -type f -printf '%s\n' 2>/dev/null | awk '{ s += $1 } END { printf "%d\n", s }'
}

# remove <path>...: delete (or list, in a dry run).
remove() {
    (($#)) || return 0
    if ((dry)); then
        printf '  would delete %s\n' "$@"
    else
        printf '%s\0' "$@" | xargs -0 rm -rf --
    fi
}

# stale_units <profile dir> <cutoff epoch>: print artifact entries whose whole unit is older
# than the cutoff. An entry is a direct child of deps/, examples/, build/ or .fingerprint/; a
# unit is every entry carrying the same 16-hex -<hash>; an entry without one stands alone.
stale_units() {
    local profile=$1 cutoff=$2 subs=() sub
    for sub in deps examples build .fingerprint; do
        [[ -d $profile/$sub ]] && subs+=("$profile/$sub")
    done
    ((${#subs[@]})) || return 0
    find "${subs[@]}" -mindepth 1 \( -type f -o -type l \) -printf '%T@\t%p\n' 2>/dev/null \
        | awk -F'\t' -v base="$profile/" -v cutoff="$cutoff" '
            {
                rel = substr($2, length(base) + 1)
                n = split(rel, part, "/")
                entry = part[1] "/" part[2]
                name = part[2]
                key = entry
                if (match(name, /-[0-9a-f]{16}([.]|$)/)) key = substr(name, RSTART + 1, 16)
                unit[entry] = key
                if ($1 > newest[key]) newest[key] = $1
            }
            END { for (e in unit) if (newest[unit[e]] < cutoff) print base e }' \
        | sort
    # Entries that are empty directories (no files to date them) are left alone.
}

now=$(date +%s)
cutoff_artifacts=$((now - 14 * 86400))
snapshot_procs
total=0
say "$mode of $root/targets"

shopt -s nullglob
for dir in "$root"/targets/*/*/; do
    dir=${dir%/}
    marker=$dir/$BUILD_MARKER
    if [[ ! -f $marker ]]; then
        say "left alone (no $BUILD_MARKER marker): $dir"
        continue
    fi
    owner=$(<"$marker")
    if [[ ! -e $owner/.git ]]; then
        if tree_busy "$dir" "$dir"; then
            say "skipped busy orphan: $dir"
            continue
        fi
        bytes=$(sum_bytes "$dir")
        remove "$dir"
        total=$((total + bytes))
        say "orphan (tree $owner is gone): $deleted $(human "$bytes") $dir"
        continue
    fi
    if [[ $(readlink -f -- "$owner/target" || true) != "$dir" ]]; then
        say "left alone ($owner/target points elsewhere): $dir"
        continue
    fi
    if tree_busy "$owner" "$dir" "$owner/target"; then
        say "skipped busy: $dir ($owner)"
        continue
    fi
    freed=0
    while IFS= read -r -d '' fingerprint; do
        profile=$(dirname "$fingerprint")
        doomed=()
        if [[ -d $profile/incremental ]]; then
            mapfile -t doomed < <(find "$profile/incremental" -mindepth 2 -maxdepth 2 -mtime +7 2>/dev/null)
        fi
        mapfile -t -O "${#doomed[@]}" doomed < <(stale_units "$profile" "$cutoff_artifacts")
        ((${#doomed[@]})) || continue
        bytes=$(sum_bytes "${doomed[@]}")
        remove "${doomed[@]}"
        freed=$((freed + bytes))
        say "  ${profile#"$dir"/}: ${#doomed[@]} entries, $(human "$bytes")"
    done < <(find "$dir" -mindepth 2 -maxdepth 3 -type d -name .fingerprint -print0)
    # Emptied incremental crate directories.
    ((dry)) || find "$dir" -mindepth 3 -maxdepth 4 -path '*/incremental/*' -type d -empty -delete 2>/dev/null || true
    total=$((total + freed))
    say "live: $deleted $(human "$freed") in $dir"
done
say "$mode done: $deleted $(human "$total") apparent (reflink-shared data counts in full); avail $(df -h --output=avail "$root" | tail -1 | tr -d ' ')"
