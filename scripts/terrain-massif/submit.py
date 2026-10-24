#!/usr/bin/env python3
"""Submit one pinned build/audit/capture task; return immediately, without polling."""
import json
from pathlib import Path
import subprocess
import sys

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "scripts/lab"))
from labkit.store import Paths


def main():
    tip = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=ROOT, text=True).strip()
    out = ROOT / "art/gen/runs/terrain-massif-2026-10-23"
    specs = out / "specs"
    specs.mkdir(parents=True, exist_ok=True)
    paths = Paths.from_env()
    # One task owns the serial build, timing and capture stages. A command's
    # `produces` does not register a producer until completion: do not submit
    # consumers of those keys while its build is pending.
    spec = dict(kind="command", hosts=["desktop"], l3=False, cwd=str(ROOT),
                done_marker="DONE", retries=0, name=f"terrain-massif-capture-{tip[:8]}",
                threads=4, mem_gb=12, est_h=0.3, timeout_h=1,
                gpu="5080", vram_gb=4,
                env={"MESA_VK_DEVICE_SELECT": "10de:2c02!", "CUBARIUM_GPU": "5080"},
                argv=["bash", str(ROOT / "scripts/terrain-massif/builds.sh"), tip,
                      "{out}", "{lab}/snaprun.py", str(paths.cache)])
    path = specs / "capture.json"
    path.write_text(json.dumps(spec, indent=2) + "\n")
    job = subprocess.check_output([str(ROOT / "scripts/lab/lab"), "submit", str(path)],
                                  cwd=ROOT, text=True).strip()
    manifest = dict(tip=tip, output=str(out), jobs={"capture":job})
    (out / "jobs.json").write_text(json.dumps(manifest, indent=2) + "\n")
    print(f"capture: {job}\noutputs: {out}\nmanifest: {out / 'jobs.json'}", flush=True)


if __name__ == "__main__":
    main()
