#!/usr/bin/env bash
# Cargo `build.rustc-wrapper` (installed as ~/.local/bin/rustc-gentle by install-cargo-hooks.sh).
# Cargo calls it as `rustc-gentle <rustc> <args...>`. It
#   - refuses to compile a selected package into a target directory whose `.wrysk-tree` marker
#     names another tree (a copied `target` symlink shares one target: stale rlibs; seed each
#     worktree with scripts/seed-target.sh), and
#   - runs rustc, and the linker it spawns, at idle CPU and IO priority.
# Normal priority only for Wrysk's own terminal: WRYSK_CARGO_FOREGROUND=1 (his interactive fish
# sets it, ~/.config/fish/conf.d/cargo-foreground.fish) and no agent or lab marker (CLAUDECODE,
# CODEX_*, LABD_TASK). Anything else, a process whose environment was cleared included, is gentle.
set -euo pipefail

rustc=$1
shift

if [[ -n ${CARGO_PRIMARY_PACKAGE:-} && -n ${CARGO_MANIFEST_DIR:-} ]]; then
    out= prev=
    for arg in "$@"; do
        if [[ $prev == --out-dir ]]; then out=$arg; break; fi
        case $arg in --out-dir=*) out=${arg#--out-dir=}; break ;; esac
        prev=$arg
    done
    dir=$out
    while [[ -n $dir && ! -e $dir/.wrysk-tree ]]; do
        [[ $dir == */* ]] || { dir=; break; }
        dir=${dir%/*}
    done
    if [[ -n $dir ]]; then
        owner=$(<"$dir/.wrysk-tree")
        rel=${CARGO_MANIFEST_DIR#"$owner"}
        if [[ $rel == "$CARGO_MANIFEST_DIR" || $rel == /.claude/worktrees/* ]]; then
            printf 'rustc-gentle: target %s belongs to %s, not to %s.\n' "$dir" "$owner" "$CARGO_MANIFEST_DIR" >&2
            printf 'Give this tree its own target: scripts/seed-target.sh <worktree>\n' >&2
            exit 2
        fi
    fi
fi

foreground() {
    [[ ${WRYSK_CARGO_FOREGROUND:-0} == 1 && -z ${CLAUDECODE:-} && -z ${LABD_TASK:-} ]] || return 1
    ! compgen -e | grep -q '^CODEX_'
}
if foreground; then
    exec "$rustc" "$@"
fi
/usr/bin/renice -n 19 -p $$ >/dev/null 2>&1 || true   # absolute niceness 19, not relative
exec /usr/bin/chrt -i 0 /usr/bin/ionice -c 3 "$rustc" "$@"
