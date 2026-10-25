#!/usr/bin/env bash
# Nightly sweep of the build drive's cargo targets: the backstop behind
# scripts/remove-worktree.sh, which deletes a removed tree's target at once.
#
#   scripts/host/sweep-build-cache.sh [--dry-run] [--if-full] [--install]
#
# For every /build/targets/<project>/<name> (WRYSK_BUILD_ROOT replaces /build for tests):
#   - its tree (named by the .wrysk-tree marker) no longer exists: delete the whole target, by
#     `btrfs subvolume delete` when it is a subvolume (rm -rf at low IO priority when it is
#     not, or when the mount lacks user_subvol_rm_allowed), one at a time;
#   - its tree is alive: delete incremental sessions older than SWEEP_INCR_DAYS (7), and
#     artifact units (deps/, examples/, build/, .fingerprint/ entries sharing one -<hash>) none
#     of whose files changed in SWEEP_UNIT_DAYS (14). The mount is noatime, so mtime is the
#     signal: a dependency compiled long ago and still in use goes too, and rebuilds once;
#   - a cargo/rustc process in the tree or a binary running out of the target: skip it;
#   - no marker, or the tree's target points elsewhere: leave it and say so.
# labd's build slots (<root>/labd/slots/<k>/target; LABD_SLOTS names another slots dir) are live
# targets too and get the same age rules, under the slot's lease: the sweep takes
# <slots>/<k>.lock exclusively without waiting and skips a slot a job holds. A slot target is
# never deleted whole, even when its checkout is missing (labd remakes the checkout around it).
#
# Merged worktrees go first (SWEEP_MERGED=1; 0 turns the pass off). For each repository whose
# tree owns a target here, every linked worktree on a branch (never the main checkout, a
# detached, locked or prunable tree, or a labd slot) is removed with scripts/remove-worktree.sh,
# never --force, which deletes its target too, when all of these hold:
#   - its branch tip is an ancestor of main (`git merge-base --is-ancestor`);
#   - `git status --porcelain` is empty, and there is no .keep-worktree file in its root (touch
#     one to keep a tree);
#   - it has been idle SWEEP_MERGED_MIN_AGE hours (default 24): since the branch tip's commit,
#     and since git last wrote the tree's HEAD or index (a fresh tree made from an old main);
#   - its only ignored content is caches (target, __pycache__/, opencode.json, graft/): an
#     ignored runs/ holding files is evidence that dies with the tree, so the tree is kept;
#   - no cargo/rustc process works in it and no binary runs from its target (remove-worktree.sh
#     refuses too; a refusal is logged as a skip).
# Every merged tree kept is logged with its reason. Branches are never deleted. The removals
# share the orphan deletes' cap, pacing and busy deferral below.
#
# Pacing: a subvolume delete returns at once, but the btrfs cleaner then does about as much
# disk work as an rm -rf, so deletes go one at a time with the cleaner given time between them,
# and the sweep backs off while the disk is busy. Knobs (environment):
#   SWEEP_MAX_DELETES=20     merged worktrees removed plus orphan targets deleted per run; the
#                            rest wait for the next night
#   SWEEP_MERGED=1           remove merged, clean, idle worktrees (0: off)
#   SWEEP_MERGED_MIN_AGE=24  hours a merged worktree must have been idle
#   SWEEP_IO_FULL_MAX=20     busy when /proc/pressure/io "full" avg60 is above this percent
#   SWEEP_DEFER_ON_BUILDS=1  busy while any cargo/rustc/build-script process runs (labd's too)
#   SWEEP_BUSY_WAIT=1800     seconds in all the run waits for a busy disk to calm, then defers
#   SWEEP_BUSY_POLL=60       seconds between checks while waiting
#   SWEEP_CLEANER_TIMEOUT=900  seconds `btrfs subvolume sync` may wait for the cleaner (root only)
#   SWEEP_DELETE_GAP=180     seconds between subvolume deletes when that sync is not permitted
# A drive at least SWEEP_FULL_PCT (85) percent used puts the run in pressed mode: in labd's build
# slots (where the space piles up: their targets are not snapshots, so a delete frees it) both ages
# drop to SWEEP_PRESSED_DAYS (2); worktree targets keep the normal ages (they are snapshots of
# main's, so deleting shared units would free little and force rebuilds). Running builds no longer
# defer a pressed run (SWEEP_DEFER_ON_BUILDS=0 unless set; IO pressure still does, and a tree with
# cargo in it or a leased slot is still skipped).
# --if-full exits at once unless the drive is that full: the hourly build-cache-sweep-full.timer
# runs it, so a busy day cannot fill the drive between nightly runs (Wrysk 2026-10-24, at 94%).
# Every deferral is logged. Runs at idle CPU and lowest best-effort IO priority inside
# background-build.slice, and logs to stdout and
# ${XDG_STATE_HOME:-~/.local/state}/build-sweep.log.
#
# --install writes build-cache-sweep.{service,timer} (nightly, 04:00) and build-cache-sweep-full.{service,timer}
# (hourly, --if-full) into the systemd user
# directory and reloads it. It does not enable the timers:
#   systemctl --user enable --now build-cache-sweep.timer build-cache-sweep-full.timer
set -euo pipefail

