#!/usr/bin/env bash
# Replace the PATH cargo wrapper with Cargo's own hooks (Wrysk, 2026-10-18):
#   ~/.local/bin/rustc-gentle   build.rustc-wrapper: idle-priority rustc + shared-target guard
#   ~/.local/bin/run-gentle     target runner: idle-priority run/test binaries
#   ~/.cargo/config.toml        [build] rustc-wrapper, [target.x86_64-unknown-linux-gnu] runner
# and retire ~/.local/bin/cargo (renamed aside) and background-build.slice (disabled; a slice in
# use is not stopped). Builds now write to /build, so the slice's IO caps on the system drive
# guard nothing; [build] jobs stays as it is.
#
#   bash scripts/host/install-cargo-hooks.sh [--dry-run]
set -euo pipefail

here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
bin=$HOME/.local/bin
config=$HOME/.cargo/config.toml
stamp=$(date +%Y%m%d-%H%M%S)
dry=0
[[ ${1:-} == --dry-run ]] && dry=1

run() { if ((dry)); then printf 'would: %s\n' "$*"; else "$@"; fi; }

for name in rustc-gentle run-gentle; do
    bash -n "$here/$name.sh"
    run install -m 0755 "$here/$name.sh" "$bin/$name"
done

# Cargo config: keep everything there, set the two keys.
if ((dry)); then
    printf 'would set build.rustc-wrapper and target.x86_64-unknown-linux-gnu.runner in %s\n' "$config"
else
    mkdir -p "$(dirname "$config")"
    [[ -f $config ]] && cp -- "$config" "$config.bak-$stamp"
    python3 - "$config" "$bin" <<'EOF'
import re, sys, tomllib
path, bin_dir = sys.argv[1], sys.argv[2]
try:
    text = open(path).read()
except FileNotFoundError:
    text = ""
tomllib.loads(text)  # refuse to edit a file that does not parse

def set_key(text, table, key, value):
    line = f'{key} = "{value}"'
    header = re.compile(rf'^\[{re.escape(table)}\]\s*$', re.M)
    m = header.search(text)
    if not m:
        return text.rstrip("\n") + f"\n\n[{table}]\n{line}\n"
    start = m.end()
    nxt = re.compile(r'^\[', re.M).search(text, start)
    end = nxt.start() if nxt else len(text)
    body = text[start:end]
    key_re = re.compile(rf'^{re.escape(key)}\s*=.*$', re.M)
    body = key_re.sub(line, body) if key_re.search(body) else body.rstrip("\n") + f"\n{line}\n" + ("\n" if nxt else "")
    return text[:start] + body + text[end:]

text = set_key(text, "build", "rustc-wrapper", f"{bin_dir}/rustc-gentle")
text = set_key(text, "target.x86_64-unknown-linux-gnu", "runner", f"{bin_dir}/run-gentle")
tomllib.loads(text)
open(path, "w").write(text)
EOF
fi

# Retire the PATH wrapper: plain `cargo` resolves to rustup's again.
if [[ -e $bin/cargo && ! -L $bin/cargo ]]; then
    run mv -- "$bin/cargo" "$bin/cargo.retired-$stamp"
fi

# The slice: disable only, so builds running in it now are not stopped.
if systemctl --user cat background-build.slice >/dev/null 2>&1; then
    run systemctl --user disable background-build.slice || true
fi

if ((!dry)); then
    hash -r 2>/dev/null || true
    printf '\ncargo is now: %s\n' "$(command -v cargo)"
    printf '%s:\n' "$config"
    cat -- "$config"
fi
