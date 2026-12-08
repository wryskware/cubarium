#!/usr/bin/env python3
"""Build the app's Godot extension on whichever labd host is free, then install it on the desktop.

    scripts/app-ext-remote.py submit [REF] [--priority 20]   # prints the labd job id and its out dir
    lab wait JOB                                              # (the caller's waiter)
    scripts/app-ext-remote.py install OUT                     # OUT: the out dir `submit` printed

`submit` sends `cargo build -p cubarium-godot --release` at REF (default: the main checkout's HEAD;
uncommitted changes are not built) as an ordinary labd cargo-test job with no host pin: labd places it
on eidolon, vesper or the desktop by room (never the Mac: another arch), at the desktop's rust version.
The library comes home in OUT/test/artifact/ with meta.json (commit, sha256).

`install` refuses while the Godot app runs, checks the library (sha256 against meta.json, every
GLIBC_x.y symbol version it needs <= this host's glibc, `ldd` resolves every dependency), then installs
it with scripts/build-godot-ext.sh --lib (rename over game/bin, never a copy onto the live file) and
records the built commit in game/bin/libcubarium_godot.so.commit.
"""

import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import time

HERE = Path(__file__).resolve().parent
LIB = "libcubarium_godot.so"


def main_checkout():
    common = subprocess.run(["git", "-C", str(HERE), "rev-parse", "--path-format=absolute", "--git-common-dir"],
                            capture_output=True, text=True, check=True).stdout.strip()
    return Path(common).parent


def godot_app_running():
    """The app-ext-build.sh test: a Godot process on the game project that is not headless."""
    out = subprocess.run(["pgrep", "-af", "godot"], capture_output=True, text=True).stdout
    for line in out.splitlines():
        if any(skip in line for skip in ("pm-shell", "headless", "app-ext", "pgrep")):
            continue
        if re.search(r"--path|Cubarium|/game", line):
            return line
    return None


def glibc_needed(path):
    """The highest GLIBC_x.y symbol version the library needs, as a tuple (or None)."""
    out = subprocess.run(["objdump", "-T", str(path)], capture_output=True, text=True, check=True).stdout
    versions = {tuple(int(p) for p in v.split(".")) for v in re.findall(r"GLIBC_([0-9]+(?:\.[0-9]+)+)", out)}
    return max(versions) if versions else None


def glibc_here():
    return tuple(int(p) for p in os.confstr("CS_GNU_LIBC_VERSION").split()[1].split("."))


def submit(args):
    repo = main_checkout()
    sha = subprocess.run(["git", "-C", str(repo), "rev-parse", "--verify", args.ref + "^{commit}"],
                         capture_output=True, text=True, check=True).stdout.strip()
    label = f"app-ext-{sha[:9]}-{time.strftime('%m%d-%H%M%S')}"
    out = repo / "runs" / "app-ext" / label
    out.mkdir(parents=True, exist_ok=True)
    spec = {"kind": "cargo-test", "name": label, "repo": str(repo), "commit": sha, "profile": "release",
            "command": ["cargo", "build", "-p", "cubarium-godot", "--release"],
            "artifacts": {LIB: f"release/{LIB}"}, "gpu": False, "threads": args.threads, "mem_gb": args.mem_gb,
            "est_h": 0.4, "timeout_h": 1.5, "priority": args.priority, "out": str(out)}
    path = out / "spec.json"
    path.write_text(json.dumps(spec, indent=1) + "\n")
    if args.dry_run:
        print(path)
        return 0
    lab = HERE / "lab" / "lab"
    r = subprocess.run([str(lab), "submit", str(path)], capture_output=True, text=True)
    sys.stderr.write(r.stderr)
    job = (r.stdout.strip().splitlines() or [""])[0]   # the id is the first line; where it starts follows
    if r.returncode or not job:
        print(f"not submitted (spec {path})", file=sys.stderr)
        return r.returncode or 1
    print(job)
    print(out)
    sys.stderr.write("".join(line + "\n" for line in r.stdout.strip().splitlines()[1:]))
    return 0


def install(args):
    out = Path(args.out).resolve()
    metas = sorted(out.glob("**/artifact/meta.json"))
    if len(metas) != 1:
        sys.exit(f"refused: expected one artifact/meta.json under {out}, found {len(metas)}")
    meta = json.loads(metas[0].read_text())
    lib = metas[0].parent / LIB
    want = meta.get("files", {}).get(LIB)
    if not lib.is_file() or not want:
        sys.exit(f"refused: {lib} or its sha256 in meta.json is missing")
    have = hashlib.sha256(lib.read_bytes()).hexdigest()
    if have != want:
        sys.exit(f"refused: {lib} sha256 {have} is not meta.json's {want} (an incomplete copy?)")
    needed, here = glibc_needed(lib), glibc_here()
    if needed and needed > here:
        sys.exit(f"refused: the library needs GLIBC_{'.'.join(map(str, needed))}, this host has "
                 f"{'.'.join(map(str, here))}")
    ldd = subprocess.run(["ldd", str(lib)], capture_output=True, text=True)
    if ldd.returncode or "not found" in ldd.stdout:
        sys.exit(f"refused: ldd cannot resolve the library's dependencies:\n{ldd.stdout}{ldd.stderr}")
    running = godot_app_running()
    if running:
        sys.exit(f"refused: the Godot app is running ({running.strip()}); close it and run install again")
    repo = main_checkout()
    r = subprocess.run([str(repo / "scripts" / "build-godot-ext.sh"), "--lib", str(lib)], cwd=repo)
    if r.returncode:
        return r.returncode
    record = repo / "game" / "bin" / f"{LIB}.commit"
    temporary = record.with_name(f".{record.name}.new")
    temporary.write_text(f"{meta.get('commit')}\nsha256 {have}\nfrom {out}\ninstalled {time.strftime('%Y-%m-%dT%H:%M:%S%z')}\n")
    temporary.replace(record)
    print(f"installed {LIB} at {meta.get('commit')} (GLIBC needs {'.'.join(map(str, needed or ()))} <= "
          f"{'.'.join(map(str, here))}); recorded in {record}")
    return 0


def parse(argv=None):
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = ap.add_subparsers(dest="cmd", required=True)
    s = sub.add_parser("submit", help="send the release build to labd")
    s.add_argument("ref", nargs="?", default="HEAD", help="commit to build (resolved in the main checkout)")
    s.add_argument("--priority", type=int, default=20)
    s.add_argument("--threads", type=int, default=8)
    # Measured: labd's peak for these builds is 7.2 GB (42 runs to 2026-12-07); 16 kept wardian (14) out.
    s.add_argument("--mem-gb", type=float, default=10)
    s.add_argument("--dry-run", action="store_true", help="write the spec and print its path, submit nothing")
    i = sub.add_parser("install", help="install a finished build into game/bin on this host")
    i.add_argument("out", help="the out dir `submit` printed")
    return ap.parse_args(argv)


if __name__ == "__main__":
    a = parse()
    sys.exit(submit(a) if a.cmd == "submit" else install(a))