here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
# shellcheck source=build-lib.sh
source "$here/build-lib.sh"

usage() { sed -n '2,66p' "${BASH_SOURCE[0]}" | sed 's/^# \{0,1\}//'; exit "${1:-2}"; }

dry=0
install=0
if_full=0
for arg in "$@"; do
    case $arg in
        --dry-run) dry=1 ;;
        --install) install=1 ;;
        --if-full) if_full=1 ;;
        -h|--help) usage 0 ;;
        *) printf 'unknown argument %s\n' "$arg" >&2; usage ;;
    esac
done

if ((install)); then
    units=${XDG_CONFIG_HOME:-$HOME/.config}/systemd/user
    mkdir -p "$units"
    sed "s|@SWEEP@|$here/sweep-build-cache.sh|" "$here/build-cache-sweep.service" > "$units/build-cache-sweep.service"
    cp -- "$here/build-cache-sweep.timer" "$units/build-cache-sweep.timer"
    sed "s|@SWEEP@|$here/sweep-build-cache.sh|" "$here/build-cache-sweep-full.service" > "$units/build-cache-sweep-full.service"
    cp -- "$here/build-cache-sweep-full.timer" "$units/build-cache-sweep-full.timer"
    systemctl --user daemon-reload 2>/dev/null || true
    printf 'installed %s/build-cache-sweep{,-full}.{service,timer}; enable with: systemctl --user enable --now build-cache-sweep.timer build-cache-sweep-full.timer\n' "$units"
    exit 0
fi

# Low priority for the whole sweep (the unit sets it too; this covers manual runs): idle CPU,
# best-effort IO at the lowest level (BG_IONICE in build-lib.sh says why not idle IO), inside
# background-build.slice (the unit's Slice=; a transient scope for a manual run).
if [[ -z ${WRYSK_SWEEP_IDLE:-} ]]; then
    export WRYSK_SWEEP_IDLE=1
    reexec_in_build_slice /usr/bin/chrt -i 0 /usr/bin/nice -n 19 /usr/bin/ionice -c 2 -n 7 \
        /usr/bin/bash "${BASH_SOURCE[0]}" "$@"
    exec /usr/bin/chrt -i 0 /usr/bin/nice -n 19 /usr/bin/ionice -c 2 -n 7 /usr/bin/bash "${BASH_SOURCE[0]}" "$@"
fi

root=$(build_root) || { printf 'sweep: /build is not a mounted btrfs; nothing to do\n'; exit 0; }
full_pct=${SWEEP_FULL_PCT:-85}
used_pct=$(df --output=pcent "$root" | tail -1 | tr -dc '0-9')
if ((if_full && used_pct < full_pct)); then
    exit 0
fi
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

max_deletes=${SWEEP_MAX_DELETES:-20}
io_full_max=${SWEEP_IO_FULL_MAX:-20}
defer_on_builds=${SWEEP_DEFER_ON_BUILDS:-1}
incr_days=${SWEEP_INCR_DAYS:-7}
unit_days=${SWEEP_UNIT_DAYS:-14}
pressed_days=${SWEEP_PRESSED_DAYS:-2}
pressed=0
slot_incr_days=$incr_days
slot_unit_days=$unit_days
if ((used_pct >= full_pct)); then
    pressed=1
    ((pressed_days < slot_incr_days)) && slot_incr_days=$pressed_days
    ((pressed_days < slot_unit_days)) && slot_unit_days=$pressed_days
    [[ -n ${SWEEP_DEFER_ON_BUILDS:-} ]] || defer_on_builds=0
