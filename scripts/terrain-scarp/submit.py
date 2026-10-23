#!/usr/bin/env python3
"""Pin this checkout, submit builds/timing/stills and return; never wait or poll.

The release build consumes verification's completion artifact: one cargo at a time.
P01 cameras/light/water are shared; only the recipe/config and output root change.
"""
import json
from pathlib import Path
import subprocess
import sys

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "scripts/lab"))
from labkit.store import Paths


def main():
    tip = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=ROOT, text=True).strip()
    out = ROOT / "art/gen/runs/terrain-scarp-2026-10-23"
    specs = out / "specs"
    specs.mkdir(parents=True, exist_ok=True)
    paths = Paths.from_env()
    binaries = {name: f"terrain-scarp:{tip}:{name}" for name in
                ("terrain_plan", "terrain_plan_stills")}
    verified = f"terrain-scarp:{tip}:verified"
    common = dict(kind="command", hosts=["desktop"], l3=False, cwd=str(ROOT),
                  done_marker="DONE", retries=0)
    verify = dict(common, name=f"terrain-scarp-verify-{tip[:8]}", threads=4, mem_gb=16,
                  quick=True, gpu=False, est_h=0.1, timeout_h=0.5,
                  argv=["python3", str(ROOT / "scripts/lab/labkit/snaprun.py"),
                        "--repo", str(ROOT), "--commit", tip, "--slots", str(paths.cache / "slots"),
                        "--slot-count", "4", "--seed", str(ROOT / "target"),
                        "--out", "{out}/snapshot", "--", "bash", "scripts/terrain-scarp/verify.sh",
                        str(ROOT), "{out}"], produces={verified: "DONE"})
    build = dict(common, name=f"terrain-scarp-builds-{tip[:8]}", threads=4, mem_gb=16,
                 est_h=0.1, timeout_h=0.5,
                 inputs=[verified],
                 argv=["bash", str(ROOT / "scripts/terrain-scarp/builds.sh"), tip,
                       "{out}", "{lab}/snaprun.py", str(paths.cache)],
                 produces={key: f"tip/artifact/{name}" for name, key in binaries.items()})
    tasks = [("verify", verify), ("builds", build)]
    for name, binary, threads, memory, hours in [
        ("timing", "terrain_plan", 1, 8, 0.1),
        ("stills", "terrain_plan_stills", 4, 16, 0.5),
    ]:
        script = "geometry" if name == "timing" else name
        spec = dict(common, name=f"terrain-scarp-{name}-{tip[:8]}", threads=threads,
                    mem_gb=memory, est_h=hours, timeout_h=2, inputs=[binaries[binary]],
                    argv=["bash", str(ROOT / f"scripts/terrain-scarp/{script}.sh"),
                          f"{{input:{binaries[binary]}}}", "{out}"])
        if name == "stills":
            spec.update(gpu="5080", vram_gb=4,
                        env={"MESA_VK_DEVICE_SELECT": "10de:2c02!", "CUBARIUM_GPU": "5080"})
        tasks.append((name, spec))
    manifest = dict(tip=tip, output=str(out), jobs={}, task_outputs={})
    for name, spec in tasks:
        spec["out"] = str(out / "lab" / name)
        path = specs / f"{name}.json"
        path.write_text(json.dumps(spec, indent=2) + "\n")
        job = subprocess.check_output([str(ROOT / "scripts/lab/lab"), "submit", str(path)],
                                      cwd=ROOT, text=True).strip()
        manifest["jobs"][name] = job
        manifest["task_outputs"][name] = str(out / "lab" / name / "run")
        (out / "jobs.json").write_text(json.dumps(manifest, indent=2) + "\n")
        print(f"{name}: {job}", flush=True)
    print(f"outputs: {out}\nmanifest: {out / 'jobs.json'}", flush=True)


if __name__ == "__main__":
    main()
