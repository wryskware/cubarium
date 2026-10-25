#!/usr/bin/env python3
"""RAISED-LAKES: write the labd specs for the checks, the 30-minute probe and the strip parity at
one commit, and submit them without waiting. Every cargo invocation goes through run.sh's lock."""
import argparse
import json
from pathlib import Path
import subprocess

p = argparse.ArgumentParser()
p.add_argument("commit")
p.add_argument("--write-only", action="store_true")
p.add_argument("--only", default="checks,probe,parity")
p.add_argument("--base", default=None, help="base commit for parity and found512 (run.sh's default otherwise)")
p.add_argument("--out", type=Path, default=Path("/home/wrysk/wryskware/cubarium/runs/raised-lakes-2026-10-23"))
a = p.parse_args()
work = Path(__file__).resolve().parents[2]
root = a.out.resolve()
sha = subprocess.check_output(["git", "-C", str(work), "rev-parse", a.commit + "^{commit}"], text=True).strip()
shape = {
    "checks": dict(threads=4, mem_gb=20, est_h=0.75, timeout_h=3, quick=True, priority=10),
    "probe": dict(threads=16, mem_gb=16, est_h=1.5, timeout_h=4, priority=1),
    "parity": dict(threads=8, mem_gb=16, est_h=2.0, timeout_h=6, priority=1),
    "found512": dict(threads=12, mem_gb=24, est_h=1.0, timeout_h=3, priority=1),
}
base = [] if a.base is None else [subprocess.check_output(
    ["git", "-C", str(work), "rev-parse", a.base + "^{commit}"], text=True).strip()]
folder = root / "specs"
folder.mkdir(parents=True, exist_ok=True)
for name in a.only.split(","):
    spec = {
        "kind": "command",
        "hosts": ["desktop"],
        "gpu": False,
        "l3": name == "found512",
        "cwd": str(work),
        "done_marker": "DONE",
        "retries": 0,
        "name": f"{root.name}-{name}-{sha[:8]}",
        "out": str(root / name),
        "argv": ["bash", str(work / "scripts/raised-lakes/run.sh"), name, sha, "{out}", "{lab}/snaprun.py", "/build/labd", *base],
        **shape[name],
    }
    file = folder / f"{name}.json"
    file.write_text(json.dumps(spec, indent=2) + "\n")
    if a.write_only:
        print(file)
        continue
    r = subprocess.run([str(work / "scripts/lab/lab"), "submit", str(file)], capture_output=True, text=True, timeout=120)
    print(f"{name}: rc={r.returncode} {r.stdout.strip()} {r.stderr.strip()}")
