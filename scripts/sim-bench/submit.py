#!/usr/bin/env python3
"""SIM-BENCH: submit one saved-world timing job for a base and one or more tips (README.md here).

    scripts/sim-bench/submit.py --base REF --tip REF [--tip REF ...] [--no-submit]
        [--base-set KNOB=VALUE ...] [--set KNOB=VALUE ...]
        [--water cpu|gpu] [--save DIR] [--tip-save DIR] [--tip-set N:KNOB=VALUE ...]
        [--threads N] [--warm 400] [--ticks 1200] [--window 200] [--rain dry,steady]

Prepares, under <main checkout>/runs/sim-bench/<stamp>-<base8>-<tip8>/prep/: a `git archive` of
each commit (labd's source exclusions), the bench scripts and legacy probe (put into a commit whose
own probe lacks tick_ms), run-study.py and the fixture; writes spec.json beside it and
`lab submit`s it. Arms per condition: base, each tip, base again (the base twice shows the noise).
The job runs on eidolon (named: labd has no CPU "quiet host" need; see README), owns all its threads.
`--water gpu` times the 5090 lane's exclusive phase; with `--host H` it times H's own card: on H's labd
lane when hosts.toml gives H one (vesper's "3080ti"), else named by `--remote-gpu` (no lane). A basic-renders
lane (eidolon's "5600xt", labkit/core.py BASIC_GPU_LANES) is refused: it never times.
A macOS host (hosts.toml os = "darwin": the MacBook, space-puter) runs the CPU bench unpinned at its
own thread count with the memory its max_mem_gb allows; `--water gpu` there is refused (Metal first).
"""

import argparse
import json
from pathlib import Path
import shlex
import shutil
import subprocess
import sys
import time
from uuid import uuid4

from run import PROBE_PATH, arm_command, supports_sets

HERE = Path(__file__).resolve().parent
# The GPU desktop job: 10 sim threads by default, and labd asked for the sim threads + 2
# (12 on one L3 group), which fits beside ordinary desktop load; 14 did not (labd kept it
# "waiting for outside load to drop").
GPU_SIM_THREADS = 10
GPU_JOB_EXTRA_THREADS = 2
TREE = HERE.parents[1]
sys.path.insert(0, str(TREE / "scripts/lab"))
from labkit.core import GPU_DEVICES, basic_lane, basic_lane_refusal, gpu_adapter, remote_lane  # noqa: E402
# The GPU water's declared peak (World 5 water plus the probe's buffers): the 5090 job's vram_gb,
# and a remote lane's default (--vram-gb).
GPU_VRAM_GB = 6
# labkit/kinds/build.py SOURCE_EXCLUDES: what the remote cargo-test archives leave out.
EXCLUDES = ("art", "design", "captures", "runs", "graft", "docs", "spikes", "assets/voxel-textures")


def git(*args, cwd=TREE):
    return subprocess.run(["git", *args], cwd=cwd, check=True, capture_output=True, text=True).stdout.strip()


def assignment(text):
    knob, sep, value = text.partition("=")
    if not sep or not knob.strip() or not value.strip():
        raise argparse.ArgumentTypeError(f"{text!r}: expected KNOB=VALUE")
    return text


def tip_assignment(text):
    index, sep, rest = text.partition(":")
    if not sep or not index.strip().isdigit() or int(index) < 1:
        raise argparse.ArgumentTypeError(f"{text!r}: expected N:KNOB=VALUE (N counts tips from 1)")
    return int(index), assignment(rest)


def host_lane(hosts, name):
    """The labd remote lane hosts.toml gives host `name` (core.REMOTE_GPU_LANES), else None."""
    return next((lane for lane in (hosts.get(name) or {}).get("gpu_lanes", []) if remote_lane(lane)), None)


def basic_lane_error(lane, host):
    """Why a GPU bench may not run on `host`'s labd lane `lane` (a basic-renders lane), else None."""
    return f"{host}: " + basic_lane_refusal(lane, "a GPU sim-bench") if lane and basic_lane(lane) else None


DARWIN_GPU_REFUSAL = ("{host} is a macOS host: GPU water there needs the renderer and the water on Metal "
                      "first; time it with --water cpu")


def darwin(hosts, name):
    return (hosts.get(name) or {}).get("os") == "darwin"


def lane_plan(lane):
    """plan["remote_gpu"] for a run on labd lane `lane`: labd sets CUBARIUM_GPU and the selector; the
    runner checks both and that every arm reports an adapter whose name holds `device`."""
    name = gpu_adapter(lane)
    return dict(card=name, device=name, lane=lane, select=GPU_DEVICES[lane])


