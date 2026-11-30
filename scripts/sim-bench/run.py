#!/usr/bin/env python3
"""SIM-BENCH runner, on the execution host (labd runs it; scripts/sim-bench/README.md).

    run.py INPUTS OUT

INPUTS (staged by submit.py): bench/{plan.json, run.py, reduce.py, run-study.py, gpu_water_probe.rs},
src/src-<sha12>.tar.gz per commit, save/ (the World 5 fixture with SHA256SUMS).

1. Checks the fixture against its SHA256SUMS (again at the end: no arm may write it).
2. Per commit: unpacks the `git archive`, puts the bench's gpu_water_probe.rs in when the commit's
   own probe lacks `tick_ms` (recorded in manifest.json), and builds it in release into one shared
   CARGO_TARGET_DIR (registry crates built once; each commit's own crates built from its own tree).
3. Runs the arms in plan order, one at a time, each through run-study.py --slot 0 (one L3 group),
   with the water on the CPU, from its commit's tree. JSONL in OUT/arms/<arm>.jsonl.
4. reduce.py writes OUT/table.txt, table.tsv, phases.tsv; then OUT/SIM_BENCH_DONE.
Any failure writes OUT/SIM_BENCH_FAILED with the reason and exits 1. Work trees are deleted at the end.
"""

import hashlib
import json
import os
from pathlib import Path
import platform
import shlex
import shutil
import subprocess
import sys
import time

PROBE_PATH = Path("crates/cubarium/examples/gpu_water_probe.rs")
SET_CAPABILITY = 'const BENCH_PROBE_SET_V1: &str = "overrides";'


def supports_sets(source):
    return '"tick_ms"' in source and SET_CAPABILITY in source


def arm_command(run_study, binary, save, arm, probe):
    return [
        "python3", str(run_study), "--slot", "0", "--", "env", "CUBARIUM_WATER_GPU=off",
        str(binary), f"save={save}", f"arm={arm['name']}", "backend=cpu", f"rain={arm['rain']}",
        *(f"{key}={value}" for key, value in probe.items()),
        *(f"set={assignment}" for assignment in arm.get("sets", [])),
    ]


def sha256(path):
    h = hashlib.sha256()
    with open(path, "rb") as f:
        for block in iter(lambda: f.read(1 << 20), b""):
            h.update(block)
    return h.hexdigest()


def check_save(save):
    sums = {}
    for line in (save / "SHA256SUMS").read_text().splitlines():
        digest, name = line.split(maxsplit=1)
        sums[name.strip()] = digest
    for name, digest in sums.items():
        got = sha256(save / name)
        if got != digest:
            raise RuntimeError(f"fixture {name}: sha256 {got} != {digest}")
    return sums


def loadavg():
    try:
        return [float(x) for x in Path("/proc/loadavg").read_text().split()[:3]]
    except OSError:
        return None


def capture(argv, **kw):
    try:
        return subprocess.run(argv, capture_output=True, text=True, timeout=60, **kw).stdout.strip()
    except (OSError, subprocess.SubprocessError) as e:
        return f"unavailable: {e}"


