# Shared helpers for the build drive layout (source it from bash; it sets no shell options).
#
# Layout: every tree's `target` is a symlink to its own directory
#   <root>/targets/<project>/<name>      (<name>: "main" for the main checkout, else the
#                                          worktree's directory name)
# and each such directory holds a marker file, .wrysk-tree, with the absolute path of the tree
# that owns it. rustc-gentle (scripts/host/rustc-gentle.sh, Cargo's rustc-wrapper) refuses to
# compile into a target that belongs to another tree.
#
# <root> is /build when /build is a mounted btrfs. WRYSK_BUILD_ROOT overrides it (tests use a
# stand-in directory on the same filesystem as the repo).

BUILD_MARKER=.wrysk-tree

# build_root: print the active build root; fail when there is none.
build_root() {
    if [[ -n ${WRYSK_BUILD_ROOT:-} ]]; then
        if [[ ! -d $WRYSK_BUILD_ROOT ]]; then
            printf 'WRYSK_BUILD_ROOT=%s is not a directory\n' "$WRYSK_BUILD_ROOT" >&2
            return 1
        fi
        printf '%s\n' "${WRYSK_BUILD_ROOT%/}"
        return 0
    fi
    local dev mnt fs rest top=
    while read -r dev mnt fs rest; do
        [[ $mnt == /build ]] && top=$fs   # the last entry is the one mounted on top
    done < /proc/self/mounts
    [[ $top == btrfs ]] || return 1
    printf '/build\n'
}

# tree_top <path>: the top of the git tree containing <path>.
tree_top() { git -C "$1" rev-parse --show-toplevel; }

# main_root <path>: the main checkout of the repository <path> belongs to.
main_root() {
    local common
    common=$(git -C "$1" rev-parse --path-format=absolute --git-common-dir) || return 1
    dirname "$common"
}

# tree_name <tree> <main>: the directory name under <root>/targets/<project>/.
tree_name() {
    local tree=$1 main=$2 base
    if [[ $tree == "$main" ]]; then
        printf 'main\n'
        return
    fi
    base=$(basename "$tree")
    # Codex worktrees are <id>/cubarium: keep the id so names stay distinct.
    if [[ $base == "$(basename "$main")" || $base == main ]]; then
        base="$(basename "$(dirname "$tree")")-$base"
    fi
    printf '%s\n' "$base"
}

# target_home <root> <main> <name>
target_home() { printf '%s/targets/%s/%s\n' "$1" "$(basename "$2")" "$3"; }

# ensure_target_ignored <main>: a `target` symlink is not a directory, so `/target/` in an old
# branch's .gitignore misses it; info/exclude covers every worktree of the repository.
ensure_target_ignored() {
    local exclude="$1/.git/info/exclude"
    [[ -d $1/.git ]] || return 0
    mkdir -p "$(dirname "$exclude")"
    if ! grep -qxF '/target' "$exclude" 2>/dev/null; then
        printf '%s\n' '/target' >> "$exclude"
    fi
}

# Running compilers and binaries, read once per script: PROC_CWDS / PROC_ARGS hold the working
# directory and argv (NUL replaced by spaces) of cargo, rustc and build-script processes;
# PROC_EXES holds every process's executable path (a test or sim binary running out of a target).
PROC_CWDS=()
PROC_ARGS=()
PROC_EXES=()
snapshot_procs() {
    PROC_CWDS=()
    PROC_ARGS=()
    PROC_EXES=()
    local dir comm cwd args
    mapfile -t PROC_EXES < <(find /proc -mindepth 2 -maxdepth 2 -name exe -printf '%l\n' 2>/dev/null)
    for dir in /proc/[0-9]*; do
        IFS= read -r comm 2>/dev/null < "$dir/comm" || continue
        case $comm in
            cargo|cargo-*|rustc|rustdoc|build-script-*|build_script_*) ;;
            *) continue ;;
        esac
        cwd=$(readlink "$dir/cwd" 2>/dev/null) || cwd=
        args=$(tr '\0' ' ' < "$dir/cmdline" 2>/dev/null) || args=
        PROC_CWDS+=("$cwd")
        PROC_ARGS+=("$args")
    done
}

# in_tree <path> <tree>: true when <path> is <tree> or inside it, but not inside a worktree
# nested under it (.claude/worktrees/<name> lives inside the main checkout).
in_tree() {
    local path=$1 tree=${2%/}
    [[ $path == "$tree" || $path == "$tree"/* ]] || return 1
    [[ $path == "$tree"/.claude/worktrees/* ]] && return 1
    return 0
}

# tree_busy <tree> [<target dir>...]: true when a compiler's working directory or an argument
# lies in <tree> or a <target dir>, or a process runs an executable from a <target dir>.
# Call snapshot_procs first.
tree_busy() {
    local tree=${1%/} item word dir
    shift
    for item in "${PROC_CWDS[@]}"; do
        in_tree "$item" "$tree" && return 0
        for dir in "$@"; do
            [[ -n $dir ]] && in_tree "$item" "$dir" && return 0
        done
    done
    for item in "${PROC_ARGS[@]}"; do
        for word in $item; do
            in_tree "$word" "$tree" && return 0
            for dir in "$@"; do
                [[ -n $dir ]] && in_tree "$word" "$dir" && return 0
            done
        done
    done
    for item in "${PROC_EXES[@]}"; do
        for dir in "$@"; do
            [[ -n $dir ]] && in_tree "$item" "$dir" && return 0
        done
    done
    return 1
}

# human <bytes>
human() { numfmt --to=iec --suffix=B "${1:-0}" 2>/dev/null || printf '%sB\n' "${1:-0}"; }