def main():
    main_tree = Path(git("rev-parse", "--path-format=absolute", "--git-common-dir")).parent
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--base", required=True)
    ap.add_argument("--tip", action="append", required=True)
    ap.add_argument("--base-set", action="append", default=[], type=assignment, metavar="KNOB=VALUE",
                    help="override a loaded-world knob in both base arms (repeatable)")
    ap.add_argument("--set", action="append", default=[], type=assignment, metavar="KNOB=VALUE",
                    help="override a loaded-world knob in every tip arm (repeatable)")
    ap.add_argument("--tip-set", action="append", default=[], type=tip_assignment, metavar="N:KNOB=VALUE",
                    help="override a knob in tip N's arms only (after --set; repeatable)")
    ap.add_argument("--save", default=str(main_tree / "runs/sim-bench/fixtures/day12-midday-146401"),
                    help="a saved world directory with SHA256SUMS (default: %(default)s, tick 146401)")
    ap.add_argument("--tip-save", help="a second saved world dir (SHA256SUMS) the tip arms load instead of --save")
    ap.add_argument("--threads", type=int, help="sim threads (default 8 on eidolon, the host's cpus on a macOS host, 10 on the GPU desktop, where the job asks labd for these + 2)")
    ap.add_argument("--water", choices=("cpu", "gpu"), default="cpu",
                    help="gpu times all arms in the RTX 5090 lane's exclusive phase; with --host, on that "
                         "host's labd lane (vesper's 3080ti) or its --remote-gpu card")
    ap.add_argument("--warm", type=int, default=400)
    ap.add_argument("--ticks", type=int, default=1200)
    ap.add_argument("--window", type=int, default=200)
    ap.add_argument("--rain", default="dry,steady", help="conditions: dry (rain held off), steady (a downpour)")
    ap.add_argument("--host", help="bench host (default eidolon for --water cpu; with --water gpu a host "
                                   "with a labd lane, or --remote-gpu, moves the GPU bench there)")
    ap.add_argument("--remote-gpu", metavar="CARD:DEVICE",
                    help="with --water gpu and --host of a host with no labd lane: time GPU water on that host's own "
                         "card, as one job like the CPU bench. CARD is what CUBARIUM_GPU names, DEVICE a part of the adapter "
                         "name the run must report, e.g. 3080:'RTX 3080 Ti'")
    ap.add_argument("--vram-gb", type=float, default=GPU_VRAM_GB,
                    help=f"the GPU job's declared VRAM peak on a host's labd lane (default {GPU_VRAM_GB}; labd "
                         "admits it while this plus 3 GiB is free)")
    ap.add_argument("--in-place", action="store_true",
                    help="with --water cpu: run the plants and animals first and the CPU water after them "
                         "(CUBARIUM_OVERLAP_INPLACE=1), the order GPU water gives the game; the table adds "
                         "no_water = mean - WaterLeg, the tick as the game runs it less the water")
    ap.add_argument("--fine", action="store_true",
                    help="a profile run: fine clocks on and one record a tick in arms/<arm>.jsonl "
                         "(the probe's fine=1 per_tick=1); fine clocks add overhead")
    ap.add_argument("--out", help="default <main checkout>/runs/sim-bench/<stamp>-<base8>-<tip8>")
    ap.add_argument("--no-submit", action="store_true", help="prepare, write spec.json and print planned arms")
    a = ap.parse_args()
    gpu = a.water == "gpu"
    if a.in_place and gpu:
        ap.error("--in-place is for --water cpu (GPU water already runs in place)")
    if a.remote_gpu and (not gpu or ":" not in a.remote_gpu):
        ap.error("--remote-gpu takes CARD:DEVICE and needs --water gpu")
    import tomllib
    hosts = tomllib.loads((main_tree / "config/lab/hosts.toml").read_text())["hosts"]
    if gpu and darwin(hosts, a.host):
        ap.error(DARWIN_GPU_REFUSAL.format(host=a.host))
    lane = host_lane(hosts, a.host) if gpu and a.host else None
    if basic_lane_error(lane, a.host):   # eidolon's 5600xt: never a timing, --remote-gpu included
        ap.error(basic_lane_error(lane, a.host))
    if lane and a.remote_gpu:
        ap.error(f"{a.host} has the labd lane {lane!r}: drop --remote-gpu (labd guards that card)")
    if gpu and a.host and not lane and not a.remote_gpu and hosts.get(a.host, {}).get("kind") != "local":
        ap.error(f"{a.host} has no labd GPU lane: name its card with --remote-gpu CARD:DEVICE")
    a.host = a.host or "eidolon"
    local_gpu = gpu and not a.remote_gpu and not lane
    mac = darwin(hosts, a.host)
    if a.threads is None:
        a.threads = GPU_SIM_THREADS if gpu else hosts[a.host]["cpus"] if mac else 8
    if min(a.threads, a.ticks, a.window) <= 0 or a.warm < 0:
        ap.error("threads, ticks and window must be positive and warm must be nonnegative")

    base = git("rev-parse", "--verify", f"{a.base}^{{commit}}")
    tips = [git("rev-parse", "--verify", f"{t}^{{commit}}") for t in a.tip]
    commits = list(dict.fromkeys([base, *tips]))
    if any(n > len(tips) for n, _ in a.tip_set):
        ap.error(f"--tip-set names a tip past the {len(tips)} given")
    tip_sets = [a.set + [kv for n, kv in a.tip_set if n == i] for i in range(1, len(tips) + 1)]
    for role, refs, sets in (("base", [base], a.base_set), ("tip", tips, a.set + [kv for _, kv in a.tip_set])):
        if sets or gpu:
            for sha in dict.fromkeys(refs):
                result = subprocess.run(["git", "show", f"{sha}:{PROBE_PATH}"], cwd=TREE,
                                        capture_output=True, text=True)
                if gpu and '"tick_ms"' not in result.stdout:
                    ap.error(f"{role} {sha[:12]}: GPU timing needs a probe reporting tick_ms")
                if sets and (result.returncode or not supports_sets(result.stdout)):
                    ap.error(f"{role} {sha[:12]}: its probe does not support set= overrides")
    save = Path(a.save).resolve()
    if not (save / "SHA256SUMS").exists() or not (save / "meta.json").exists():
        sys.exit(f"{save}: missing fixture. Use --save DIR with meta.json and SHA256SUMS.")
    tip_save = Path(a.tip_save).resolve() if a.tip_save else None
    if tip_save and (not (tip_save / "SHA256SUMS").exists() or not (tip_save / "meta.json").exists()):
        sys.exit(f"{tip_save}: needs meta.json and SHA256SUMS")
    label = f"{base[:8]}-" + "-".join(t[:8] for t in tips)
    if gpu:
        label = "gpu-" + label
    out = Path(a.out).resolve() if a.out else main_tree / "runs/sim-bench" / f"{time.strftime('%Y-%m-%d-%H%M')}-{label}"
    prep = out / "prep"
    (prep / "src").mkdir(parents=True, exist_ok=False)
    (prep / "bench").mkdir()

    for sha in commits:
        argv = ["git", "archive", "--format=tar.gz", "-o", str(prep / "src" / f"src-{sha[:12]}.tar.gz"), sha, "--", "."]
        subprocess.run(argv + [f":(exclude){d}" for d in EXCLUDES], cwd=TREE, check=True)
    for name in ("run.py", "reduce.py"):
        shutil.copy2(HERE / name, prep / "bench" / name)
    shutil.copy2(TREE / "scripts/run-study.py", prep / "bench" / "run-study.py")
    # The probe put into a commit whose own probe lacks tick_ms: a pinned copy written against the
    # water API from before WATER-CPU (dc2fce4a0), which every such commit has except dc2fce4a0
    # itself. This tree's own probe no longer builds against those commits.
    shutil.copy2(Path(__file__).resolve().parent / "probe-before-water-cpu.rs", prep / "bench" / "gpu_water_probe.rs")

    arms = []
    for rain in a.rain.split(","):
        arms.append(dict(name=f"{rain}_base1", commit=base, rain=rain, role="base", sets=a.base_set))
        for i, tip in enumerate(tips, 1):
            arms.append(dict(name=f"{rain}_tip" + (str(i) if len(tips) > 1 else ""), commit=tip,
                             rain=rain, role="tip", sets=tip_sets[i - 1], save="save-tip" if tip_save else "save"))
        arms.append(dict(name=f"{rain}_base2", commit=base, rain=rain, role="base", sets=a.base_set))
    plan = dict(label=label, commits=commits, base=base, tips=tips, arms=arms, save_label=save.name,
                tip_save_label=tip_save.name if tip_save else None,
                bench_tree_head=git("rev-parse", "HEAD"), water=a.water, pin=not mac,
                in_place=a.in_place,
                probe=dict(threads=a.threads, warm_ticks=a.warm, ticks=a.ticks, window=a.window, max_wall_s=3600,
                           **(dict(fine=1, per_tick=1) if a.fine else {})))
    if a.remote_gpu:
        card, _, device = a.remote_gpu.partition(":")
        plan["remote_gpu"] = dict(card=card, device=device)
    elif lane:
        plan["remote_gpu"] = lane_plan(lane)
    if local_gpu:
        plan["work"] = f"/build/sim-bench-work/{label}-{uuid4().hex}"
    else:
        plan["build_jobs"] = hosts[a.host]["cpus"] if mac else 12
    (prep / "bench" / "plan.json").write_text(json.dumps(plan, indent=1) + "\n")

    # About 10 min per cold commit build at -j 12, ~3 min per arm (World 5 at ~60-90 ms a tick).
    est_h = round((10 * len(commits) + 3.5 * len(arms) * (a.warm + a.ticks) / 1600) / 60 + 0.1, 2)
    spec = {
        "kind": "command",
        "name": f"sim-bench-{label}",
        "out": str(out),
        "mem_gb": 24,
        "needs": ["rust"],
        "est_h": est_h,
        "timeout_h": round(est_h * 2 + 0.5, 1),
        "env": {"PYTHONDONTWRITEBYTECODE": "1"},
        "arms": arms,
        "done_marker": "SIM_BENCH_DONE",
        "fail_marker": "SIM_BENCH_FAILED",
    }
    if a.in_place:
        spec["env"]["CUBARIUM_OVERLAP_INPLACE"] = "1"
    if local_gpu:
        # Local command jobs can share paths across the CPU prebuild, shared GPU smoke and
        # exclusive timing phases. Their default output directories differ.
        (prep / "save").symlink_to(save, target_is_directory=True)
        if tip_save:
            (prep / "save-tip").symlink_to(tip_save, target_is_directory=True)
        phase = ["python3", str(prep / "bench" / "run.py"), str(prep), str(out / "run")]
        spec.update(gpu="5090", vram_gb=GPU_VRAM_GB, threads=a.threads + GPU_JOB_EXTRA_THREADS, l3=True,
                    prebuild=[*phase, "build"], argv=[*phase, "smoke"], timing=[*phase, "arms"],
                    timing_max_min=max(5, round(len(arms) * ((a.warm + a.ticks) * 0.14 / 60 + 0.5) + 3)))
    else:
        # The CPU bench owns the remote host's threads and stages its input files there. On a
        # host's labd lane it is that lane's shared, budgeted GPU task as well.
        if lane:
            spec.update(gpu=lane, vram_gb=a.vram_gb)
        # The host is what the bench measures: the pin is the point (labd refuses a one-host job without a why).
        spec.update(hosts=[a.host], threads=hosts[a.host]["cpus"], l3=False, confine="allow",
                    why=f"sim-bench measures {a.host}'s own speed",
                    files={str(prep / "bench"): "{job}/inputs/bench", str(prep / "src"): "{job}/inputs/src",
                           str(save): "{job}/inputs/save", **({str(tip_save): "{job}/inputs/save-tip"} if tip_save else {})},
                    argv=["python3", "{job}/inputs/bench/run.py", "{job}/inputs", "{out}"])
        spec["env"]["CARGO_BUILD_JOBS"] = str(plan["build_jobs"])
        # A laptop, or a small machine named with --host (wardian, 14 GB): 24 GB never fits, and
        # labd would refuse the job as one no host can run; ask what the host allows (hosts.toml max_mem_gb).
        if mac or hosts[a.host].get("max_mem_gb", spec["mem_gb"]) < spec["mem_gb"]:
            spec["mem_gb"] = min(spec["mem_gb"], hosts[a.host]["max_mem_gb"])
    (out / "spec.json").write_text(json.dumps(spec, indent=1) + "\n")
    print(f"prepared {out}  (est {est_h} h; arms: {', '.join(x['name'] for x in arms)})")
    if a.no_submit:
        print(json.dumps(spec, indent=1))
        work = plan.get("work", "{job}/work")
        inputs = str(prep) if local_gpu else "{job}/inputs"
        for arm in arms:
            binary = f"{work}/bin/{arm['commit'][:12]}/gpu_water_probe"
            print(shlex.join(arm_command(f"{inputs}/bench/run-study.py", binary,
                                         f"{inputs}/{arm.get('save', 'save')}", arm, plan["probe"], a.water,
                                         plan.get("remote_gpu", {}).get("card"), plan["pin"])))
        return
    lab = main_tree / "scripts/lab/lab"
    r = subprocess.run([str(lab), "submit", str(out / "spec.json")], cwd=main_tree, capture_output=True, text=True)
    sys.stdout.write(r.stdout)
    sys.stderr.write(r.stderr)
    if r.returncode == 0:
        (out / "job.txt").write_text(r.stdout)
    sys.exit(r.returncode)


if __name__ == "__main__":
    main()