fi
busy_budget=${SWEEP_BUSY_WAIT:-1800}
busy_poll=${SWEEP_BUSY_POLL:-60}
cleaner_timeout=${SWEEP_CLEANER_TIMEOUT:-900}
delete_gap=${SWEEP_DELETE_GAP:-180}
busy_waited=0
BUSY_WHY=

# disk_busy: true (with BUSY_WHY set) when IO pressure is high or a build is running.
disk_busy() {
    local full
    full=$(io_full_avg60)
    if ((full > io_full_max)); then
        BUSY_WHY="IO pressure full avg60 ${full}% > ${io_full_max}%"
        return 0
    fi
    if ((defer_on_builds)); then
        snapshot_procs
        if ((${#PROC_CWDS[@]})); then
            BUSY_WHY="${#PROC_CWDS[@]} cargo/rustc/build-script process(es) running"
            return 0
        fi
    fi
    BUSY_WHY=
    return 1
}

# calm_enough: wait (within the run's SWEEP_BUSY_WAIT budget) for the disk to calm. False when
# the budget is spent; the caller defers the rest of its work. A dry run never waits.
calm_enough() {
    while disk_busy; do
        if ((dry || busy_waited + busy_poll > busy_budget)); then
            return 1
        fi
        sleep "$busy_poll"
        busy_waited=$((busy_waited + busy_poll))
    done
    return 0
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
cutoff_artifacts=$((now - unit_days * 86400))
cutoff_slot_artifacts=$((now - slot_unit_days * 86400))
snapshot_procs
total=0
say "$mode of $root/targets"
if ((pressed)); then
    say "pressed: the drive is ${used_pct}% used (>= ${full_pct}%): in build slots, incremental older than ${slot_incr_days} d and units unchanged in ${slot_unit_days} d; builds do not defer (SWEEP_DEFER_ON_BUILDS=${defer_on_builds})"
fi

deletes_done=0
deferred=()
deferred_trees=()
stopped=
shopt -s nullglob
slots=${LABD_SLOTS:-$root/labd/slots}
slots=${slots%/}

# ---------------------------------------------------------------- merged worktrees
merged_on=${SWEEP_MERGED:-1}
merged_min_age=${SWEEP_MERGED_MIN_AGE:-24}

# merged_repos: the main checkouts of the repositories whose trees own targets here, one per line.
merged_repos() {
    local marker owner
    for marker in "$root"/targets/*/*/"$BUILD_MARKER"; do
        owner=$(<"$marker")
        [[ -e $owner/.git ]] || continue
        main_root "$owner" 2>/dev/null || true
    done | sort -u
}

# merged_one <main> <tree> <branch>: remove one linked worktree through remove-worktree.sh (never
# --force) when its branch is merged into main, it is clean, idle and holds no evidence.
merged_one() {
    local main=$1 tree=$2 branch=$3 last t f gitdir idle status line p dirty=0 strays=() note
    [[ $branch != main ]] || return 0
    git -C "$main" merge-base --is-ancestor "refs/heads/$branch" refs/heads/main 2>/dev/null || return 0
    if [[ -e $tree/.keep-worktree ]]; then
        say "kept merged worktree $tree: .keep-worktree"
        return 0
    fi
    # Idle since the branch tip's commit, or since git last checked out or staged in the tree
    # (a tree just made from an old main has an old tip but a fresh HEAD and index).
    last=$(git -C "$tree" log -1 --format=%ct "refs/heads/$branch" 2>/dev/null) || return 0
    if gitdir=$(git -C "$tree" rev-parse --absolute-git-dir 2>/dev/null); then
        for f in "$gitdir/HEAD" "$gitdir/index"; do
            if [[ -e $f ]]; then
                t=$(stat -c %Y -- "$f")
                if ((t > last)); then last=$t; fi
            fi
        done
    fi
    idle=$(((now - last) / 3600))
    if ((now - last < merged_min_age * 3600)); then
        say "kept merged worktree $tree: idle ${idle}h, under SWEEP_MERGED_MIN_AGE=${merged_min_age}h"
        return 0
    fi
    # --no-optional-locks: the check must not refresh the index (that would make the tree look busy).
    # --ignored=matching names the ignored path itself (scripts/__pycache__/), where the default
    # would fold it into an untracked parent (scripts/).
    if ! status=$(git -C "$tree" --no-optional-locks status --porcelain --ignored=matching 2>/dev/null); then
        say "kept merged worktree $tree: git status failed"
        return 0
    fi
    while IFS= read -r line; do
        [[ -n $line ]] || continue
        if [[ $line == '!! '* ]]; then
            p=${line#!! }
            p=${p%/}
            case /$p in
                /target|/opencode.json|/graft|*/__pycache__) ;;   # caches; they may go
                *) strays+=("$p") ;;
            esac
        elif [[ $line != '?? target' ]]; then   # a target link not yet in info/exclude
            dirty=$((dirty + 1))
        fi
    done <<< "$status"
    if ((dirty)); then
        say "kept merged worktree $tree: $dirty uncommitted or untracked path(s)"
        return 0
    fi
    for p in "${strays[@]}"; do
        if [[ $p == runs || $p == runs/* ]]; then
            say "kept merged worktree $tree: ignored runs/ holds files (evidence dies with the tree; copy it out first)"
            return 0
        fi
    done
    if ((${#strays[@]})); then
        say "kept merged worktree $tree: ignored content that is not a cache: ${strays[*]:0:5}"
        return 0
    fi
    snapshot_procs
    if tree_busy "$tree" "$(readlink -f -- "$tree/target" 2>/dev/null || true)"; then
        say "skipped busy merged worktree: $tree"
        return 0
    fi
    if [[ -n $stopped ]] || ((deletes_done >= max_deletes)); then
        deferred_trees+=("$tree")
        return 0
    fi
    if ! calm_enough; then
        stopped="disk busy ($BUSY_WHY) after waiting ${busy_waited}s"
        deferred_trees+=("$tree")
        return 0
    fi
    if ((dry)); then
        deletes_done=$((deletes_done + 1))
        say "would remove worktree $tree (branch merged, clean, idle ${idle}h)"
        return 0
    fi
    if note=$("$here/../remove-worktree.sh" "$tree" 2>&1); then
        deletes_done=$((deletes_done + 1))
        say "merged worktree (branch $branch merged, clean, idle ${idle}h): ${note//$'\n'/; }"
        # One delete at a time, as for orphans: let the cleaner finish this target first.
        if [[ $note =~ deleted\ subvolume\ .*\(id\ ([0-9]+)\) ]]; then
            wait_for_cleaner "$root" "${BASH_REMATCH[1]}" "$delete_gap" "$cleaner_timeout"
        fi
    else
        say "skipped merged worktree $tree: remove-worktree.sh refused: ${note//$'\n'/; }"
    fi
}

# merged_pass <main>: every linked worktree of the repository on a branch (not the main checkout,
# not detached, locked, prunable or a labd slot) goes through merged_one.
merged_pass() {
    local main=$1 line wt= branch= skip= i wts=() branches=() skips=()
    git -C "$main" rev-parse --verify -q refs/heads/main > /dev/null || {
        say "merged-worktree pass: $main has no main branch; skipped"
        return 0
    }
    while IFS= read -r line; do
        case $line in
            "worktree "*) wt=${line#worktree }; branch=; skip= ;;
            "branch refs/heads/"*) branch=${line#branch refs/heads/} ;;
            detached|bare|prunable|"prunable "*) skip=1 ;;
            locked|"locked "*) skip=locked ;;
            "")
                if [[ -n $wt ]]; then
                    wts+=("$wt"); branches+=("$branch"); skips+=("$skip")
                fi
                wt=
                ;;
        esac
    done < <(git -C "$main" worktree list --porcelain 2>/dev/null; echo)
    for i in "${!wts[@]}"; do
        wt=${wts[i]}
        [[ $wt != "$main" && -n ${branches[i]} && -d $wt ]] || continue
        [[ $wt != "$slots"/* ]] || continue
        in_tree "$here" "$wt" && continue   # never the tree this sweep runs from
        if [[ ${skips[i]} == locked ]]; then
            git -C "$main" merge-base --is-ancestor "refs/heads/${branches[i]}" refs/heads/main 2>/dev/null \
                && say "kept merged worktree $wt: locked (git worktree lock)"
            continue
        fi
        [[ -z ${skips[i]} ]] || continue
        merged_one "$main" "$wt" "${branches[i]}"
    done
}

if ((merged_on)); then
    while IFS= read -r repo; do
        [[ -n $repo ]] && merged_pass "$repo"
    done < <(merged_repos)
fi
for dir in "$root"/targets/*/*/ "$slots"/*/target/; do
    dir=${dir%/}
    slot=
    [[ $dir == "$slots"/*/target ]] && slot=${dir%/target}
    marker=$dir/$BUILD_MARKER
    if [[ ! -f $marker ]]; then
        say "left alone (no $BUILD_MARKER marker): $dir"
        continue
    fi
    owner=$(<"$marker")
    if [[ -n $stopped ]]; then
        deferred+=("$dir")
        continue
    fi
    if [[ -n $slot && ( $owner != "$slot" || ! -e $slot/.git ) ]]; then
        say "left alone (build slot whose checkout is missing or marker names $owner): $dir"
        continue
    fi
    if [[ ! -e $owner/.git ]]; then
        if tree_busy "$dir" "$dir"; then
            say "skipped busy orphan: $dir"
            continue
        fi
        if ((deletes_done >= max_deletes)); then
            deferred+=("$dir")
            continue
        fi
        if ! calm_enough; then
            stopped="disk busy ($BUSY_WHY) after waiting ${busy_waited}s"
            deferred+=("$dir")
            continue
        fi
        deletes_done=$((deletes_done + 1))
        if is_subvol "$dir"; then
            if ((dry)); then
                say "orphan (tree $owner is gone): would delete subvolume $dir"
                continue
            fi
            id=$(btrfs inspect-internal rootid -- "$dir" 2>/dev/null) || id=
            note=$(remove_target "$dir" 2>&1) || true
            say "orphan (tree $owner is gone): ${note//$'\n'/; }"
            if [[ $note == "deleted subvolume"* ]]; then
                # One delete at a time: let the cleaner finish this one before the next.
                wait_for_cleaner "$root" "$id" "$delete_gap" "$cleaner_timeout"
            fi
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
    if ! calm_enough; then
        stopped="disk busy ($BUSY_WHY) after waiting ${busy_waited}s"
        deferred+=("$dir")
        continue
    fi
    lease=
    if [[ -n $slot ]]; then
        # The slot's lease, exclusively and without waiting: a job holding it is building or testing
        # there, and no job can reset the slot under the sweep while it is held.
        exec {lease}>>"$slots/$(basename -- "$slot").lock"
        if ! flock -n -x "$lease"; then
            exec {lease}>&-
            say "skipped busy slot (leased by a job): $dir"
            continue
        fi
    fi
    freed=0
    if [[ -n $slot ]]; then
        dir_incr_days=$slot_incr_days dir_cutoff=$cutoff_slot_artifacts
    else
        dir_incr_days=$incr_days dir_cutoff=$cutoff_artifacts
    fi
    while IFS= read -r -d '' fingerprint; do
        profile=$(dirname "$fingerprint")
        doomed=()
        if [[ -d $profile/incremental ]]; then
            mapfile -t doomed < <(find "$profile/incremental" -mindepth 2 -maxdepth 2 -mmin +$((dir_incr_days * 1440)) 2>/dev/null)
        fi
        mapfile -t -O "${#doomed[@]}" doomed < <(stale_units "$profile" "$dir_cutoff")
        ((${#doomed[@]})) || continue
        bytes=$(sum_bytes "${doomed[@]}")
        remove "${doomed[@]}"
        freed=$((freed + bytes))
        say "  ${profile#"$dir"/}: ${#doomed[@]} entries, $(human "$bytes")"
    done < <(find "$dir" -mindepth 2 -maxdepth 3 -type d -name .fingerprint -print0)
    # Emptied incremental crate directories.
    ((dry)) || find "$dir" -mindepth 3 -maxdepth 4 -path '*/incremental/*' -type d -empty -delete 2>/dev/null || true
    if [[ -n $lease ]]; then
        exec {lease}>&-
    fi
    total=$((total + freed))
    say "live: $deleted $(human "$freed") in $dir"
done
if ((${#deferred_trees[@]})); then
    reason=${stopped:-the cap of $max_deletes deletes per run (SWEEP_MAX_DELETES)}
    say "deferred to the next run: ${#deferred_trees[@]} merged worktree(s), $reason"
    for dir in "${deferred_trees[@]}"; do say "  deferred: $dir"; done
fi
if ((${#deferred[@]})); then
    reason=${stopped:-the cap of $max_deletes deletes per run (SWEEP_MAX_DELETES)}
    say "deferred to the next run: ${#deferred[@]} target(s), $reason"
    for dir in "${deferred[@]}"; do say "  deferred: $dir"; done
fi
say "$mode done: $deleted $(human "$total") apparent (reflink-shared data counts in full; subvolume deletes are not measured); avail $(df -h --output=avail "$root" | tail -1 | tr -d ' ')"
