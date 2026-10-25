#!/usr/bin/env python3
"""Copy the reed evidence specs, retarget to this package, and submit without waiting.

All build invocations use run.sh's shared lock, including the two parity builds.
The command tasks name source files directly; binaries come from pinned lab snapshots.
"""
import argparse
import copy
import json
from pathlib import Path
import subprocess

p = argparse.ArgumentParser()
p.add_argument("commit")
p.add_argument("--write-only", action="store_true")
p.add_argument("--only", default="checks,probe,census,stills",
               help="comma-separated tasks to submit (parity only when a simulate path changed)")
a = p.parse_args()
work = Path(__file__).resolve().parents[2]
main = Path("/home/wrysk/wryskware/cubarium")
old = Path("/home/wrysk/.claude/jobs/56b379dc/tmp/reed-habitat")
root = main / "runs/direct-wetting-3-2026-10-23"
art = main / "art/gen/runs/direct-wetting-3-2026-10-23"
sha = subprocess.check_output(["git", "-C", str(work), "rev-parse", a.commit + "^{commit}"], text=True).strip()


def original(name):
    # Same cleaning as the session resub helper; paths and destinations must also change.
    return {k: v for k, v in json.loads((old / f"{name}.json").read_text()).items()
            if not k.startswith("_") and k != "paused"}


specs = {}
for name in ["census", "stills", "parity"]:
    spec = original(name)
    spec.pop("binary", None)
    spec.update(name=f"direct-wetting-3-{name}-{sha[:8]}", cwd=str(work),
                out=str(root / name),
                argv=["bash", str(work / "scripts/direct-wetting/run.sh"), name, sha,
                      "{out}", "{lab}/snaprun.py", "/build/labd"])
    env = spec.setdefault("env", {})
    env.pop("MESA_VK_DEVICE_SELECT", None)  # selected and set by labd's named lane
    if name == "stills":
        spec.update(gpu="5080", vram_gb=4)
        env["R_OUT"] = str(art)
    else:
        spec["gpu"] = False
    if name == "parity":
        # parity.sh's fixed legacy destination must never receive these results.
        env["R_OUT"] = str(root / "parity/results")
    specs[name] = spec

for name, threads, mem in [("checks", 4, 20), ("probe", 4, 20)]:
    spec = copy.deepcopy(specs["census"])
    spec.update(name=f"direct-wetting-3-{name}-{sha[:8]}", threads=threads, mem_gb=mem,
                est_h=1.0, timeout_h=3, out=str(root / name))
    spec["argv"][2] = name
    specs[name] = spec

# The quick lane prevents focused checks waiting behind the census reservation. The
# build lock still ensures that this package runs at most one cargo invocation at once.
specs["checks"].update(quick=True, priority=10)
folder = work / "runs/direct-wetting-3-specs"
folder.mkdir(parents=True, exist_ok=True)
for name in a.only.split(","):
    spec = specs[name]
    file = folder / f"{name}.json"
    file.write_text(json.dumps(spec, indent=2) + "\n")
    if a.write_only:
        print(file)
    else:
        result = subprocess.run([str(work / "scripts/lab/lab"), "submit", str(file)],
                                capture_output=True, text=True, check=True, timeout=120)
        print(f"{name}: {result.stdout.strip()}")
        if result.stderr.strip():
            print(result.stderr.strip())
