#!/usr/bin/env python3
"""Submit TERRAIN-STACK's two lab jobs at this checkout's HEAD; never wait or poll.

1. build (CPU): voxel tests, both cargo checks and the parameter dump in a pinned debug
   snapshot, one pinned release build, then static geometry readouts for all planned types.
2. stills (5080 lane): seeds 1-2 at 512^2 bare and with plants, sheets, comparison; takes
   the stills binary job 1 produces, so no second cargo build starts.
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
    runs = Path("/home/wrysk/wryskware/cubarium/runs/terrain-stack-2026-10-23")
    specs = runs / "specs"
    specs.mkdir(parents=True, exist_ok=True)
    paths = Paths.from_env()
    stills_bin = f"terrain-stack:{tip}:terrain_plan_stills"
    common = dict(kind="command", hosts=["desktop"], l3=False, cwd=str(ROOT), done_marker="DONE", retries=0)
    build = dict(common, name=f"terrain-stack-build-{tip[:8]}", threads=8, mem_gb=16, est_h=0.4, timeout_h=2,
                 env={"RAYON_NUM_THREADS": "8"},
                 argv=["bash", str(ROOT / "scripts/terrain-stack/builds.sh"), tip, "{out}", "{lab}/snaprun.py",
                       str(paths.cache)],
                 produces={stills_bin: "tip/artifact/terrain_plan_stills"})
    stills = dict(common, name=f"terrain-stack-stills-{tip[:8]}", threads=4, mem_gb=12, est_h=0.3, timeout_h=1,
                  gpu="5080", vram_gb=4, inputs=[stills_bin],
                  env={"MESA_VK_DEVICE_SELECT": "10de:2c02!", "CUBARIUM_GPU": "5080", "RAYON_NUM_THREADS": "4"},
                  argv=["bash", str(ROOT / "scripts/terrain-stack/stills.sh"), f"{{input:{stills_bin}}}", "{out}"])
    manifest = dict(tip=tip, outputs="/home/wrysk/wryskware/cubarium/art/gen/runs/terrain-stack-2026-10-23",
                    logs=str(runs), jobs={})
    for name, spec in (("build", build), ("stills", stills)):
        path = specs / f"{name}.json"
        path.write_text(json.dumps(spec, indent=2) + "\n")
        job = subprocess.check_output([str(ROOT / "scripts/lab/lab"), "submit", str(path)], cwd=ROOT, text=True).strip()
        manifest["jobs"][name] = job
        (runs / "jobs.json").write_text(json.dumps(manifest, indent=2) + "\n")
        print(f"{name}: {job}", flush=True)
    print(f"manifest: {runs / 'jobs.json'}", flush=True)


if __name__ == "__main__":
    main()
