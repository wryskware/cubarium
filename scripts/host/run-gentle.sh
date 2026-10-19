#!/usr/bin/env bash
# Cargo target runner (installed as ~/.local/bin/run-gentle by install-cargo-hooks.sh):
# `cargo run`, `cargo test` and nextest binaries run at idle CPU and IO priority.
# WRYSK_CARGO_FOREGROUND=1 runs them at normal priority.
set -euo pipefail

if [[ ${WRYSK_CARGO_FOREGROUND:-0} == 1 ]]; then
    exec "$@"
fi
/usr/bin/renice -n 19 -p $$ >/dev/null 2>&1 || true   # absolute niceness 19, not relative
exec /usr/bin/chrt -i 0 /usr/bin/ionice -c 3 "$@"
