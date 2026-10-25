#!/usr/bin/env python3
"""Pin this checkout, submit a serial lab pipeline and return; never wait or poll.

One task owns verification, release build, timing and stills: one cargo at a time.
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
    spec = dict(kind="command", name=f"terrain-scarp-{tip[:8]}", hosts=["desktop"],
                threads=4, mem_gb=16, l3=False, cwd=str(ROOT),
                out=str(out / "lab" / "pipeline"), done_marker="DONE", retries=0,
                est_h=0.5, timeout_h=2, gpu="5080", vram_gb=4,
                env={"MESA_VK_DEVICE_SELECT": "10de:2c02!", "CUBARIUM_GPU": "5080"},
                argv=["bash", str(ROOT / "scripts/terrain-scarp/pipeline.sh"), tip,
                      "{out}", "{lab}/snaprun.py", str(paths.cache)])
    path = specs / "pipeline.json"
    path.write_text(json.dumps(spec, indent=2) + "\n")
    job = subprocess.check_output([str(ROOT / "scripts/lab/lab"), "submit", str(path)],
                                  cwd=ROOT, text=True).strip()
    manifest = dict(tip=tip, output=str(out), jobs={"pipeline": job},
                    task_outputs={"pipeline": str(out / "lab" / "pipeline" / "run")})
    (out / "jobs.json").write_text(json.dumps(manifest, indent=2) + "\n")
    print(f"pipeline: {job}", flush=True)
    print(f"outputs: {out}\nmanifest: {out / 'jobs.json'}", flush=True)


if __name__ == "__main__":
    main()
