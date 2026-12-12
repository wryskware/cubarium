#!/usr/bin/env python3
"""SIM-BENCH runner, on the execution host (labd runs it; scripts/sim-bench/README.md).

    run.py INPUTS OUT [build|smoke|arms]

INPUTS (staged by submit.py): bench/{plan.json, run.py, reduce.py, run-study.py, gpu_water_probe.rs},
src/src-<sha12>.tar.gz per commit, save/ (the shared fixture with SHA256SUMS), and save-tip/ when
the tip arms load a second save (`--tip-save`; an arm's `save` names its dir, default save/).

1. Checks the fixture against its SHA256SUMS (again at the end: no arm may write it).
2. Per commit: unpacks the `git archive`, puts the bench's gpu_water_probe.rs in when the commit's
   own probe lacks `tick_ms` (recorded in manifest.json), and builds it in release into one shared
   CARGO_TARGET_DIR (registry crates built once; each commit's own crates built from its own tree).
3. Runs the arms in plan order, one at a time, each through run-study.py --slot 0 (one L3 group),
   with the plan's water backend, from its commit's tree. JSONL in OUT/arms/<arm>.jsonl. A plan with
   "pin": false (a macOS host: no CPU affinity there) runs each arm unpinned, without run-study.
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

from reduce import check_cpu_summary, check_gpu_summary, summary

PROBE_PATH = Path("crates/cubarium/examples/gpu_water_probe.rs")
SET_CAPABILITY = 'const BENCH_PROBE_SET_V1: &str = "overrides";'


def supports_sets(source):
    return '"tick_ms"' in source and SET_CAPABILITY in source


def arm_command(run_study, binary, save, arm, probe, water="cpu", card=None, pin=True):
    switch = "on" if water == "gpu" else "off"
    # A remote host's own card (plan "remote_gpu"): the arm names it itself (on a labd lane, the same
    # name labd set).
    named = [f"CUBARIUM_GPU={card}"] if card else []
    # pin=False (macOS): no run-study slot, the arm floats over every core.
    slot = ["python3", str(run_study), "--slot", "0", "--"] if pin else []
    return [
        *slot, "env", f"CUBARIUM_WATER_GPU={switch}", *named,
        str(binary), f"save={save}", f"arm={arm['name']}", f"backend={water}", f"rain={arm['rain']}",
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
        return [round(x, 2) for x in os.getloadavg()]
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
    phase = sys.argv[3] if len(sys.argv) > 3 else "all"
    gpu = plan.get("water", "cpu") == "gpu"
    # remote_gpu = {"card": name the water matches, "device": a part of the adapter name}: GPU water on a
    # remote host's own card, run as one unphased job like the CPU bench. With "lane" and "select" it
    # runs on that host's labd lane (submit.py lane_plan), which sets CUBARIUM_GPU and the selector.
    remote = plan.get("remote_gpu")
    phased = gpu and not remote
    work = Path(plan["work"]) if phased else inputs.parent / "work"
    fail = out / "SIM_BENCH_FAILED"

    def die(reason):
        fail.write_text(reason + "\n")
        print(f"sim-bench: FAILED: {reason}", file=sys.stderr)
        sys.exit(1)

    if phase not in (("build", "smoke", "arms") if phased else ("all",)):
        die(f"unexpected phase {phase}")
    if phased and phase != "build" and (os.environ.get("CUBARIUM_GPU") != "5090"
                                      or os.environ.get("MESA_VK_DEVICE_SELECT") != "10de:2b85!"):
        die("the job service did not select the RTX 5090")
    if remote and remote.get("lane") and (os.environ.get("CUBARIUM_GPU") != remote["card"]
                                          or os.environ.get("MESA_VK_DEVICE_SELECT") != remote["select"]):
        die(f"the job service did not select the {remote['lane']} lane's card (CUBARIUM_GPU="
            f"{os.environ.get('CUBARIUM_GPU')!r}, MESA_VK_DEVICE_SELECT={os.environ.get('MESA_VK_DEVICE_SELECT')!r})")

    save = inputs / "save"
    tip_save = inputs / "save-tip" if any(arm.get("save") == "save-tip" for arm in plan["arms"]) else None
    try:
        sums = check_save(save)
        tip_sums = check_save(tip_save) if tip_save else None
        if phase in ("smoke", "arms"):
            manifest = json.loads((out / "manifest.json").read_text())
            if sums != manifest["fixture_sha256"] or tip_sums != manifest.get("tip_fixture_sha256"):
                die("fixture changed since the prebuild")
    except (OSError, RuntimeError, ValueError) as e:
        die(f"fixture check: {e}")

    run_study = bench / "run-study.py"
    pin = plan.get("pin", True)
    darwin = sys.platform == "darwin"
    host = {
        "host": platform.node(),
        "cpu": (capture(["sysctl", "-n", "machdep.cpu.brand_string"]) if darwin
                else capture(["sh", "-c", "grep -m1 'model name' /proc/cpuinfo"])),
        "nproc": os.cpu_count(),
        "affinity": sorted(os.sched_getaffinity(0)) if hasattr(os, "sched_getaffinity") else None,
        "groups": (capture([sys.executable, str(run_study), "--list"]) if pin
                   else "none: no CPU pinning (macOS)"),
        "loadavg_start": loadavg(), "rustc": capture(["rustc", "-V"]), "cargo": capture(["cargo", "-V"]),
        "rustup_toolchain": os.environ.get("RUSTUP_TOOLCHAIN"),
        "CUBARIUM_WATER_GPU": os.environ.get("CUBARIUM_WATER_GPU"),
        "sched": "no SCHED_IDLE on macOS" if darwin else capture(["chrt", "-p", str(os.getpid())]),
        "nice": os.nice(0), "SDKROOT": os.environ.get("SDKROOT"),
        "started": time.strftime("%Y-%m-%dT%H:%M:%S%z"),
    }
    (out / "host.json").write_text(json.dumps(host, indent=1) + "\n")

    if phase in ("all", "build"):
        build_probes(inputs, out, bench, work, plan, host, sums, tip_sums, die)
        if phase == "build":
            return

    # Run the arms, one at a time, each on one L3 group.
    p = plan["probe"]
    records = []
    arms = plan["arms"]
    if phase == "smoke":
        arms = [dict(name=f"smoke_{sha[:12]}", commit=sha, rain="steady") for sha in plan["commits"]]
        p = dict(p, warm_ticks=1, ticks=2, window=2)
    for arm in arms:
        short = arm["commit"][:12]
        binary = work / "bin" / short / "gpu_water_probe"
        argv = arm_command(run_study, binary, inputs / arm.get("save", "save"), arm, p, plan.get("water", "cpu"),
                           remote["card"] if remote else None, pin)
        if pin:
            argv[0] = sys.executable
        (out / "arms" / f"{arm['name']}.cmd").write_text(shlex.join(argv) + "\n")
        before, t = loadavg(), time.monotonic()
        with open(out / "arms" / f"{arm['name']}.jsonl", "w") as so, open(out / "arms" / f"{arm['name']}.err", "w") as se:
            r = subprocess.run(argv, cwd=work / f"src-{short}", stdout=so, stderr=se)
        rec = dict(arm, rc=r.returncode, wall_s=round(time.monotonic() - t, 1), loadavg_before=before,
                   loadavg_after=loadavg())
        records.append(rec)
        (out / "arms.json").write_text(json.dumps(records, indent=1) + "\n")
        print(f"sim-bench: arm {arm['name']} rc {r.returncode} in {rec['wall_s']} s", flush=True)
        if r.returncode:
            die(f"arm {arm['name']}: rc {r.returncode} (arms/{arm['name']}.err)")

        try:
            path = out / "arms" / f"{arm['name']}.jsonl"
            start, _, end, _ = summary(path)
            if gpu:
                check_gpu_summary(path, end, p["ticks"], remote["device"] if remote else "RTX 5090")
            else:
                check_cpu_summary(path, start, end, p)
        except ValueError as e:
            die(str(e))
    if phase == "smoke":
        return

    try:
        if check_save(save) != sums or (tip_save and check_save(tip_save) != tip_sums):
            die("fixture checksums changed during the arms")
    except (OSError, RuntimeError, ValueError) as e:
        die(f"fixture changed during the run: {e}")
    host["loadavg_end"] = loadavg()
    (out / "host.json").write_text(json.dumps(host, indent=1) + "\n")
    r = subprocess.run([sys.executable, str(bench / "reduce.py"), str(out)])
    if r.returncode:
        die(f"reduce: rc {r.returncode}")
    shutil.rmtree(work, ignore_errors=True)
    (out / "SIM_BENCH_DONE").write_text(time.strftime("%Y-%m-%dT%H:%M:%S%z") + "\n")


def build_probes(inputs, out, bench, work, plan, host, sums, tip_sums, die):
    # Build every commit.
    target = Path(os.environ.get("SIM_BENCH_TARGET", work / "target"))
    env = dict(os.environ, CARGO_TARGET_DIR=str(target))
    if plan.get("water", "cpu") == "cpu":
        env.setdefault("CARGO_BUILD_JOBS", str(plan.get("build_jobs", 12)))
    overlay = {}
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
        if plan.get("water") == "gpu" and not own:
            die(f"prepare {short}: GPU timing requires the commit's own probe")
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
        print(f"sim-bench: built {short} in {time.monotonic() - t:.0f} s (probe overlaid: {not own})", flush=True)

    # One build per distinct commit. Multiple settings of one commit intentionally share it.
    binaries = {sha: sha256(work / "bin" / sha[:12] / "gpu_water_probe") for sha in plan["commits"]}
    if len(set(binaries.values())) != len(binaries):
        die("distinct commits produced identical probe binaries, check the builds before comparing")
    manifest = dict(plan, overlay=overlay, binaries=binaries, fixture_sha256=sums,
                    tip_fixture_sha256=tip_sums, host=host["host"])
    (out / "manifest.json").write_text(json.dumps(manifest, indent=1) + "\n")


if __name__ == "__main__":
    main()
