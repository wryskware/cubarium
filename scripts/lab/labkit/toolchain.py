"""Rust toolchain parity: cargo work on another host builds with the desktop's own rustc.

The workspace denies warnings, so a newer rustc's deprecations fail a build that passes here:
eidolon's system Rust (Arch 1.99.1) failed two post-merge `cargo check` jobs on `fetch_update`
(2026-10-28) while the desktop runs rustup 1.98.1; the first EC2 launch hit the same (2026-10-10).

  - `local_toolchain()`: this machine's rustc version (`local_nextest()`: its cargo-nextest, for notes).
  - `env_script()`: the one bash prelude every remote cargo command runs under (the build kind's
    native EC2 path and cargo-test's remote path). It selects the toolchain with RUSTUP_TOOLCHAIN,
    so the host's own rustc and its rustup default are never used.
      * homes given (an owned ssh host): RUSTUP_HOME and CARGO_HOME are `<root>/rustup` and
        `<root>/cargo`, labd's own folder there, installed once by `lab bootstrap HOST`; a job
        never installs, and fails with exit 78 when the toolchain is missing.
      * no homes (EC2): the default homes, rustup and the toolchain installed on demand, as before.
  - `bootstrap_script()`: what `lab bootstrap HOST` runs there. It writes only under root:
    `rustup/`, `cargo/` (rustup and its proxies in `cargo/bin`), `tmp/` (the installer's scratch,
    TMPDIR) and `logs/bootstrap.log`; rustup-init runs with --no-modify-path, so no shell profile
    changes and the host's system Rust is left alone (no sudo). Idempotent: each step checks first.
    cargo-nextest is the host's own (eidolon's system package): under the wrapper it runs labd's
    cargo, because it calls the `cargo` first on PATH and RUSTUP_TOOLCHAIN is set.
  - `probe_lines()` / `probe_tools()`: the remote probe lists labd's toolchains under root and any
    cargo-nextest it can run, and placement reads them as tools (`rust-<version>`, `nextest`;
    labkit/hosts.py, Needs).
"""

import os
import re
import shlex
import shutil
import subprocess
import time

RUST_PREFIX = "rust-"
NEXTEST_TOOL = "nextest"
GODOT_TOOL = "godot"           # Godot on PATH (the merge checks' Godot job; LAB-PORTABLE 2026-12-07)
TOOLCHAIN_MISSING_RC = 78      # EX_CONFIG: the host needs `lab bootstrap`
REFRESH_S = 300                # re-read the local versions this often: a rustup update here re-gates hosts

_cache = {}


def _cached(name, read, max_age_s):
    now = time.monotonic()
    hit = _cache.get(name)
    if hit is None or now - hit[0] >= max_age_s:
        hit = _cache[name] = (now, read())
    return hit[1]


def _version(argv, pattern):
    try:
        out = subprocess.run(argv, capture_output=True, text=True, timeout=10).stdout
    except (OSError, subprocess.SubprocessError):
        return None
    match = re.search(pattern, out)
    return match.group(1) if match else None


def _read_toolchain():
    for rustc in (shutil.which("rustc"), os.path.expanduser("~/.cargo/bin/rustc")):
        if rustc:
            found = _version([rustc, "--version"], r"rustc (\d+\.\d+\.\d+)")
            if found:
                return found
    return "stable"


def _read_nextest():
    for binary in (shutil.which("cargo-nextest"), os.path.expanduser("~/.cargo/bin/cargo-nextest")):
        if binary and os.path.exists(binary):
            found = _version([binary, "nextest", "--version"], r"cargo-nextest (\d+\.\d+\.\d+)")
            if found:
                return found
    return None


def local_toolchain(max_age_s=REFRESH_S):
    """This machine's rustc version (for example "1.98.1"); "stable" if rustc can't be read."""
    return _cached("rustc", _read_toolchain, max_age_s)


def local_nextest(max_age_s=REFRESH_S):
    """This machine's `cargo nextest --version` (for example "0.9.145"), or None."""
    return _cached("nextest", _read_nextest, max_age_s)


def rust_tool(version=None):
    """The tool name a cargo task needs: the local toolchain, `rust-1.98.1`."""
    return RUST_PREFIX + (version or local_toolchain())


def is_toolchain_tool(name):
    return name == NEXTEST_TOOL or name.startswith(RUST_PREFIX)


def tool_label(name):
    return f"rust {name[len(RUST_PREFIX):]}" if name.startswith(RUST_PREFIX) else name


def root_expr(root):
    """A shell word for a host root: a leading `~` becomes "$HOME" (quoted, so spaces survive)."""
    if root == "~":
        return '"$HOME"'
    if root.startswith("~/"):
        return '"$HOME"/' + shlex.quote(root[2:])
    return shlex.quote(root)


def homes_exports(homes):
    """RUSTUP_HOME and CARGO_HOME under `homes` (a shell word), cargo's bin first on PATH."""
    return (f'export RUSTUP_HOME={homes}/rustup CARGO_HOME={homes}/cargo; '
            'export PATH="$CARGO_HOME/bin:$PATH"; ')


def _has_toolchain(toolchain):
    return f'compgen -G "$RUSTUP_HOME/toolchains/{toolchain}-*" >/dev/null'


RUSTUP_INSTALL = ("curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y --no-modify-path "
                  "--profile minimal --default-toolchain none")


