#!/usr/bin/env python3
"""WRAP-CORE ring-unchanged report: reads the run folder run.sh fills, prints report.txt.

  parity/<arm>/<preset>/   base, tip, base2: 1 sim minute at threads=1, saved at minute 1
  load/<arm>/              main's terrarium save loaded by base and by tip, saved at minute 2
  torus512/                the tip founding config/desktop/terrarium-512.toml
  census/<arm>/s<seed>/    terrarium.toml, 60 sim minutes, threads=4, saved at minute 60

Byte parity compares world.bin, flora.bin, fauna.bin and minute, and the census CSV minus its
wall-clock columns (every column ending in _ms). The census section adds per-column means across
seeds for each arm at the last row, flagging columns where tip moves further from base than base2
does and further than 3 standard errors of a difference of means (seed spread).
"""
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
        elif x != y:
            out.append(f"{f} differs ({len(x)} vs {len(y)} B)")
    return "=" if not out else "; ".join(out)


def verdict(sd, cd):
    return "IDENTICAL" if sd == "=" and cd == "=" else f"saves: {sd} | csv: {cd}"


print("== arms ==")
print((read(os.path.join(R, "arms.txt")) or b"(no arms.txt)").decode(errors="replace").rstrip())

print("\n== A. strip parity (1 sim minute, threads=1, saved at minute 1) ==")
pdir = os.path.join(R, "parity", "base")
presets = sorted(os.listdir(pdir)) if os.path.isdir(pdir) else []
tally = {"base=base2": 0, "base=tip": 0}
for p in presets:
    b, t, b2 = (os.path.join(R, "parity", a, p) for a in ("base", "tip", "base2"))
    v2 = verdict(save_diff(b, b2), csv_diff(os.path.join(b, "census.csv"), os.path.join(b2, "census.csv")))
    vt = verdict(save_diff(b, t), csv_diff(os.path.join(b, "census.csv"), os.path.join(t, "census.csv")))
    tally["base=base2"] += v2 == "IDENTICAL"
    tally["base=tip"] += vt == "IDENTICAL"
    world = next((l for l in (read(os.path.join(t, "census.err")) or b"").decode(errors="replace").splitlines()
                  if l.startswith("world: ")), "(no world line)")
    print(f"{p}: base vs base2 {v2}; base vs tip {vt}; tip says {world}")
print(f"identical: base=base2 {tally['base=base2']}/{len(presets)}, base=tip {tally['base=tip']}/{len(presets)}")


if len(presets) != 9 or any(v != 9 for v in tally.values()):
    raise SystemExit("strip parity FAILED")
