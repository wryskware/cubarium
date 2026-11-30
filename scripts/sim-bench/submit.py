#!/usr/bin/env python3
"""SIM-BENCH: submit one World 5 tick-timing job for a base and one or more tips (README.md here).

    scripts/sim-bench/submit.py --base REF --tip REF [--tip REF ...] [--no-submit]
        [--base-set KNOB=VALUE ...] [--set KNOB=VALUE ...]
        [--save DIR] [--threads 8] [--warm 400] [--ticks 1200] [--window 200] [--rain dry,steady]

Prepares, under <main checkout>/runs/sim-bench/<stamp>-<base8>-<tip8>/prep/: a `git archive` of
each commit (labd's source exclusions), the bench scripts and legacy probe (put into a commit whose
own probe lacks tick_ms), run-study.py and the fixture; writes spec.json beside it and
`lab submit`s it. Arms per condition: base, each tip, base again (the base twice shows the noise).
The job runs on eidolon (named: labd has no CPU "quiet host" need; see README), owns all its threads.
"""

import argparse
import json
from pathlib import Path
import shlex
import shutil
import subprocess
import sys
import time

from run import PROBE_PATH, arm_command, supports_sets

HERE = Path(__file__).resolve().parent
TREE = HERE.parents[1]
# labkit/kinds/build.py SOURCE_EXCLUDES: what the remote cargo-test archives leave out.
EXCLUDES = ("art", "design", "captures", "runs", "graft", "docs", "spikes", "assets/voxel-textures")


def git(*args, cwd=TREE):
    return subprocess.run(["git", *args], cwd=cwd, check=True, capture_output=True, text=True).stdout.strip()


def assignment(text):
    knob, sep, value = text.partition("=")
    if not sep or not knob.strip() or not value.strip():
        raise argparse.ArgumentTypeError(f"{text!r}: expected KNOB=VALUE")
    return text


def main():
    main_tree = Path(git("rev-parse", "--path-format=absolute", "--git-common-dir")).parent
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--base", required=True)
    ap.add_argument("--tip", action="append", required=True)
    ap.add_argument("--base-set", action="append", default=[], type=assignment, metavar="KNOB=VALUE",
                    help="override a loaded-world knob in both base arms (repeatable)")
    ap.add_argument("--set", action="append", default=[], type=assignment, metavar="KNOB=VALUE",
                    help="override a loaded-world knob in every tip arm (repeatable)")
    ap.add_argument("--save", default=str(main_tree / "runs/sim-bench/fixtures/world5-162129"),
                    help="a saved world dir with SHA256SUMS (default: World 5 at tick 162129, schema 29)")
    ap.add_argument("--threads", type=int, default=8, help="sim threads (the app's on a 12-thread L3 group)")
    ap.add_argument("--warm", type=int, default=400)
    ap.add_argument("--ticks", type=int, default=1200)
    ap.add_argument("--window", type=int, default=200)
    ap.add_argument("--rain", default="dry,steady", help="conditions: dry (rain held off), steady (a downpour)")
    ap.add_argument("--host", default="eidolon")
    ap.add_argument("--out", help="default <main checkout>/runs/sim-bench/<stamp>-<base8>-<tip8>")
    ap.add_argument("--no-submit", action="store_true", help="prepare, write spec.json and print planned arms")
    a = ap.parse_args()

    base = git("rev-parse", "--verify", f"{a.base}^{{commit}}")
    tips = [git("rev-parse", "--verify", f"{t}^{{commit}}") for t in a.tip]
    commits = list(dict.fromkeys([base, *tips]))
    for role, refs, sets in (("base", [base], a.base_set), ("tip", tips, a.set)):
        if sets:
            for sha in dict.fromkeys(refs):
                result = subprocess.run(["git", "show", f"{sha}:{PROBE_PATH}"], cwd=TREE,
                                        capture_output=True, text=True)
                if result.returncode or not supports_sets(result.stdout):
                    ap.error(f"{role} {sha[:12]}: its probe does not support set= overrides")
    save = Path(a.save).resolve()
    if not (save / "SHA256SUMS").exists() or not (save / "meta.json").exists():
        sys.exit(f"{save}: needs meta.json and SHA256SUMS")
    label = f"{base[:8]}-" + "-".join(t[:8] for t in tips)
    out = Path(a.out) if a.out else main_tree / "runs/sim-bench" / f"{time.strftime('%Y-%m-%d-%H%M')}-{label}"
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
                             rain=rain, role="tip", sets=a.set))
        arms.append(dict(name=f"{rain}_base2", commit=base, rain=rain, role="base", sets=a.base_set))
    plan = dict(label=label, commits=commits, base=base, tips=tips, arms=arms, save_label=save.name,
                bench_tree_head=git("rev-parse", "HEAD"), build_jobs=12,
                probe=dict(threads=a.threads, warm_ticks=a.warm, ticks=a.ticks, window=a.window, max_wall_s=3600))
    (prep / "bench" / "plan.json").write_text(json.dumps(plan, indent=1) + "\n")

    # About 10 min per cold commit build at -j 12, ~3 min per arm (World 5 at ~60-90 ms a tick).
    est_h = round((10 * len(commits) + 3.5 * len(arms) * (a.warm + a.ticks) / 1600) / 60 + 0.1, 2)
    spec = {
        "kind": "command",
        "name": f"sim-bench-{label}",
        "out": str(out),
        # A timing job: labd's only placement needs are tools, files, GPU, memory and threads (no quiet
        # host), and the desktop is Wrysk's loaded machine. Naming the host is the rare pin, and owning
        # all of its threads keeps labd from placing anything beside the timed arms.
        "hosts": [a.host],
        "threads": 24,
        "l3": False,
        "mem_gb": 24,
        "needs": ["rust"],
        "est_h": est_h,
        "timeout_h": round(est_h * 2 + 0.5, 1),
        "env": {"CARGO_BUILD_JOBS": "12", "PYTHONDONTWRITEBYTECODE": "1"},
        "files": {str(prep / "bench"): "{job}/inputs/bench", str(prep / "src"): "{job}/inputs/src",
                  str(save): "{job}/inputs/save"},
        "argv": ["python3", "{job}/inputs/bench/run.py", "{job}/inputs", "{out}"],
        "arms": arms,
        "done_marker": "SIM_BENCH_DONE",
        "fail_marker": "SIM_BENCH_FAILED",
    }
    (out / "spec.json").write_text(json.dumps(spec, indent=1) + "\n")
    print(f"prepared {out}  (est {est_h} h; arms: {', '.join(x['name'] for x in arms)})")
    if a.no_submit:
        for arm in arms:
            binary = "{job}/work/bin/" + arm["commit"][:12] + "/gpu_water_probe"
            print(shlex.join(arm_command("{job}/inputs/bench/run-study.py", binary,
                                         "{job}/inputs/save", arm, plan["probe"])))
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