def main():
    inputs, out = Path(sys.argv[1]).resolve(), Path(sys.argv[2]).resolve()
    out.mkdir(parents=True, exist_ok=True)
    (out / "arms").mkdir(exist_ok=True)
    bench = inputs / "bench"
    plan = json.loads((bench / "plan.json").read_text())
    work = inputs.parent / "work"
    fail = out / "SIM_BENCH_FAILED"

    def die(reason):
        fail.write_text(reason + "\n")
        print(f"sim-bench: FAILED: {reason}", file=sys.stderr)
        sys.exit(1)

    save = inputs / "save"
    try:
        sums = check_save(save)
    except (OSError, RuntimeError, ValueError) as e:
        die(f"fixture check: {e}")

    run_study = bench / "run-study.py"
    host = {
        "host": platform.node(), "cpu": capture(["sh", "-c", "grep -m1 'model name' /proc/cpuinfo"]),
        "nproc": os.cpu_count(), "affinity": sorted(os.sched_getaffinity(0)),
        "groups": capture([sys.executable, str(run_study), "--list"]),
        "loadavg_start": loadavg(), "rustc": capture(["rustc", "-V"]), "cargo": capture(["cargo", "-V"]),
        "rustup_toolchain": os.environ.get("RUSTUP_TOOLCHAIN"),
        "CUBARIUM_WATER_GPU": os.environ.get("CUBARIUM_WATER_GPU"),
        "sched": capture(["chrt", "-p", str(os.getpid())]), "nice": os.nice(0),
        "started": time.strftime("%Y-%m-%dT%H:%M:%S%z"),
    }
    (out / "host.json").write_text(json.dumps(host, indent=1) + "\n")

    # Build every commit.
    target = Path(os.environ.get("SIM_BENCH_TARGET", work / "target"))
    env = dict(os.environ, CARGO_TARGET_DIR=str(target))
    env.setdefault("CARGO_BUILD_JOBS", str(plan.get("build_jobs", 12)))
    bins, trees, overlay = {}, {}, {}
    edited_commits = {arm["commit"] for arm in plan["arms"] if arm.get("sets")}
    for sha in plan["commits"]:
        short = sha[:12]
        tree = work / f"src-{short}"
        if tree.exists():
            shutil.rmtree(tree)
        tree.mkdir(parents=True)
        r = subprocess.run(["tar", "-xzmf", str(inputs / "src" / f"src-{short}.tar.gz"), "-C", str(tree)])
        if r.returncode:
            die(f"unpack {short}: rc {r.returncode}")
        probe = tree / PROBE_PATH
        source = probe.read_text() if probe.exists() else ""
        own = '"tick_ms"' in source
        if sha in edited_commits and not supports_sets(source):
            die(f"prepare {short}: the commit's probe does not support set= overrides")
        if not own:
            shutil.copyfile(bench / "gpu_water_probe.rs", probe)
        overlay[sha] = not own
        t = time.monotonic()
        with open(out / f"build-{short}.log", "w") as log:
            r = subprocess.run(["cargo", "build", "--release", "--locked", "-p", "cubarium", "--example",
                                "gpu_water_probe"], cwd=tree, env=env, stdout=log, stderr=subprocess.STDOUT)
        if r.returncode:
            die(f"build {short}: rc {r.returncode} (build-{short}.log)")
        dest = work / "bin" / short
        dest.mkdir(parents=True, exist_ok=True)
        shutil.copy2(target / "release" / "examples" / "gpu_water_probe", dest / "gpu_water_probe")
        bins[sha], trees[sha] = dest / "gpu_water_probe", tree
        print(f"sim-bench: built {short} in {time.monotonic() - t:.0f} s (probe overlaid: {not own})", flush=True)

    manifest = dict(plan, overlay=overlay, fixture_sha256=sums, host=host["host"])
    (out / "manifest.json").write_text(json.dumps(manifest, indent=1) + "\n")

    # Run the arms, one at a time, each on one L3 group.
    p = plan["probe"]
    records = []
    for arm in plan["arms"]:
        sha = arm["commit"]
        argv = arm_command(run_study, bins[sha], save, arm, p)
        argv[0] = sys.executable
        (out / "arms" / f"{arm['name']}.cmd").write_text(shlex.join(argv) + "\n")
        before, t = loadavg(), time.monotonic()
        with open(out / "arms" / f"{arm['name']}.jsonl", "w") as so, open(out / "arms" / f"{arm['name']}.err", "w") as se:
            r = subprocess.run(argv, cwd=trees[sha], stdout=so, stderr=se)
        rec = dict(arm, rc=r.returncode, wall_s=round(time.monotonic() - t, 1), loadavg_before=before,
                   loadavg_after=loadavg())
        records.append(rec)
        (out / "arms.json").write_text(json.dumps(records, indent=1) + "\n")
        print(f"sim-bench: arm {arm['name']} rc {r.returncode} in {rec['wall_s']} s", flush=True)
        if r.returncode:
            die(f"arm {arm['name']}: rc {r.returncode} (arms/{arm['name']}.err)")

    try:
        check_save(save)
    except (OSError, RuntimeError, ValueError) as e:
        die(f"fixture changed during the run: {e}")
    host["loadavg_end"] = loadavg()
    (out / "host.json").write_text(json.dumps(host, indent=1) + "\n")
    r = subprocess.run([sys.executable, str(bench / "reduce.py"), str(out)])
    if r.returncode:
        die(f"reduce: rc {r.returncode}")
    shutil.rmtree(work, ignore_errors=True)
    (out / "SIM_BENCH_DONE").write_text(time.strftime("%Y-%m-%dT%H:%M:%S%z") + "\n")


if __name__ == "__main__":
    main()
