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

# ---------------------------------------------------------------- btrfs subvolume targets
# Each tree's target is its own btrfs subvolume: seed-target.sh snapshots the source tree's
# target (a snapshot shares every block and costs a few metadata writes), and a removed tree's
# target goes with one `btrfs subvolume delete`, which returns at once while the btrfs cleaner
# frees the space in the background. An unprivileged delete needs the mount option
# user_subvol_rm_allowed; without it the target is emptied with rm -rf at the lowest best-effort IO priority and
# the empty subvolume removed with rmdir (allowed unprivileged since Linux 4.18).

# BG_IONICE: the IO class for background deletes and copies: best-effort at the lowest priority.
# Not idle (-c 3): /build's scheduler is BFQ, which can starve idle-class IO, and an idle-class
# writer holding a btrfs transaction commit stalls every writer behind it.
BG_IONICE=(ionice -c 2 -n 7)

# build_slice_ready: true when background-build.slice (the user slice that budgets build IO on
# the build drive: IOWeight=10, read/write caps) can take a transient scope.
# WRYSK_BUILD_SLICE=none says no (tests).
build_slice_ready() {
    [[ ${WRYSK_BUILD_SLICE:-auto} != none ]] || return 1
    command -v systemd-run > /dev/null || return 1
    [[ $(systemctl --user show -p LoadState --value background-build.slice 2>/dev/null) == loaded ]]
}

# reexec_in_build_slice <command...>: exec the command (the calling script again) inside background-build.slice
# (a transient scope; the environment carries over) unless it already runs there. Without the
# slice it says so on stderr and returns, and the script runs plain.
reexec_in_build_slice() {
    [[ -z ${WRYSK_IN_BUILD_SLICE:-} ]] || return 0
    export WRYSK_IN_BUILD_SLICE=1
    if build_slice_ready; then
        exec systemd-run --user --scope --slice=background-build.slice --quiet -- "$@"
    fi
    printf 'note: background-build.slice is not available; running without its IO budget: %s\n' "$*" >&2
}

# is_subvol <path>: true when <path> is the root of a btrfs subvolume (inode 256 on btrfs).
is_subvol() {
    [[ -d $1 && ! -L $1 ]] || return 1
    [[ $(stat -f -c %T -- "$1" 2>/dev/null) == btrfs ]] || return 1
    [[ $(stat -c %i -- "$1" 2>/dev/null) == 256 ]]
}

# subvol_rm_allowed <path>: true when this user may `btrfs subvolume delete` under <path>.
# WRYSK_SUBVOL_RM=delete|rm forces the answer (tests).
subvol_rm_allowed() {
    case ${WRYSK_SUBVOL_RM:-auto} in
        delete) return 0 ;;
        rm) return 1 ;;
    esac
    ((EUID == 0)) && return 0
    [[ ,$(findmnt -no OPTIONS -T "$1" 2>/dev/null), == *,user_subvol_rm_allowed,* ]]
}

# make_target_dir <dir>: a new, empty target directory: a subvolume where btrfs allows one,
# else a plain directory.
make_target_dir() {
    mkdir -p -- "$(dirname -- "$1")"
    if [[ $(stat -f -c %T -- "$(dirname -- "$1")" 2>/dev/null) == btrfs ]] \
        && btrfs subvolume create -- "$1" > /dev/null 2>&1; then
        return 0
    fi
    mkdir -p -- "$1"
}

# REMOVED_SUBVOL_ID: set by remove_target to the subvolume id it deleted (empty otherwise), so a
# caller can wait for the cleaner (wait_for_cleaner).
REMOVED_SUBVOL_ID=
# remove_target <dir>: delete a target directory now. A subvolume goes by `btrfs subvolume
# delete` when allowed; otherwise (and for a plain directory) rm -rf at idle IO priority.
# Prints one line saying which.
remove_target() {
    local dir=${1%/} id
    REMOVED_SUBVOL_ID=
    [[ -e $dir || -L $dir ]] || return 0
    if is_subvol "$dir"; then
        id=$(btrfs inspect-internal rootid -- "$dir" 2>/dev/null) || id=
        if subvol_rm_allowed "$dir"; then
            if btrfs subvolume delete -- "$dir" > /dev/null 2>&1; then
                REMOVED_SUBVOL_ID=$id
                printf 'deleted subvolume %s (id %s); the btrfs cleaner frees its space in the background\n' "$dir" "${id:-?}"
                return 0
            fi
            printf 'WARNING: btrfs subvolume delete %s failed; falling back to rm -rf at low IO priority\n' "$dir" >&2
        else
            printf 'WARNING: %s is a subvolume but %s is not mounted with user_subvol_rm_allowed;\n' "$dir" \
                "$(findmnt -no TARGET -T "$dir" 2>/dev/null || echo 'its filesystem')" >&2
            printf 'WARNING: falling back to rm -rf at low IO priority, then rmdir (slow, and as much IO as a full delete)\n' >&2
        fi
    fi
    "${BG_IONICE[@]}" nice -n 19 rm -rf -- "$dir"
    [[ -e $dir ]] && rmdir -- "$dir" 2>/dev/null
    if [[ -e $dir ]]; then
        printf 'ERROR: could not remove %s\n' "$dir" >&2
        return 1
    fi
    printf 'removed %s with rm -rf\n' "$dir"
}

# wait_for_cleaner <path> <subvolume id> <gap seconds> <timeout seconds>: wait until the btrfs
# cleaner has dropped a deleted subvolume (`btrfs subvolume sync`, which needs root), or, when
# that is not permitted, sleep <gap> seconds instead.
wait_for_cleaner() {
    local path=$1 id=$2 gap=$3 limit=$4 mnt
    [[ -n $id ]] || return 0
    mnt=$(findmnt -no TARGET -T "$path" 2>/dev/null) || mnt=$path
    if timeout "$limit" btrfs subvolume sync -- "$mnt" "$id" > /dev/null 2>&1; then
        return 0
    fi
    # The sync's tree search needs CAP_SYS_ADMIN; it fails at once without it.
    sleep "$gap"
}

# io_full_avg60: the "full" avg60 of /proc/pressure/io as an integer percent (WRYSK_PSI_IO
# names a stand-in file for tests). Prints 0 when PSI is unavailable.
io_full_avg60() {
    local psi=${WRYSK_PSI_IO:-/proc/pressure/io} kind rest value
    while read -r kind rest; do
        [[ $kind == full ]] || continue
        value=${rest#*avg60=}
        value=${value%% *}
        printf '%d\n' "${value%%.*}"
        return 0
    done < "$psi" 2>/dev/null
    printf '0\n'
}
