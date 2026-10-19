#!/usr/bin/env bash
set -euo pipefail

# Keep ordinary Cargo launches and their children under one desktop build budget.
# Explicit jobs still win. WRYSK_CARGO_FOREGROUND=1 opts out of the budget.
real=/usr/bin/cargo
export CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-4}"

case "${1:-}" in
    ''|-V|--version|-h|--help|--list|help|metadata|locate-project|pkgid|tree|fmt)
        exec "$real" "$@" ;;
esac
# Build drive. Each tree's target is a symlink to its own /build/targets/<project>/<name>, which
# holds a .wrysk-tree marker naming its tree (cubarium: scripts/seed-target.sh). Refuse a tree
# whose target belongs to another tree (`cp -a target wt/target` copies the link, and two trees
# sharing one target build against stale rlibs); hint when a tree still builds on the system
# drive. All of this is skipped unless /build is a mounted btrfs (WRYSK_BUILD_ROOT names a
# stand-in for tests), CARGO_TARGET_DIR is unset and no --target-dir is given.
# The live copy is ~/.local/bin/cargo; cubarium tracks it as scripts/host/cargo-wrapper.sh
# (install: write to a temp file, bash -n it, then mv it over ~/.local/bin/cargo).
build_root=${WRYSK_BUILD_ROOT:-}
if [[ -z $build_root ]]; then
    _top=
    while read -r _dev _mount _fstype _rest; do
        [[ $_mount == /build ]] && _top=$_fstype   # the last entry is the one mounted on top
    done < /proc/self/mounts 2>/dev/null || true
    [[ $_top == btrfs ]] && build_root=/build
fi
if [[ -n $build_root && -z ${CARGO_TARGET_DIR:-} ]]; then
    explicit_target=0
    for _arg in "$@"; do
        [[ $_arg == --target-dir || $_arg == --target-dir=* ]] && explicit_target=1
        [[ $_arg == -- ]] && break
    done
    tree=$PWD
    while [[ -n $tree && ! -e $tree/.git ]]; do
        tree=${tree%/*}
    done
    if [[ $explicit_target == 0 && -n $tree && -e $tree/.git ]]; then
        link=$tree/target
        if [[ -L $link ]]; then
            dir=$(readlink -f -- "$link" 2>/dev/null || true)
            owner=
            if [[ -n $dir && -f $dir/.wrysk-tree ]]; then
                IFS= read -r owner < "$dir/.wrysk-tree" || true
            elif [[ $dir == */target && ${dir%/target} != "$tree" ]]; then
                owner=${dir%/target}
            fi
            if [[ -n $owner && $owner != "$tree" && $owner != "$(cd -P -- "$tree" && pwd)" ]]; then
                printf 'cargo: %s/target points at %s, which belongs to %s. Two trees sharing one target build against stale rlibs. Remove the link (rm %s/target) and run scripts/seed-target.sh %s from the main checkout.\n' \
                    "$tree" "$dir" "$owner" "$tree" "$tree" >&2
                exit 2
            fi
        elif [[ $tree != "$build_root"/* ]]; then
            main=$tree
            if [[ -f $tree/.git ]]; then
                IFS= read -r gitdir < "$tree/.git" || true
                gitdir=${gitdir#gitdir: }
                [[ $gitdir == */.git/worktrees/* ]] && main=${gitdir%/.git/worktrees/*}
            fi
            if [[ -f $main/scripts/host/migrate-build-targets.sh ]]; then
                if [[ -d $link ]]; then
                    printf 'cargo: hint: %s/target is a directory on the system drive; %s/scripts/host/migrate-build-targets.sh moves trees onto %s.\n' \
                        "$tree" "$main" "$build_root" >&2
                elif [[ ! -e $link ]]; then
                    printf 'cargo: hint: %s has no target yet; %s/scripts/seed-target.sh %s gives it a seeded one on %s.\n' \
                        "$tree" "$main" "$tree" "$build_root" >&2
                fi
            fi
        fi
    fi
fi

if [[ ${WRYSK_CARGO_FOREGROUND:-0} == 1 ]]; then
    exec "$real" "$@"
fi

gentle=(/usr/bin/chrt -i 0 /usr/bin/nice -n 19 /usr/bin/ionice -c 3 "$real")
task_cgroup=
IFS= read -r task_cgroup < /proc/self/cgroup || true
case "$task_cgroup" in
    */background-build.slice/*) exec "${gentle[@]}" "$@" ;;
esac

# Scopes preserve the terminal, working directory and environment. Disabling
# argument expansion keeps literal dollars and other Cargo arguments intact.
if /usr/bin/systemctl --user is-active --quiet background-build.slice 2>/dev/null; then
    unit="wrysk-cargo-${BASHPID}-${RANDOM}.scope"
    runner=
    stop_build() {
        trap '' INT TERM HUP
        if [[ -n $runner ]]; then
            kill -TERM "$runner" 2>/dev/null || true
        fi
        /usr/bin/systemctl --user stop "$unit" 2>/dev/null || true
        if [[ -n $runner ]]; then
            wait "$runner" 2>/dev/null || true
        fi
        exit "$1"
    }
    trap 'stop_build 130' INT
    trap 'stop_build 143' TERM
    trap 'stop_build 129' HUP
    /usr/bin/systemd-run --user --scope --quiet --collect --unit="$unit" \
        --slice=background-build.slice --expand-environment=no \
        --property=TimeoutStopSec=5s \
        -- "${gentle[@]}" "$@" <&0 &
    runner=$!
    status=0
    wait "$runner" || status=$?
    exit "$status"
fi

# Some agent sandboxes prohibit D-Bus even when the host manager is running.
# Compilation must run on the host so the desktop's disk budget is enforced.
printf '%s\n' 'cargo: cannot access the shared build budget. Rerun this build outside the agent sandbox to enforce its disk limits.' >&2
exit 125
