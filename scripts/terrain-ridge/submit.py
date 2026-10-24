#!/usr/bin/env python3
"""Submit one pinned build/audit/capture task; return immediately, without polling."""
import json
from pathlib import Path
import sqlite3
import subprocess
import sys
import tomllib

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "scripts/lab"))
from labkit.store import Paths


def main():
    tip = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=ROOT, text=True).strip()
    out = ROOT / "art/gen/runs/terrain-ridge-2026-10-23"
    specs = out / "specs"
    specs.mkdir(parents=True, exist_ok=True)
    paths = Paths.from_env()
    # One task owns the serial build, timing and capture stages. A command's
    # `produces` does not register a producer until completion: do not submit
    # consumers of those keys while its build is pending.
    spec = dict(kind="command", hosts=["desktop"], l3=False, cwd=str(ROOT),
                done_marker="DONE", retries=0, name=f"terrain-ridge-capture-{tip[:8]}",
                threads=4, mem_gb=12, est_h=0.3, timeout_h=1,
                gpu="5080", vram_gb=4,
                env={"MESA_VK_DEVICE_SELECT": "10de:2c02!", "CUBARIUM_GPU": "5080"},
                argv=["bash", str(ROOT / "scripts/terrain-ridge/builds.sh"), tip,
                      "{out}", "{lab}/snaprun.py", str(paths.cache)])
    # Reuse only an existing P2 artifact at that branch's current commit.
    scarp = ROOT.parent / "terrain-scarp"
    scarp_config = scarp / "config/desktop/terrain-scarp-512.toml"
    comparison_note = "P2 has no existing build; equal-scale comparison skipped"
    if scarp_config.is_file():
        scarp_tip = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=scarp, text=True).strip()
        with sqlite3.connect(f"file:{paths.db}?mode=ro", uri=True) as db:
            row = db.execute("SELECT path FROM artifacts WHERE key LIKE ? ORDER BY created DESC LIMIT 1",
                             (f"%:{scarp_tip}:terrain_plan_stills",)).fetchone()
        if row and Path(row[0]).is_file():
            ours = tomllib.loads((ROOT / "config/desktop/terrain-ridge-512.toml").read_text())["world"]
            theirs = tomllib.loads(scarp_config.read_text())["world"]
            if all(ours[k] == theirs[k] for k in ("width", "depth", "voxel_m", "height")):
                spec["argv"] += [row[0], str(scarp_config)]
                comparison_note = "Existing P2 build included at the same physical scale"
    path = specs / "capture.json"
    path.write_text(json.dumps(spec, indent=2) + "\n")
    job = subprocess.check_output([str(ROOT / "scripts/lab/lab"), "submit", str(path)],
                                  cwd=ROOT, text=True).strip()
    manifest = dict(tip=tip, output=str(out), comparison=comparison_note, jobs={"capture":job})
    (out / "jobs.json").write_text(json.dumps(manifest, indent=2) + "\n")
    print(f"capture: {job}\noutputs: {out}\nmanifest: {out / 'jobs.json'}\n{comparison_note}", flush=True)


if __name__ == "__main__":
    main()
