#!/usr/bin/env python3
"""One labd command: profile both minute-90 saves sequentially, 12 workers each.

No new saves/captures. All output is census CSV and minute timing/roster lines.
The task reserves one L3 group; run-study pins every child within that mask.
"""
import argparse
import json
import os
from pathlib import Path
import subprocess


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", required=True)
    parser.add_argument("--pin", required=True)
    parser.add_argument("--out", required=True, type=Path)
    parser.add_argument("checkpoints", nargs="+", type=Path)
    args = parser.parse_args()
    args.out.mkdir(parents=True, exist_ok=True)
    for index, checkpoint in enumerate(args.checkpoints):
        if int((checkpoint / "minute").read_text()) != 90:
            raise RuntimeError(f"expected minute-90 checkpoint: {checkpoint}")
        out = args.out / f"seed{index + 1}"
        out.mkdir(exist_ok=True)
        cmd = ["python3", args.pin, "--slot", str(index), "--", args.binary,
               "3", f"load={checkpoint}", "threads=12"]
        (out / "command.json").write_text(json.dumps(cmd, indent=2) + "\n")
        with (out / "census.csv").open("w") as stdout, (out / "err.log").open("w") as stderr:
            proc = subprocess.Popen(cmd, stdout=stdout, stderr=subprocess.PIPE, text=True)
            verified = False
            assert proc.stderr is not None
            for line in proc.stderr:
                stderr.write(line)
                stderr.flush()
                if not verified and line.startswith("census: actual world seed"):
                    allowed = os.sched_getaffinity(proc.pid)
                    threads = {}
                    for status in Path(f"/proc/{proc.pid}/task").glob("*/status"):
                        mask = os.sched_getaffinity(int(status.parent.name))
                        if not mask <= allowed:
                            proc.kill()
                            raise RuntimeError(f"thread {status.parent.name} widened its affinity")
                        threads[status.parent.name] = sorted(mask)
                    if len(allowed) < 12:
                        proc.kill()
                        raise RuntimeError("fewer than 12 CPUs available to simulation")
                    (out / "affinity.json").write_text(json.dumps(threads, indent=2) + "\n")
                    verified = True
            rc = proc.wait()
        if rc or not verified:
            raise RuntimeError(f"seed {index + 1} failed: rc={rc}, affinity_verified={verified}")
        # Require every one-minute window, not just a successful process exit.
        minutes = set()
        for line in (out / "err.log").read_text().splitlines():
            if line.startswith("fauna-act: "):
                minutes.add(int(line.split("min=", 1)[1].split()[0]))
        if minutes != set(range(91, 271)):
            raise RuntimeError(f"incomplete windows for seed {index + 1}: {sorted(minutes)}")
        (out / "DONE").write_text("profiled 180 sim-minutes from minute 90, all windows present\n")
    (args.out / "DONE").write_text("all seeds profiled 180 sim-minutes; inspect err.log and sim-act-read.py\n")


if __name__ == "__main__":
    main()
