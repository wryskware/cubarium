#!/usr/bin/env python3
"""FINE-SKIN-PERF: what else used the 5090 during each measurement.

    contention.py ROWS_CSV PMON_LOG GPU_CSV OUR_PID

ROWS_CSV: label,start_unix,end_unix (fine_voxel_capture skin-perf). PMON_LOG: `nvidia-smi pmon
-s um -d 1 -o DT`. GPU_CSV: `nvidia-smi --query-gpu=timestamp,utilization.gpu,memory.used,
memory.total --format=csv,noheader,nounits -lms 500`. Prints, per measurement, the whole GPU's
mean and max utilisation and every other process's max SM % (pmon samples within the window
widened by a second each side).
"""
import csv
import sys
import time
from datetime import datetime


def pmon(path):
    cols, out = None, []
    for line in open(path, errors="replace"):
        if line.startswith("#"):
            if cols is None:
                cols = line[1:].split()
            continue
        f = line.split()
        if cols is None or len(f) < len(cols):
            continue
        r = dict(zip(cols, f))
        try:
            t = time.mktime(time.strptime(r["Date"] + " " + r["Time"], "%Y%m%d %H:%M:%S"))
        except (KeyError, ValueError):
            continue
        sm = r.get("sm", "-")
        out.append((t, r.get("pid", "-"), r.get("command", "?"), int(sm) if sm.isdigit() else 0, r.get("fb", "-")))
    return out


def util(path):
    out = []
    for row in csv.reader(open(path, errors="replace")):
        if len(row) < 4:
            continue
        try:
            t = datetime.strptime(row[0].strip(), "%Y/%m/%d %H:%M:%S.%f").timestamp()
            out.append((t, int(row[1]), int(row[2]), int(row[3])))
        except ValueError:
            continue
    return out


def main():
    rows_path, pmon_path, gpu_path, ours = sys.argv[1:5]
    samples, gpu = pmon(pmon_path), util(gpu_path)
    print("measurement | GPU util mean/max % (all processes) | GPU memory used MiB (max) | other processes' max SM % in the window (pid command: sm%, fb MiB)")
    for r in csv.DictReader(open(rows_path)):
        a, b = float(r["start_unix"]), float(r["end_unix"])
        g = [s for s in gpu if a - 0.5 <= s[0] <= b + 0.5]
        others = {}
        for t, pid, cmd, sm, fb in samples:
            if a - 1 <= t <= b + 1 and pid not in (ours, "-"):
                k = f"{pid} {cmd}"
                if sm >= others.get(k, (-1, ""))[0]:
                    others[k] = (sm, fb)
        busy = ", ".join(f"{k}: {v[0]}%, {v[1]}" for k, v in sorted(others.items(), key=lambda kv: -kv[1][0])) or "none"
        mean = sum(s[1] for s in g) / len(g) if g else float("nan")
        mx = max((s[1] for s in g), default=-1)
        mem = max((s[2] for s in g), default=-1)
        print(f"{r['label']:24} | {mean:5.1f} / {mx:3d} | {mem:6d} | {busy}")


if __name__ == "__main__":
    main()
