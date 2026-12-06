#!/usr/bin/env python3
"""Submit the merge checks for one commit to labd (scripts/merge-checks/README.md).

    scripts/merge-checks/submit.py <sha> [--name LABEL] [--base REF] [--render auto|yes|no]
                                         [--gpu auto|5090|5080|3080ti|3070]
                                         [--godot-tree DIR] [--only JOB,...] [--dry-run]

Prints one line per job: its name and labd's job id. Never waits: `lab wait <id>` (or one waiter
for all of them) is the caller's.

Jobs (LABEL defaults to mc-<sha8>):
  LABEL-suite    cargo-test, CPU: every workspace crate's lib, bin and integration tests except the
                 device-only crates and the device-opening tests (.config/nextest.toml's gpu group)
  LABEL-ws       cargo-test, CPU: cargo check --workspace --all-targets
  LABEL-rtx      cargo-test, CPU: cargo check of cubarium-gpu and cubarium with cubarium/rtx
  LABEL-release  cargo-test, CPU: cargo check --workspace --release --lib --bins --examples
  LABEL-godot    command, 5090 lane (shared): the extension built at the commit (CPU prebuild),
                 then shell_test, quit_test and cubarium-godot --lib
  LABEL-render   cargo-test, 5090 lane (shared), when RENDER_PATHS changed: the gpu group of
                 cubarium-gpu and cubarium
  LABEL-water    cargo-test, 5090 lane (shared), when WATER_PATHS changed: cubarium-water-gpu with
                 CUBARIUM_WATER_GPU_TESTS=1 (its device tests; never set on the render suite)

"Changed" is `git diff --name-only BASE SHA`, BASE defaulting to SHA's first parent (the previous
main for a merge commit).

The GPU jobs' card (--gpu, LAB-UNBLOCK 2026-12-06: ComfyUI filled the 5090 and the render suite did not
finish on any commit all day). `auto` (the default) picks at submit time and prints its choice: the 5090
when it has the render job's VRAM plus labd's 3 GiB reserve free now (labd may still move it to another
card later if the 5090 fills before it starts); else the first of the desktop 5080 (only while
/build/cubarium-tools/allow-5080 exists and the Godot app is closed), vesper's 3080 Ti and wardian's
3070 (8 GB: only when the job's VRAM plus the reserve fits) that has it free; else the 5090 (labd's own
fallback then decides). A card given by name is kept: such jobs never move.
"""

import argparse
import json
import os
import re
import shutil
import subprocess
import sys
import tomllib
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent / "lab"))
from labkit.core import GPU_DEVICES  # noqa: E402  (the lanes' selectors, one table for labd and here)

GPU_VRAM_GB = 4        # the render and water jobs' declared VRAM
RESERVE_GB = 3         # labd keeps this free on a card beside the declared peaks (labkit/gpuguard.py)
# The fallback order (labkit/gpuguard.py FALLBACK_LANES): lane -> (host, card memory GB).
FALLBACK = {"5080": ("desktop", 16), "3080ti": ("vesper", 16), "3070": ("wardian", 8)}
ALLOW_5080 = Path("/build/cubarium-tools/allow-5080")

# Crates whose tests are covered by another job, never the CPU suite: the renderer and the GPU
# water (their tests open a device; the render and water jobs run them on the 5090), and the
# Godot extension (the Godot job runs its lib tests against the app's own debug build). Every
# other workspace member is in the suite by `--workspace`, so a new crate needs no edit here.
SUITE_EXCLUDE = ["cubarium-gpu", "cubarium-water-gpu", "cubarium-godot"]

# A change under any of these submits the render suite: the renderer, the app crates, and what
# they draw from (cubarium-voxel: the world the renderer reads; the GPU water reads it too).
RENDER_PATHS = ["crates/cubarium/", "crates/cubarium-gpu/", "crates/cubarium-render/", "crates/cubarium-godot/",
                "crates/cubarium-session/", "crates/cubarium-water-gpu/", "crates/cubarium-voxel/",
                ".config/nextest.toml", "Cargo.toml", "Cargo.lock"]
# A change under any of these submits the GPU water's device tests.
WATER_PATHS = ["crates/cubarium-water-gpu/", "crates/cubarium-voxel/", "crates/cubarium-rules/",
               ".config/nextest.toml", "Cargo.toml", "Cargo.lock"]

