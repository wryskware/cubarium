#!/usr/bin/env python3
"""Pin this checkout and submit once; never wait, poll, or resubmit a running job.

The build task owns one cargo at a time. Timing, parity and GPU capture depend on
its artifacts, so submitting them together cannot start parallel cargo builds.
"""
import json
from pathlib import Path
import subprocess
import sys

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "scripts/lab"))
from labkit.store import Paths


def main():
    base = subprocess.check_output(
        ["git", "rev-parse", sys.argv[1] if len(sys.argv) > 1 else "af07902e"],
        cwd=ROOT, text=True,
    ).strip()
    tip = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=ROOT, text=True).strip()
    out = ROOT / "art/gen/runs/terrain-plan-2026-10-23"
    specs = out / "specs"
    specs.mkdir(parents=True, exist_ok=True)
    binaries = {name: f"terrain-p01:{tip}:{name}" for name in
                ("terrain_plan", "terrain_plan_stills", "voxel_census")}
    baseline = f"terrain-p01:{tip}:base"
    paths = Paths.from_env()
    common = dict(kind="command", hosts=["desktop"], l3=False, cwd=str(ROOT),
                  done_marker="DONE", retries=0)
    build = dict(common, name=f"terrain-p01-builds-{tip[:8]}", threads=8, mem_gb=16,
                 est_h=0.25, timeout_h=1,
                 argv=["bash", str(ROOT / "scripts/terrain-plan/builds.sh"), base, tip,
                       "{out}", "{lab}/snaprun.py", str(paths.cache)],
                 produces={baseline: "base/artifact/voxel_census",
                           **{key: f"tip/artifact/{name}" for name, key in binaries.items()}})
    tasks = [("builds", build)]
    for name, binary, threads, mem, hours in [
        ("timing", "terrain_plan", 1, 8, 0.1),
        ("parity", "voxel_census", 1, 8, 1.0),
        ("stills", "terrain_plan_stills", 4, 16, 0.5),
    ]:
        script = "geometry" if name == "timing" else name
        args = [f"{{input:{binaries[binary]}}}", "{out}"]
        inputs = [binaries[binary]]
        if name == "parity":
            inputs.append(baseline)
            args.insert(0, f"{{input:{baseline}}}")
        spec = dict(common, name=f"terrain-p01-{name}-{tip[:8]}", threads=threads,
                    mem_gb=mem, est_h=hours, timeout_h=4, inputs=inputs,
                    argv=["bash", str(ROOT / f"scripts/terrain-plan/{script}.sh"), *args])
        if name == "stills":
            spec.update(gpu="5080", vram_gb=4,
                        env={"MESA_VK_DEVICE_SELECT": "10de:2c02!", "CUBARIUM_GPU": "5080"})
        tasks.append((name, spec))
    manifest = dict(base=base, tip=tip, output=str(out), jobs={})
    for name, spec in tasks:
        path = specs / f"{name}.json"
        path.write_text(json.dumps(spec, indent=2) + "\n")
        job = subprocess.check_output([str(ROOT / "scripts/lab/lab"), "submit", str(path)],
                                      cwd=ROOT, text=True).strip()
        manifest["jobs"][name] = job
        (out / "jobs.json").write_text(json.dumps(manifest, indent=2) + "\n")
        print(f"{name}: {job}", flush=True)
    print(f"outputs: {out}\nmanifest: {out / 'jobs.json'}", flush=True)


if __name__ == "__main__":
    main()
