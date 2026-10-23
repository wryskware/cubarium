#!/usr/bin/env python3
"""Submit pinned P3 builds, geometry audits and P01 camera captures; return immediately."""
import json
from pathlib import Path
import subprocess
import sqlite3
import tomllib
import sys

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "scripts/lab"))
from labkit.store import Paths


def main():
    tip = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=ROOT, text=True).strip()
    out = ROOT / "art/gen/runs/terrain-ridge-2026-10-23"
    specs = out / "specs"
    specs.mkdir(parents=True, exist_ok=True)
    paths = Paths.from_env()
    common = dict(kind="command", hosts=["desktop"], l3=False, cwd=str(ROOT),
                  done_marker="DONE", retries=0)
    binaries = {name: f"terrain-p3:{tip}:{name}" for name in ("terrain_plan", "terrain_plan_stills")}
    build = dict(common, name=f"terrain-ridge-build-{tip[:8]}", threads=4, mem_gb=12,
                 est_h=0.1, timeout_h=0.5,
                 argv=["bash", str(ROOT / "scripts/terrain-ridge/builds.sh"), tip,
                       "{out}", "{lab}/snaprun.py", str(paths.cache)],
                 produces={key: f"tip/artifact/{name}" for name, key in binaries.items()})
    tasks = [("builds", build)]
    for name, binary, threads, mem, hours in [
        ("timing", "terrain_plan", 1, 8, 0.05),
        ("stills", "terrain_plan_stills", 4, 12, 0.2),
    ]:
        script = "geometry" if name == "timing" else name
        spec = dict(common, name=f"terrain-ridge-{name}-{tip[:8]}", threads=threads,
                    mem_gb=mem, est_h=hours, timeout_h=1, inputs=[binaries[binary]],
                    argv=["bash", str(ROOT / f"scripts/terrain-ridge/{script}.sh"),
                          f"{{input:{binaries[binary]}}}", "{out}"])
        if name == "stills":
            spec.update(gpu="5080", vram_gb=4,
                        env={"MESA_VK_DEVICE_SELECT": "10de:2c02!", "CUBARIUM_GPU": "5080"})
        tasks.append((name, spec))
    # Only reuse an already-built P2 artifact. Never build or change another worker's tree.
    scarp = ROOT.parent / "terrain-scarp"
    scarp_config = scarp / "config/desktop/terrain-scarp-512.toml"
    comparison = None
    if scarp_config.is_file():
        scarp_tip = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=scarp, text=True).strip()
        with sqlite3.connect(f"file:{paths.db}?mode=ro", uri=True) as db:
            row = db.execute("SELECT path FROM artifacts WHERE key LIKE ? ORDER BY created DESC LIMIT 1",
                             (f"%:{scarp_tip}:terrain_plan_stills",)).fetchone()
        if row and Path(row[0]).is_file():
            ours = tomllib.loads((ROOT / "config/desktop/terrain-ridge-512.toml").read_text())["world"]
            theirs = tomllib.loads(scarp_config.read_text())["world"]
            if all(ours[k] == theirs[k] for k in ("width", "depth", "voxel_m", "height")):
                comparison = Path(row[0])
    if comparison is not None:
        tasks.append(("scarp-comparison", dict(common, name=f"terrain-ridge-vs-scarp-{tip[:8]}",
            threads=4, mem_gb=12, est_h=0.2, timeout_h=1, gpu="5080", vram_gb=4,
            env={"MESA_VK_DEVICE_SELECT": "10de:2c02!", "CUBARIUM_GPU": "5080"},
            argv=["bash", str(ROOT / "scripts/terrain-ridge/compare.sh"),
                  str(comparison), str(scarp_config), "{out}"])))
        comparison_note = "P2 build found; equal-scale seed 1/2 comparison submitted"
    else:
        comparison_note = "P2 has no existing build; equal-scale comparison skipped"
    manifest = dict(tip=tip, output=str(out), comparison=comparison_note, jobs={})
    for name, spec in tasks:
        path = specs / f"{name}.json"
        path.write_text(json.dumps(spec, indent=2) + "\n")
        job = subprocess.check_output([str(ROOT / "scripts/lab/lab"), "submit", str(path)],
                                      cwd=ROOT, text=True).strip()
        manifest["jobs"][name] = job
        (out / "jobs.json").write_text(json.dumps(manifest, indent=2) + "\n")
        print(f"{name}: {job}", flush=True)
    print(f"outputs: {out}\nmanifest: {out / 'jobs.json'}\n{comparison_note}", flush=True)


if __name__ == "__main__":
    main()