def env_script(toolchain, homes=None, prelude=""):
    """A `bash -c` script that runs "$@" under `toolchain` (see the module doc). `homes` is a shell
    word naming the folder that holds labd's rustup/ and cargo/ (cargo-test passes "{root}",
    which the daemon fills in with the host's root); None keeps the EC2 path's install on demand.
    `prelude`: shell exports the host's OS needs first (labkit/hostos.py cargo_prelude; "" on Linux)."""
    if prelude:
        return prelude + env_script(toolchain, homes)
    toolchain = shlex.quote(toolchain)
    if homes is None:
        return ('. "$HOME/.cargo/env" 2>/dev/null; '
                f'command -v rustup >/dev/null || {{ {RUSTUP_INSTALL} >/dev/null && . "$HOME/.cargo/env"; }}; '
                f'rustup toolchain install {toolchain} --profile minimal >/dev/null && '
                f'export RUSTUP_TOOLCHAIN={toolchain} && exec "$@"')
    return (homes_exports(homes)
            + f'export RUSTUP_TOOLCHAIN={toolchain} RUSTUP_AUTO_INSTALL=0; '
            + f'[ -x "$CARGO_HOME/bin/cargo" ] && {_has_toolchain(toolchain)} || '
            + f'{{ echo "labd: rust {toolchain} is not installed under $RUSTUP_HOME (run: lab bootstrap HOST)" >&2; '
            + f'exit {TOOLCHAIN_MISSING_RC}; }}; exec "$@"')


def wrap(argv, toolchain, homes=None, name="labd-cargo", prelude=""):
    """argv run under env_script: ["bash", "-c", script, name, *argv]."""
    return ["bash", "-c", env_script(toolchain, homes, prelude), name, *argv]


def bootstrap_script(root, toolchain):
    """The script `lab bootstrap HOST` runs on the host: rustup and `toolchain` under `root` (module
    doc), each step skipped when already in place, all of it appended to <root>/logs/bootstrap.log.
    cargo-nextest is the host's own (Wrysk 2026-10-28: eidolon is a build server, its system
    nextest is fine): it runs whatever `cargo` is first on PATH, which the wrapper makes labd's. The
    last lines report what the probe will see."""
    tc = shlex.quote(toolchain)
    body = f"""
echo "== labd bootstrap $(date -Is 2>/dev/null || date) on $(hostname): rust {tc}, root $R"
if [ -x "$CARGO_HOME/bin/rustup" ]; then
  echo "rustup: present ($("$CARGO_HOME/bin/rustup" --version 2>/dev/null))"
else
  echo "rustup: installing into $CARGO_HOME (--no-modify-path)"
  {RUSTUP_INSTALL}
fi
if {_has_toolchain(tc)}; then
  echo "rust {tc}: present"
else
  echo "rust {tc}: installing"
  rustup toolchain install {tc} --profile minimal
fi
echo "result: $("$CARGO_HOME/bin/rustc" +{tc} --version)"
n=$(command -v cargo-nextest || true)
echo "result: cargo-nextest ${{n:-not on PATH (nextest jobs stay off this host)}} $([ -n "$n" ] && "$n" nextest --version 2>/dev/null | head -1)"
"""
    return ("set -euo pipefail\n"
            f"R={root_expr(root)}\n"
            'mkdir -p "$R/tmp" "$R/logs"\n'
            + homes_exports('"$R"') + "\n"
            + 'export TMPDIR="$R/tmp"\n'
            # rustup-init would stop at a system Rust on PATH (eidolon's Arch rust); -y already skips it.
            + 'export RUSTUP_INIT_SKIP_PATH_CHECK=yes\n'
            + "{" + body + '} 2>&1 | tee -a "$R/logs/bootstrap.log"\n')


def probe_lines(root):
    """Probe script lines: `toolchain <dir>` per toolchain under <root>/rustup, `nextest <version>`
    for the first cargo-nextest in labd's cargo/bin or on the host's PATH, and `godot <path>` when Godot
    is on PATH. Reads only; never starts rustup."""
    r = root_expr(root)
    return (f'for t in {r}/rustup/toolchains/*; do [ -d "$t" ] && echo "toolchain ${{t##*/}}"; done; '
            f'for n in {r}/cargo/bin/cargo-nextest "$(command -v cargo-nextest)"; do [ -x "$n" ] && '
            'echo "nextest $("$n" nextest --version 2>/dev/null | sed -n \'s/^cargo-nextest \\([0-9.]*\\).*/\\1/p\')" && break; done; '
            # Godot on PATH: a job running the app's headless tests goes only to hosts that have it.
            'g=$(command -v godot || command -v godot4 || true); if [ -n "$g" ]; then echo "godot $g"; fi; ')


def probe_tools(info):
    """Tool names a parsed probe shows: `rust-<version>` per installed numeric toolchain, `nextest`."""
    tools = []
    for name in info.get("toolchains", []):
        match = re.match(r"(\d+\.\d+\.\d+)-", name)
        if match:
            tools.append(RUST_PREFIX + match.group(1))
    if info.get("nextest"):
        tools.append(NEXTEST_TOOL)
    if info.get("godot"):
        tools.append(GODOT_TOOL)
    return sorted(set(tools))


def probe_summary(info):
    """`rust 1.98.1, nextest 0.9.145` for host notes, or None when the probe saw nothing."""
    rusts = [t[len(RUST_PREFIX):] for t in probe_tools(info) if t.startswith(RUST_PREFIX)]
    parts = [f"rust {' '.join(rusts)}"] if rusts else []
    if info.get("nextest"):
        parts.append(f"nextest {info['nextest']}")
    return ", ".join(parts) or None


def wrapped(argv):
    """Is argv already under env_script (or another RUSTUP_TOOLCHAIN-setting `bash -c` prelude)?"""
    return len(argv) > 2 and argv[0] == "bash" and argv[1] == "-c" and "RUSTUP_TOOLCHAIN=" in argv[2]
