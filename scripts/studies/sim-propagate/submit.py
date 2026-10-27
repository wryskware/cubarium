#!/usr/bin/env python3
"""Adapt the shared labd spec via resub.py, pinning both timing arms to Git."""
import json
from pathlib import Path
import runpy
import subprocess
import sys

tree = Path(__file__).resolve().parents[3]
sha = subprocess.check_output(["git", "-C", str(tree), "rev-parse", "HEAD"], text=True).strip()
base = subprocess.check_output(["git", "-C", str(tree), "rev-parse", "b0372eda"], text=True).strip()
here = Path(__file__).resolve().parent
out = tree / "runs/sim-propagate-2026-10-27"
out.mkdir(parents=True, exist_ok=True)
original_run = subprocess.run
checkpoints = [tree.parent / "cubarium" / "runs/fauna-grow-3-2026-10-25/torus" /
               f"seed{seed}/full/main/s{seed}/run/ckpt/m000090" for seed in [1, 2]]
if not checkpoints[0].is_dir():
    raise RuntimeError("seed 1's grown checkpoint is missing")
checkpoints = [path for path in checkpoints if path.is_dir()]


def submit(command, *args, **kwargs):
    if isinstance(command, list) and command[:2] == [str(tree.parent / "cubarium/scripts/lab/lab"), "submit"]:
        path = Path(command[2])
        spec = dict(kind="command", name="sim-propagate-timing", hosts=["desktop"], gpu=False,
                    threads=12, l3=True, mem_gb=16, est_h=3, timeout_h=8, priority=1, out=str(out),
                    cwd=str(tree), done_marker="DONE", fail_marker="FAILED",
                    argv=[sys.executable, str(here / "timing.py"), "all", "--repo", str(tree),
                          "--snaprun", str(tree / "scripts/lab/labkit/snaprun.py"),
                          "--slots", "/build/labd/slots", "--base", base, "--tip", sha,
                          "--study", str(tree / "scripts/run-study.py"), "--out", "{out}",
                          "--threads", "12", "--checkpoints", *map(str, checkpoints)],
                    liveness={"stall_min": 30, "paths": ["stderr.log", "builds/verify/results.tsv"] + [f"seed{seed}/{arm}/err.log"
                               for seed in range(1, len(checkpoints) + 1)
                               for arm in ["warm", "base1", "tip", "base2"]]})
        # resub.py strips private/paused fields from the template before this adapter.
        path.write_text(json.dumps(spec, indent=2) + "\n")
        (out / "spec.json").write_text(path.read_text())
        response = original_run([str(tree / "scripts/lab/lab"), "submit", str(path)], *args, **kwargs)
        if response.returncode:
            raise RuntimeError(response.stderr)
        return response
    return original_run(command, *args, **kwargs)


subprocess.run = submit
sys.argv = ["resub.py", sha, "1027-084442-sim-cost-512-15ba", "sim-propagate-timing"]
try:
    runpy.run_path("/home/wrysk/.claude/jobs/56b379dc/tmp/resub.py", run_name="__main__")
finally:
    subprocess.run = original_run
