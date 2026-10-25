#!/usr/bin/env python3
"""Submit TERRAIN-STACK-5's lab job at this checkout's HEAD; never wait or poll.

One serial job on the 5080 lane (one cargo at a time; a second job cannot take the stills
binary as an input before the first has ended): release build, geometry readouts of every
planned type, stills of seeds 1-2 (bare, plants, the tarn's fall flowing) with sheets and the comparisons, the
cost arms (round 4's land at 16 and 32 m), then the voxel tests, both
cargo checks and the parameter dump in a pinned debug snapshot.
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
    runs = Path("/home/wrysk/wryskware/cubarium/runs/terrain-stack-5-2026-10-24")
    specs = runs / "specs"
    specs.mkdir(parents=True, exist_ok=True)
    paths = Paths.from_env()
    spec = dict(kind="command", hosts=["desktop"], l3=False, cwd=str(ROOT), done_marker="DONE", retries=0,
                name=f"terrain-stack-5-{tip[:8]}", threads=8, mem_gb=16, est_h=1.0, timeout_h=3,
                gpu="5080", vram_gb=6,
                env={"MESA_VK_DEVICE_SELECT": "10de:2c02!", "CUBARIUM_GPU": "5080", "RAYON_NUM_THREADS": "4"},
                argv=["bash", str(ROOT / "scripts/terrain-stack-5/builds.sh"), tip, "{out}", "{lab}/snaprun.py",
                      str(paths.cache)])
    manifest = dict(tip=tip, outputs="/home/wrysk/wryskware/cubarium/art/gen/runs/terrain-stack-5-2026-10-24",
                    logs=str(runs), jobs={})
    for name, spec in (("capture", spec),):
        path = specs / f"{name}.json"
        path.write_text(json.dumps(spec, indent=2) + "\n")
        job = subprocess.check_output([str(ROOT / "scripts/lab/lab"), "submit", str(path)], cwd=ROOT, text=True).strip()
        manifest["jobs"][name] = job
        (runs / "jobs.json").write_text(json.dumps(manifest, indent=2) + "\n")
        print(f"{name}: {job}", flush=True)
    print(f"manifest: {runs / 'jobs.json'}", flush=True)


if __name__ == "__main__":
    main()