JOBS = ["suite", "ws", "rtx", "release", "godot", "render", "water"]


def git(repo, *args):
    return subprocess.run(["git", "-C", str(repo), *args], capture_output=True, text=True, check=True).stdout


def main_checkout():
    """The repository labd snapshots: the main checkout this script's tree belongs to (a worktree
    shares its objects, so a commit made in one is there)."""
    common = git(HERE, "rev-parse", "--path-format=absolute", "--git-common-dir").strip()
    return Path(common).parent


def gpu_filter(repo, sha):
    """The nextest filter of the `gpu` test group at `sha`: every test that opens a device."""
    config = tomllib.loads(git(repo, "show", f"{sha}:.config/nextest.toml"))
    for o in config.get("profile", {}).get("default", {}).get("overrides", []):
        if o.get("test-group") == "gpu":
            return o["filter"]
    sys.exit("submit.py: .config/nextest.toml has no override with test-group = 'gpu'")


def changed(repo, base, sha, paths):
    files = git(repo, "diff", "--name-only", base, sha).split()
    return [f for f in files if f.startswith(tuple(paths))]


def free_gib(lane, address=None, run=subprocess.run):
    """GiB free on a lane's card now (nvidia-smi; over ssh for a remote host), or None if unreadable."""
    query = ["nvidia-smi", "--query-gpu=memory.free", "-i", "1" if lane == "5080" else "0",
             "--format=csv,noheader,nounits"]
    argv = ["ssh", "-o", "BatchMode=yes", "-o", "ConnectTimeout=5", address, " ".join(query)] if address else query
    try:
        done = run(argv, capture_output=True, text=True, timeout=10)
        return float(done.stdout.strip()) / 1024 if done.returncode == 0 else None
    except (OSError, ValueError, subprocess.TimeoutExpired):
        return None


def app_running(run=subprocess.run):
    """The Godot app (run-game.sh: godot ... --path <repo>/game) is open: the 5080 is Wrysk's then."""
    pattern = r"(^|/)(godot[^ /]*|Godot[^ /]*)([[:space:]]|$).*--path[ =]([^ ]*/)?game([[:space:]]|$)"
    try:
        return run(["pgrep", "-f", pattern], capture_output=True, text=True, timeout=5).returncode == 0
    except (OSError, subprocess.TimeoutExpired):
        return True   # unknown: keep off the display card


def host_addresses():
    """ssh address per host from labd's hosts.toml (LABD_HOSTS, else the repo's)."""
    path = Path(os.environ.get("LABD_HOSTS") or main_checkout() / "config/lab/hosts.toml")
    try:
        hosts = tomllib.loads(path.read_text()).get("hosts", {})
    except (OSError, ValueError):
        return {}
    return {name: h.get("address") or f"{name}.local" for name, h in hosts.items()}


def choose_lane(vram=GPU_VRAM_GB, free=free_gib, app=app_running, allow=ALLOW_5080, addresses=None):
    """(lane, why) for the GPU jobs at submit time (module docstring)."""
    need = vram + RESERVE_GB
    have = free("5090")
    if have is not None and have >= need:
        return "5090", f"the 5090 has {have:.1f} GiB free (needs {need:g})"
    notes = [f"5090 {'unreadable' if have is None else f'{have:.1f} GiB free'}"]
    addresses = host_addresses() if addresses is None else addresses
    for lane, (host, size) in FALLBACK.items():
        if need > size:
            notes.append(f"{lane}: {need:g} GiB does not fit its {size} GB")
            continue
        if lane == "5080":
            if not Path(allow).exists():
                notes.append("5080: closed to agents (no allow-5080)")
                continue
            if app():
                notes.append("5080: the Godot app is open")
                continue
        left = free(lane, None if lane == "5080" else addresses.get(host, f"{host}.local"))
        if left is not None and left >= need:
            return lane, f"{'; '.join(notes)}; the {lane} ({host}) has {left:.1f} GiB free"
        notes.append(f"{lane}: {'unreachable' if left is None else f'{left:.1f} GiB free'}")
    return "5090", f"{'; '.join(notes)}: no card has it now; labd waits on the 5090 and moves it when one does"


