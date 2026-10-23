#!/usr/bin/env bash
# Cargo target runner (installed as ~/.local/bin/run-gentle by install-cargo-hooks.sh):
# `cargo run`, `cargo test` and nextest binaries run at idle CPU and IO priority.
# Normal priority only for Wrysk's own terminal: WRYSK_CARGO_FOREGROUND=1 and no agent or lab
# marker (CLAUDECODE, CODEX_*, LABD_TASK), as rustc-gentle decides.
set -euo pipefail

foreground() {
    [[ ${WRYSK_CARGO_FOREGROUND:-0} == 1 && -z ${CLAUDECODE:-} && -z ${LABD_TASK:-} ]] || return 1
    ! compgen -e | grep -q '^CODEX_'
}
if foreground; then
    exec "$@"
fi
/usr/bin/renice -n 19 -p $$ >/dev/null 2>&1 || true   # absolute niceness 19, not relative
exec /usr/bin/chrt -i 0 /usr/bin/ionice -c 3 "$@"
