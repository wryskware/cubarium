#!/usr/bin/env python3
"""LS-NURSE: the loftstrider calves' nursing, main against the tip, from shared saved starts.

    ls_nurse.py --bin BIN --out OUT --minutes M --threads T --start 1=CKPT --start 2=CKPT \
        --copy-to DIR [--set PATH=VALUE ...]

Runs `ls_nurse_trace` (BIN) once per seed and arm, every run in parallel: arm `main` loads
the start as saved (the loftstrider's nursing off, so the tip's code is inert: its ground walk
to the mother runs only for a nursing lineage), arm `tip` adds the `--set`s (its nursing on).
Each run is pinned to one L3 group: labd's LABD_INSTANCE_CPUS (`;`-separated, one group per
instance) when set, then `scripts/run-study.py --slot 0` inside it at idle priority. At the
end it reads the runs (`ls_nurse_read.py`), copies the traces and the reading to
`--copy-to`, and writes `DONE` (with each run's exit status) in OUT and there.
"""

import argparse
import os
from pathlib import Path
import shutil
import subprocess
import sys

HERE = Path(__file__).resolve().parent


def cpus(text):
    out = set()
    for part in text.split(","):
        a, _, b = part.partition("-")
        out.update(range(int(a), int(b or a) + 1))
    return out


def main(argv=None):
    p = argparse.ArgumentParser()
    p.add_argument("--bin", required=True)
    p.add_argument("--out", required=True, type=Path)
    p.add_argument("--minutes", type=float, required=True)
    p.add_argument("--threads", type=int, default=4)
    p.add_argument("--every-s", type=float, default=30.0)
    p.add_argument("--start", action="append", required=True, metavar="SEED=CKPT")
    p.add_argument("--set", action="append", default=[], metavar="PATH=VALUE")
    p.add_argument("--copy-to", type=Path, required=True)
    a = p.parse_args(argv)
    starts = dict(s.split("=", 1) for s in a.start)
    groups = [cpus(g) for g in os.environ.get("LABD_INSTANCE_CPUS", "").split(";") if g.strip()]
    wrapper = HERE.parent / "run-study.py"
    runs = []
    for seed, ckpt in sorted(starts.items()):
        for arm, sets in (("main", []), ("tip", a.set)):
            out = a.out / arm / f"s{seed}"
            out.mkdir(parents=True, exist_ok=True)
            cmd = [sys.executable, str(wrapper), "--slot", str(len(runs)), "--", "chrt", "-i", "0", "nice", "-n", "19",
                   a.bin, f"load={ckpt}", f"minutes={a.minutes}", f"threads={a.threads}", f"every_s={a.every_s}",
                   f"out={out}", *[f"set={s}" for s in sets]]
            group = groups[len(runs) % len(groups)] if groups else None
            if group is not None:
                cmd[3] = "0"  # the slot inside its own group
            log = open(out / "err.log", "w")
            runs.append((arm, seed, out, subprocess.Popen(
                cmd, stdout=log, stderr=subprocess.STDOUT,
                preexec_fn=(lambda g=group: os.sched_setaffinity(0, g)) if group is not None else None)))
            print("launched", arm, seed, " ".join(cmd), flush=True)
    status = []
    for arm, seed, out, proc in runs:
        rc = proc.wait()
        status.append(f"{arm} s{seed} rc={rc}" + (" FAILED" if (out / "FAILED").exists() or not (out / "DONE").exists() else ""))
    reading = subprocess.run([sys.executable, "-I", str(HERE / "ls_nurse_read.py"), str(a.out)], capture_output=True, text=True)
    (a.out / "reading.txt").write_text(reading.stdout + reading.stderr)
    a.copy_to.mkdir(parents=True, exist_ok=True)
    for arm, seed, out, _ in runs:
        dest = a.copy_to / arm / f"s{seed}"
        dest.mkdir(parents=True, exist_ok=True)
        for name in ("calves.csv", "err.log", "DONE", "FAILED"):
            if (out / name).exists():
                shutil.copy2(out / name, dest / name)
    shutil.copy2(a.out / "reading.txt", a.copy_to / "reading.txt")
    ok = all("FAILED" not in s and s.split("rc=")[1].startswith("0") for s in status)
    done = ("ok: " if ok else "failed: ") + "; ".join(status) + "\n"
    (a.copy_to / "DONE").write_text(done)
    (a.out / "DONE").write_text(done)
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