def specs(repo, sha, label, base, render, godot_tree, out, card="5090", named=True):
    gpu = gpu_filter(repo, sha)
    # The device jobs' lane. The RTX 5080 (Wrysk's display card) is for when ComfyUI fills the 5090:
    # labd admits a 5080 task only while the Godot app is closed and the card has the declared memory
    # plus 3 GiB free, one task at a time (no sharing on that lane).
    # "3080ti" is vesper's card (Wrysk's laptop, an ssh host): for the cargo device jobs when the desktop
    # is full. The godot job builds in one shared tree on the desktop, so it stays on the 5090.
    # "3070" is wardian's card (the display PC, an ssh host), the same way (8 GB).
    remote = card in ("3080ti", "3070")
    # A card the caller named stays named (gpu_fallback = false: labd never moves it); an `auto` 5090
    # may still move to another card when the 5090 fills before it starts.
    lane = {"gpu": "5090", "gpu_share": True, "gpu_fallback": not named} if card == "5090" else {"gpu": card}
    if remote:
        lane["hosts"] = [FALLBACK[card][0]]
    godot_lane = {"gpu": "5090", "gpu_share": True} if remote else lane
    select = GPU_DEVICES[card]
    # Hosted device fixtures refuse the display card unless the test lane is named as well.
    lane_env = {"MESA_VK_DEVICE_SELECT": select, **({"CUBARIUM_TEST_GPU_LANE": card} if card != "5090" else {})}
    cargo_test = {"kind": "cargo-test", "repo": str(repo), "commit": sha, "profile": "debug", "gpu": False,
                  "threads": 8, "mem_gb": 10, "timeout_h": 1.5}
    s = {}
    s["suite"] = dict(cargo_test, est_h=0.6, mem_gb=12, priority=46, command=[
        "cargo", "nextest", "run", "--workspace", *[a for p in SUITE_EXCLUDE for a in ("--exclude", p)],
        # Explicit targets: a bare `nextest run` also links every debug example (43 GB a slot).
        "--lib", "--bins", "--tests", "--no-fail-fast", "-E", f"not ({gpu})"])
    s["ws"] = dict(cargo_test, est_h=0.3, priority=54, command=["cargo", "check", "--workspace", "--all-targets"])
    s["rtx"] = dict(cargo_test, est_h=0.3, priority=54, command=[
        "cargo", "check", "-p", "cubarium-gpu", "-p", "cubarium", "--features", "cubarium/rtx", "--all-targets"])
    # Release type-checks with debug_assertions off: a `#[cfg(debug_assertions)]` item used from
    # code that release still compiles (a `debug_assert!` body) fails here, as do release-only
    # warnings. Tests and benches are left out: cfg(test) code is never shipped.
    s["release"] = dict(cargo_test, est_h=0.4, priority=54, profile="release", command=[
        "cargo", "check", "--workspace", "--release", "--lib", "--bins", "--examples"])
    script = out / "godot-shell.sh"
    s["godot"] = {
        "kind": "command", **godot_lane, "vram_gb": 4,
        "threads": 8, "mem_gb": 16, "l3": True, "local_only": True, "cwd": str(godot_tree),
        "timeout_h": 1, "est_h": 0.4, "priority": 10, "done_marker": "DONE", "fail_marker": "FAILED",
        "env": {"LIBGL_ALWAYS_SOFTWARE": "1", "CARGO_BUILD_JOBS": "8",
                **({"MESA_VK_DEVICE_SELECT": "10de:2b85!"} if remote else lane_env)},
        "prebuild": ["bash", str(script), "build", sha, "{out}"],
        "argv": ["bash", str(script), "test", sha, "{out}"],
    }
    gpu_test = dict(cargo_test, **lane, vram_gb=4, mem_gb=24, env=lane_env)
    render_hits = changed(repo, base, sha, RENDER_PATHS)
    water_hits = changed(repo, base, sha, WATER_PATHS)
    notes = {}
    if render == "yes" or (render == "auto" and render_hits):
        s["render"] = dict(gpu_test, est_h=0.5, command=[
            "cargo", "nextest", "run", "-p", "cubarium-gpu", "-p", "cubarium", "--lib", "--tests",
            "--no-fail-fast", "-E", gpu])
        notes["render"] = f"{len(render_hits)} renderer/app files changed"
    else:
        notes["render"] = "skipped: no renderer/app files changed"
    if render == "yes" or (render == "auto" and water_hits):
        s["water"] = dict(gpu_test, est_h=0.2, command=[
            "cargo", "nextest", "run", "-p", "cubarium-water-gpu", "--lib", "--tests", "--no-fail-fast",
            # The device tests skip without it; nextest hands cargo config [env] to the tests.
            "--config", 'env.CUBARIUM_WATER_GPU_TESTS="1"'])
        notes["water"] = f"{len(water_hits)} water files changed"
    else:
        notes["water"] = "skipped: no water files changed"
    for k, spec in s.items():
        spec["name"] = f"{label}-{k}"
    return s, notes


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("sha")
    ap.add_argument("--name", help="job name prefix (default mc-<sha8>)")
    ap.add_argument("--base", help="what the commit is compared with for the GPU jobs (default <sha>^1)")
    ap.add_argument("--render", choices=["auto", "yes", "no"], default="auto",
                    help="the render and water jobs: by changed paths (auto), always, or never")
    ap.add_argument("--godot-tree", help="the Godot job's worktree (default <main>/.claude/worktrees/pm-shell)")
    ap.add_argument("--gpu", choices=["auto", "5090", "5080", "3080ti", "3070"], default="auto",
                    help="the card for the godot, render and water jobs: auto (default) picks the 5090 if it has "
                         "the VRAM free now, else the first open fallback with it (5080 only with the allow "
                         "marker and the app closed; 3080ti vesper, 3070 wardian: render and water there, godot "
                         "stays on the 5090); a named card is kept")
    ap.add_argument("--only", help="comma-separated subset of " + ",".join(JOBS))
    ap.add_argument("--dry-run", action="store_true", help="write and print the specs, submit nothing")
    a = ap.parse_args()

    repo = main_checkout()
    # Refs resolve where the command is run (HEAD is a worktree's own); labd compares 40 chars.
    here = Path.cwd() if subprocess.run(["git", "rev-parse", "--git-dir"], capture_output=True).returncode == 0 else repo
    sha = git(here, "rev-parse", "--verify", a.sha + "^{commit}").strip()
    assert re.fullmatch(r"[0-9a-f]{40}", sha), sha
    base = git(here, "rev-parse", "--verify", (a.base or sha + "^1") + "^{commit}").strip()
    label = a.name or f"mc-{sha[:8]}"
    tree = Path(a.godot_tree or repo / ".claude/worktrees/pm-shell")
    if not (tree / ".git").exists():
        sys.exit(f"submit.py: the Godot job's worktree {tree} is missing "
                 f"(git -C {repo} worktree add --detach {tree}; then scripts/seed-target.sh {tree})")
    out = repo / "runs" / "merge-checks" / label
    out.mkdir(parents=True, exist_ok=True)
    # The Godot job runs this copy: the tree that submitted may be gone by the time it starts.
    shutil.copy2(HERE / "godot-shell.sh", out / "godot-shell.sh")

    card, named = a.gpu, a.gpu != "auto"
    only = set(a.only.split(",")) if a.only else None
    if not named and (only is None or only & {"godot", "render", "water"}):
        card, why = choose_lane()
        print(f"{label}: GPU jobs on the {card}: {why}")
    elif not named:
        card = "5090"
    s, notes = specs(repo, sha, label, base, a.render, tree, out, card, named)
    if only and not only <= set(JOBS):
        sys.exit(f"submit.py: --only takes {','.join(JOBS)}")
    lab = HERE.parent / "lab" / "lab"
    for k in JOBS:
        if only and k not in only:
            continue
        if k not in s:
            print(f"{label}-{k}: {notes[k]}")
            continue
        path = out / f"{k}.json"
        path.write_text(json.dumps(s[k], indent=1) + "\n")
        if a.dry_run:
            print(f"{s[k]['name']}: {path}" + (f" ({notes[k]})" if k in notes else ""))
            continue
        r = subprocess.run([str(lab), "submit", str(path)], capture_output=True, text=True)
        job = (r.stdout.strip().splitlines() or [""])[-1]
        err = r.stderr.strip().replace("\n", " ")[-300:]
        print(f"{s[k]['name']}: {job or 'NOT SUBMITTED'}" + (f" ({notes[k]})" if k in notes else "")
              + (f" [{err}]" if err else ""))


if __name__ == "__main__":
    main()
