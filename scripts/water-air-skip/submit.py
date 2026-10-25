#!/usr/bin/env python3
"""Submit WATER-AIR-SKIP's timing job (timing.sh): base/tip/base/tip/base on one L3 group at
heights 128 and 256, founded sim and water alone. Never waits or polls; prints the job id.

    submit.py BASE TIP [--out DIR]
"""
import argparse
import json
from pathlib import Path
import subprocess

p = argparse.ArgumentParser()
p.add_argument("base")
p.add_argument("tip")
p.add_argument("--out", type=Path, default=Path("/home/wrysk/wryskware/cubarium/runs/water-air-skip-timing-2026-10-24"))
a = p.parse_args()
work = Path(__file__).resolve().parents[2]
rev = lambda c: subprocess.check_output(["git", "-C", str(work), "rev-parse", c + "^{commit}"], text=True).strip()
base, tip = rev(a.base), rev(a.tip)
out = a.out.resolve()
(out / "specs").mkdir(parents=True, exist_ok=True)
spec = {
    "kind": "command",
    "hosts": ["desktop"],
    "gpu": False,
    "l3": False,
    "cwd": "/home/wrysk/wryskware/cubarium",
    "done_marker": "DONE",
    "retries": 0,
    "name": f"water-air-skip-timing-{tip[:8]}",
    "out": str(out / "run"),
    "threads": 16,
    "mem_gb": 24,
    "est_h": 0.5,
    "timeout_h": 2,
    "priority": 10,
    "env": {"CARGO_BUILD_JOBS": "4"},
    "argv": ["bash", str(work / "scripts/water-air-skip/timing.sh"), base, tip, "{out}", "{lab}/snaprun.py", "/build/labd"],
}
file = out / "specs" / "timing.json"
file.write_text(json.dumps(spec, indent=2) + "\n")
r = subprocess.run([str(work / "scripts/lab/lab"), "submit", str(file)], capture_output=True, text=True, timeout=120)
print(f"timing: rc={r.returncode} {r.stdout.strip()} {r.stderr.strip()}")
