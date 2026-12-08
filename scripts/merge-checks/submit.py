#!/usr/bin/env python3
"""Submit the merge checks for one commit to labd (scripts/merge-checks/README.md).

    scripts/merge-checks/submit.py <sha> [--name LABEL] [--base REF] [--render auto|yes|no]
                                         [--gpu auto|5090|5080|3080ti|3070]
                                         [--godot-tree DIR] [--only JOB,...] [--render-shards N]
                                         [--dry-run]

Prints one line per job: its name and labd's job id. Never waits: `lab wait <id>` (or one waiter
for all of them) is the caller's.

Jobs (LABEL defaults to mc-<sha8>):
  LABEL-suite    cargo-test, CPU: every workspace crate's lib, bin and integration tests except the
                 device-only crates and the device-opening tests (.config/nextest.toml's gpu group)
  LABEL-ws       cargo-test, CPU: cargo check --workspace --all-targets
  LABEL-rtx      cargo-test, CPU: cargo check of cubarium-gpu and cubarium with cubarium/rtx
  LABEL-release  cargo-test, CPU: cargo check --workspace --release --lib --bins --examples
  LABEL-godot    command tree job, any card on any host with Godot (shared): the extension built at
                 the commit, then shell_test, quit_test and cubarium-godot --lib
  LABEL-render-KofN
                 cargo-test, any card (shared), when RENDER_PATHS changed: the gpu group of
                 cubarium-gpu and cubarium under nextest's `render` profile (several device tests
                 at once, NEXTEST_TEST_THREADS from the card's memory: render_threads), split into
                 N shards (--render-shards, default RENDER_SHARDS) by nextest's hash partition,
                 each its own job on whatever card labd gives it; N = 1 is one job, LABEL-render
  LABEL-water    cargo-test, any card (shared), when WATER_PATHS changed: cubarium-water-gpu with
                 CUBARIUM_WATER_GPU_TESTS=1 (its device tests; never set on the render suite)

"Changed" is `git diff --name-only BASE SHA`, BASE defaulting to SHA's first parent (the previous
main for a merge commit).

The GPU jobs' card (--gpu). `auto` (the default, LAB-ANY-GPU 2026-12-06: "they shouldnt even be asking
for a specific card.. the jobs should just be assigned"): the jobs ask labd for any card (gpu = true,
shared, their VRAM peak) and labd gives each the first card that can run it when it starts
(scripts/lab/README.md "Any card"); the card that looks open now is printed for information only. A card
given by name (5090, 5080, 3080ti, 3070) is kept: such jobs never move.

LAB-PORTABLE / LAB-GATE (Wrysk 2026-12-07: "STOP CONFINING JOBS TO A SINGLE MACHINE"): `lab submit`
refuses a job that only one host could run and says why (a memory or thread ask, a local path, a named
card); a named --gpu says confine = "allow" with its why. `lab submit` prints the job id, then where and
when it starts: both are shown per job.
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
from labkit.kinds.command import PORTABLE_TREE_FILES  # noqa: E402

GODOT_DATA_HOME = "/build/scratch/merge-checks-godot/data"   # the desktop Godot runs' user folder

GPU_VRAM_GB = 4        # the render and water jobs' declared VRAM
RESERVE_GB = 3         # labd keeps this free on a card beside the declared peaks (labkit/gpuguard.py)
# The fallback order (labkit/gpuguard.py FALLBACK_LANES): lane -> (host, card memory GB).
FALLBACK = {"5080": ("desktop", 16), "3080ti": ("vesper", 16), "3070": ("wardian", 8)}
CARD_GB = {"5090": 32, **{lane: gb for lane, (_, gb) in FALLBACK.items()}}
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

# The render suite (RENDER-PAR, 2026-12-07). Its device tests used to run one at a time, about 85 min on
# the 5090 and 33-51 min a shard on the laptop cards (MAIN-SHARDS, 2026-12-07), nearly all of it building
# pipelines: wgpu's shader debug info (now off unless WGPU_DEBUG=1) and a full 1 GB driver cache shared
# with the app (now each machine's own, .config/nextest.toml's setup script). The `render` profile runs
# NEXTEST_TEST_THREADS of them at once. Split into shards, each its own labd job on any card, it runs
# across the machines at once. `hash` partitioning puts a test in a shard by its name alone, so a
# shard a watchdog stopped runs the same tests when `lab revive` leaves the passed ones out (`count`
# would deal the remaining tests out again and skip some).
RENDER_SHARDS = 4
RENDER_TESTS = 2000     # the gpu group's size on 2026-12-07 (nextest's "N tests run", four shards)
# Video memory one device test holds at its peak, GiB: the largest process seen was 1.1 GiB, and the six
# heaviest tests at once held 4.4 GiB together, 0.73 each (nvidia-smi every 0.5 s, the 5090, 2026-12-07).
TEST_VRAM_GB = 1.1
RENDER_THREADS_MAX = 8  # beyond this the tests' own compile threads, not the card, are the limit
# A job that asks for any card: 3.3 GiB plus the reserve fits the 3070's free memory beside wardian's
# display (6.7 GiB free on 2026-12-07), so every card can take a shard.
RENDER_THREADS_ANY = 3
# Seconds a test on one card, measured from full runs on 2026-12-07 one at a time: the 5090 1934 tests in
# 4916 s; the 3080 Ti (vesper) 1337 in 9041 s. They stay the caps' basis (a cold cache: a new machine, or
# a shader every pipeline includes was edited). The estimate is the warm one at RENDER_THREADS_ANY.
TEST_S_FAST, TEST_S_SLOW = 2.6, 6.8
# Card seconds a test adds to a warm run three at once (RENDER-FAST, 2026-12-07, measured, then
# extrapolated): a uniform sample of 60 of the gpu group's tests took 11.0 s of the 5090 twice in a
# row (29.4 s of test time), 0.18 s a test; the slow strata are 1-3 s a test alone when warm. The
# laptop cards' hosts are slower (unmeasured warm), so 0.3. Cold (after an edit to a shader most
# pipelines include, or a host that never ran a shard's tests) is TEST_S_SLOW's world: tens of
# seconds for every test that builds a render core.
TEST_S_WARM = 0.3
BUILD_H_WARM, BUILD_H_COLD = 0.1, 0.75   # the tests' build: a warm desktop slot; a remote host's tree


def render_threads(card):
    """How many device tests a render job runs at once on `card` (a lane name, or "any"): as many as the
    card's memory holds beside labd's reserve at TEST_VRAM_GB each, at least one, at most
    RENDER_THREADS_MAX."""
    if card not in CARD_GB:
        return RENDER_THREADS_ANY
    return max(1, min(RENDER_THREADS_MAX, int((CARD_GB[card] - RESERVE_GB) / TEST_VRAM_GB)))


def render_card_minutes(tests=RENDER_TESTS):
    """(warm, cold) card minutes of a whole render check, every shard summed: the warm estimate
    at TEST_S_WARM, the cold one as RENDER-PAR measured it (3,508 card seconds for 2,013 tests three
    at once, a cold driver cache everywhere: 1.74 s a test)."""
    return round(tests * TEST_S_WARM / 60), round(tests * 1.74 / 60)


def render_hours(shards, tests=RENDER_TESTS):
    """(est_h, timeout_h) of one render shard: the estimate warm, several at once, with a warm build;
    the cap as if one at a time on the slowest card with a cold cache and a cold build, half as long
    again for slack."""
    share = tests / shards / 3600
    return round(share * TEST_S_WARM + BUILD_H_WARM, 2), round(share * TEST_S_SLOW * 1.5 + BUILD_H_COLD, 2)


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


def specs(repo, sha, label, base, render, godot_tree, out, card="any", named=False, shards=RENDER_SHARDS):
    gpu = gpu_filter(repo, sha)
    # The device jobs' lane. The RTX 5080 (Wrysk's display card) is for when ComfyUI fills the 5090:
    # labd admits a 5080 task only while the Godot app is closed and the card has the declared memory
    # plus 3 GiB free, one task at a time (no sharing on that lane).
    # "3080ti" is vesper's card (Wrysk's laptop, an ssh host), "3070" wardian's (the display PC, 8 GB).
    remote = card in ("3080ti", "3070")
    # `any`: labd places each job on a card (no selector here: labd sets the card's). A card the
    # caller named stays named (gpu_fallback = false: labd never moves it).
    if card == "any":
        lane = {"gpu": True, "gpu_share": True}
    elif card == "5090":
        lane = {"gpu": "5090", "gpu_share": True, "gpu_fallback": not named}
    else:
        lane = {"gpu": card}
    if remote:
        lane["hosts"] = [FALLBACK[card][0]]
    # Hosted device fixtures refuse the display card unless the test lane is named as well.
    lane_env = {} if card == "any" else {
        "MESA_VK_DEVICE_SELECT": GPU_DEVICES[card], **({"CUBARIUM_TEST_GPU_LANE": card} if card != "5090" else {})}
    # Memory asks from labd's measured peaks (executions.mem_peak_gb, 2026-11-23..12-07) plus headroom,
    # within the smallest host they should reach (wardian takes 14, vesper 24): suite 11.5 -> 12;
    # ws 4.4, rtx 2.5, release 2.9 -> 10; render 7.0 -> 10; water 1.6 -> 6; godot 6.9 -> 10.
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
    # A labd tree job (scripts/lab/README.md "Tree jobs"; LAB-PORTABLE 2026-12-07): on the desktop it runs
    # in godot_tree, which godot-shell.sh checks out at the commit under its lock; on any other host with
    # a card and Godot labd unpacks the commit's source archive and links in tree_files (the fine models,
    # the fonts), and the outputs come home to `out`. One phase: a tree job has no prebuild.
    s["godot"] = {
        "kind": "command", **lane, "vram_gb": 4,
        "tree": str(godot_tree), "commit": sha, "outputs": str(out), "tree_files": godot_tree_files(godot_tree),
        "threads": 8, "mem_gb": 10, "l3": True,
        "timeout_h": 1, "est_h": 0.4, "priority": 10, "done_marker": "DONE", "fail_marker": "FAILED",
        "env": {"LIBGL_ALWAYS_SOFTWARE": "1", "CARGO_BUILD_JOBS": "8",
                # The desktop's runs share one user folder (a warm pipeline cache); elsewhere the
                # script uses the job's own folder there and ignores this.
                "CUBARIUM_CHECK_DATA_HOME": GODOT_DATA_HOME, **lane_env},
        "argv": ["bash", str(script), "test", sha, "{out}"],
    }
    gpu_test = dict(cargo_test, **lane, vram_gb=4, mem_gb=10, env=lane_env)
    render_hits = changed(repo, base, sha, RENDER_PATHS)
    water_hits = changed(repo, base, sha, WATER_PATHS)
    notes = {}
    if render == "yes" or (render == "auto" and render_hits):
        est_h, timeout_h = render_hours(shards)
        command = ["cargo", "nextest", "run", "--profile", "render", "-p", "cubarium-gpu", "-p", "cubarium",
                   "--lib", "--tests", "--no-fail-fast", "-E", gpu]
        # Several device tests at once (.config/nextest.toml's render profile): as many as the card's
        # memory takes, and the job asks labd for that much video memory.
        n = render_threads(card)
        render_test = dict(gpu_test, vram_gb=round(n * TEST_VRAM_GB, 2),
                           env={**lane_env, "NEXTEST_TEST_THREADS": str(n)})
        for k in range(1, shards + 1):
            key = "render" if shards == 1 else f"render-{k}of{shards}"
            part = [] if shards == 1 else ["--partition", f"hash:{k}/{shards}"]
            s[key] = dict(render_test, est_h=est_h, timeout_h=timeout_h, command=[*command, *part])
        notes["render"] = f"{len(render_hits)} renderer/app files changed" + (
            f"; {shards} shards" if shards > 1 else "")
    else:
        notes["render"] = "skipped: no renderer/app files changed"
    if render == "yes" or (render == "auto" and water_hits):
        s["water"] = dict(gpu_test, est_h=0.2, mem_gb=6, command=[
            "cargo", "nextest", "run", "-p", "cubarium-water-gpu", "--lib", "--tests", "--no-fail-fast",
            # The device tests skip without it; nextest hands cargo config [env] to the tests.
            "--config", 'env.CUBARIUM_WATER_GPU_TESTS="1"'])
        notes["water"] = f"{len(water_hits)} water files changed"
    else:
        notes["water"] = "skipped: no water files changed"
    for k, spec in s.items():
        spec["name"] = f"{label}-{k}"
        # A job that can run on one host only is refused at submit, naming why (labkit/spread.py; the
        # default since LAB-GATE), unless the caller named a card (a bench, a card's feature, a proof on
        # one host): that pin is the point, so it says why.
        if named and spec.get("gpu"):
            spec.update(confine="allow", why=f"submit.py --gpu {card}: the caller named this card")
        else:
            spec["confine"] = "refuse"   # labd's default, said out loud
    return s, notes


def godot_tree_files(tree):
    """What the Godot job's tree needs that the commit's source archive leaves out: labd's default
    (the voxel textures, the fine models) and the fonts (never committed). The fonts come from the
    main checkout into the tree first, as godot-shell.sh does on the desktop."""
    fonts = sorted(p.name for p in (main_checkout() / "game/fonts").glob("*.ttf"))
    (tree / "game/fonts").mkdir(parents=True, exist_ok=True)
    for name in fonts:
        if not (tree / "game/fonts" / name).exists():
            shutil.copy2(main_checkout() / "game/fonts" / name, tree / "game/fonts" / name)
    return [*PORTABLE_TREE_FILES, *(f"game/fonts/{name}" for name in fonts)]


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("sha")
    ap.add_argument("--name", help="job name prefix (default mc-<sha8>)")
    ap.add_argument("--base", help="what the commit is compared with for the GPU jobs (default <sha>^1)")
    ap.add_argument("--render", choices=["auto", "yes", "no"], default="auto",
                    help="the render and water jobs: by changed paths (auto), always, or never")
    ap.add_argument("--godot-tree", help="the Godot job's worktree (default <main>/.claude/worktrees/pm-shell)")
    ap.add_argument("--gpu", choices=["auto", "5090", "5080", "3080ti", "3070"], default="auto",
                    help="the card for the godot, render and water jobs: auto (default) asks labd for any card "
                         "(labd places each job when it starts); a named card is kept (benches, a feature)")
    ap.add_argument("--only", help="comma-separated subset of " + ",".join(JOBS) + " (render: every shard)")
    ap.add_argument("--render-shards", type=int, default=RENDER_SHARDS,
                    help=f"split the render suite into N jobs, any card each (default {RENDER_SHARDS}; 1: one job)")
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
    if not named:
        card = "any"
        if only is None or only & {"godot", "render", "water"}:
            looks, why = choose_lane()
            print(f"{label}: GPU jobs ask labd for any card (open now: the {looks}; {why})")
    if a.render_shards < 1:
        sys.exit("submit.py: --render-shards takes 1 or more")
    s, notes = specs(repo, sha, label, base, a.render, tree, out, card, named, a.render_shards)
    if only and not only <= set(JOBS):
        sys.exit(f"submit.py: --only takes {','.join(JOBS)}")
    lab = HERE.parent / "lab" / "lab"
    if any(job_kind_of(k) == "render" for k in s) and (only is None or "render" in only):
        warm, cold = render_card_minutes()
        print(f"{label}-render: expected card time, every shard summed: ~{warm} min warm, "
              f"~{cold} min where the driver caches are cold (a shader edit, a host new to a shard)")
    for job_kind in JOBS:
        if only and job_kind not in only:
            continue
        keys = [k for k in s if job_kind_of(k) == job_kind]
        if not keys:
            print(f"{label}-{job_kind}: {notes[job_kind]}")
            continue
        for k in keys:
            path = out / f"{k}.json"
            path.write_text(json.dumps(s[k], indent=1) + "\n")
            note = f" ({notes[job_kind]})" if job_kind in notes else ""
            if a.dry_run:
                print(f"{s[k]['name']}: {path}{note}")
                continue
            r = subprocess.run([str(lab), "submit", str(path)], capture_output=True, text=True)
            said = r.stdout.strip().splitlines() if r.returncode == 0 else []
            job, where = (said[0], "; ".join(said[1:])) if said else ("", "")   # the id, then where it starts
            err = r.stderr.strip().replace("\n", " ")[-300:]
            print(f"{s[k]['name']}: {job or 'NOT SUBMITTED'}{note}" + (f" ({where})" if where else "")
                  + (f" [{err}]" if err else ""))


def job_kind_of(key):
    """The JOBS entry a spec key belongs to: a render shard's key `render-2of4` is `render`."""
    return "render" if key.startswith("render-") else key


if __name__ == "__main__":
    main()
