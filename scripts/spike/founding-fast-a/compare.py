#!/usr/bin/env python3
"""Strict adapted WRAP-CORE comparator: all nine presets and two minute-zero torus saves."""
import csv
import math
import os
import statistics
import sys

R = sys.argv[1]
SAVES = ("world.bin", "flora.bin", "fauna.bin", "minute")
KEY = ("stands_", "animals_", "lake_m3", "free_m3", "pore_m3", "aquifer_m3", "stored", "residual",
       "carcasses", "rain_in", "cloud_m3", "reservoir_m3")


def show(name):
    # The pack predator's old code identifier never goes into a report.
    return name.replace("chorister", "veilhound")


def read(path):
    try:
        with open(path, "rb") as f:
            return f.read()
    except OSError:
        return None


def table(path):
    try:
        with open(path, newline="") as f:
            rows = list(csv.reader(f))
    except OSError:
        return None
    if not rows:
        return None
    head = rows[0]
    keep = [i for i, h in enumerate(head) if not h.endswith("_ms")]
    return [head[i] for i in keep], [[r[i] if i < len(r) else "" for i in keep] for r in rows[1:]], rows


def csv_diff(a, b):
    """'=' when the CSVs agree outside the _ms columns, else a short account of where they part."""
    ta, tb = table(a), table(b)
    if ta is None or tb is None:
        return "missing csv" + (" (a)" if ta is None else "") + (" (b)" if tb is None else "")
    (ha, ra, _), (hb, rb, _) = ta, tb
    if ha != hb:
        return f"headers differ ({len(ha)} vs {len(hb)} columns)"
    if len(ra) != len(rb):
        return f"rows differ ({len(ra)} vs {len(rb)})"
    for n, (x, y) in enumerate(zip(ra, rb)):
        if x != y:
            cols = [ha[i] for i in range(len(ha)) if x[i] != y[i]]
            return (f"row {n} (sim_min {x[0]}) first differs in {len(cols)} columns: "
                    + ", ".join(show(c) for c in cols[:8]) + (" …" if len(cols) > 8 else ""))
    return "="


def save_diff(a, b):
    out = []
    for f in SAVES:
        x, y = read(os.path.join(a, f)), read(os.path.join(b, f))
        if x is None or y is None:
            out.append(f"{f} missing")
        elif not x or not y:
            out.append(f"{f} empty")
        elif x != y:
            out.append(f"{f} differs ({len(x)} vs {len(y)} B)")
    return "=" if not out else "; ".join(out)


def verdict(sd, cd):
    return "IDENTICAL" if sd == "=" and cd == "=" else f"saves: {sd} | csv: {cd}"


PRESETS = ("terrarium", "widescreen", "d72", "d96", "widescreen-deep", "wide", "voxel", "tachyon", "preset-small")
failed = False
print("== arms ==")
print((read(os.path.join(R, "arms.txt")) or b"MISSING arms.txt").decode(errors="replace").rstrip())
print("\n== strip parity: minute 1 saves; CSV timing columns excluded ==")
for preset in PRESETS:
    b, t, b2 = (os.path.join(R, "parity", a, preset) for a in ("base", "tip", "base2"))
    for label, other in (("base=base2", b2), ("base=tip", t)):
        sd = save_diff(b, other)
        cd = csv_diff(os.path.join(b, "census.csv"), os.path.join(other, "census.csv"))
        tables = [table(os.path.join(d, "census.csv")) for d in (b, other)]
        if any(x is None or len(x[1]) < 2 for x in tables):
            cd = "missing start or minute-one csv row"
        minutes = [read(os.path.join(d, "minute")) for d in (b, other)]
        rc = [read(os.path.join(d, "rc")) for d in (b, other)]
        good = sd == "=" and cd == "=" and minutes == [b"1", b"1"] and rc == [b"0\n", b"0\n"]
        print(f"{preset} {label}: {'IDENTICAL' if good else 'FAIL'}; saves={sd}; csv={cd}; minute={minutes}; rc={rc}")
        failed |= not good
print("\n== 512 torus: founding immediately after populate; minute 0, zero live ticks ==")
for seed in (1, 2):
    b, t = (os.path.join(R, "torus512", a, f"s{seed}") for a in ("base", "tip"))
    sd = save_diff(os.path.join(b, "save"), os.path.join(t, "save"))
    minutes = [read(os.path.join(d, "save", "minute")) for d in (b, t)]
    rc = [read(os.path.join(d, "rc")) for d in (b, t)]
    good = sd == "=" and minutes == [b"0", b"0"] and rc == [b"0\n", b"0\n"]
    print(f"seed {seed} base=tip: {'IDENTICAL' if good else 'FAIL'}; saves={sd}; minute={minutes}; rc={rc}")
    failed |= not good
print("\nResult:", "FAIL" if failed else "PASS (9 presets including base repeat; 2 zero-tick torus seeds)")
sys.exit(1 if failed else 0)
