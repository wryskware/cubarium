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

print("\n== B. a save written by main (base, stage A terrarium) loaded by base and by tip ==")
lb, lt = os.path.join(R, "load", "base"), os.path.join(R, "load", "tip")
err = (read(os.path.join(lt, "census.err")) or b"").decode(errors="replace")
print("tip world line:", next((l for l in err.splitlines() if l.startswith("world: ")), "(none)"))
print("tip loaded as Ring:", "topology Ring" in err)
print("base vs tip after the load:",
      verdict(save_diff(os.path.join(lb, "save"), os.path.join(lt, "save")),
              csv_diff(os.path.join(lb, "census.csv"), os.path.join(lt, "census.csv"))))

print("\n== C. the torus preset (config/desktop/terrarium-512.toml, tip) ==")
d = os.path.join(R, "torus512")
err = (read(os.path.join(d, "census.err")) or b"").decode(errors="replace")
print("world line:", next((l for l in err.splitlines() if l.startswith("world: ")), "(none)"))
for bad in ("terrain rejected", "panicked", "error"):
    hits = [l for l in err.splitlines() if bad in l]
    print(f"stderr lines with '{bad}': {len(hits)}" + (f" (first: {hits[0][:160]})" if hits else ""))
t = table(os.path.join(d, "census.csv"))
if t:
    head, rows, raw = t
    print(f"csv rows {len(rows)}, last sim_min {rows[-1][0] if rows else '-'}")
    for col in ("stored", "residual", "free_m3", "lake_m3", "stands_springturf", "stands_vaulttree"):
        if col in head and rows:
            i = head.index(col)
            print(f"  {col}: first {rows[0][i]} last {rows[-1][i]}")
    rh = raw[0]
    if "tick_ms" in rh and len(raw) > 1:
        i = rh.index("tick_ms")
        v = [float(r[i]) for r in raw[1:] if i < len(r) and r[i] not in ("", "nan")]
        if v:
            print(f"  tick_ms mean {statistics.mean(v):.2f} max {max(v):.2f}")
print("saved:", ", ".join(f for f in SAVES if os.path.exists(os.path.join(d, "save", f))) or "(nothing)")

print("\n== D. ring census (terrarium.toml, seeds 1-8 x 60 sim minutes, threads=4) ==")
same = {"base=base2": 0, "base=tip": 0}
seeds = []
for s in range(1, 9):
    b, t, b2 = (os.path.join(R, "census", a, f"s{s}") for a in ("base", "tip", "base2"))
    if not os.path.isdir(b):
        continue
    seeds.append(s)
    v2 = verdict(save_diff(os.path.join(b, "save"), os.path.join(b2, "save")),
                 csv_diff(os.path.join(b, "census.csv"), os.path.join(b2, "census.csv")))
    vt = verdict(save_diff(os.path.join(b, "save"), os.path.join(t, "save")),
                 csv_diff(os.path.join(b, "census.csv"), os.path.join(t, "census.csv")))
    same["base=base2"] += v2 == "IDENTICAL"
    same["base=tip"] += vt == "IDENTICAL"
    print(f"s{s}: base vs base2 {v2}; base vs tip {vt}")
print(f"identical: base=base2 {same['base=base2']}/{len(seeds)}, base=tip {same['base=tip']}/{len(seeds)}")


def last_rows(arm):
    out = {}
    for s in seeds:
        t = table(os.path.join(R, "census", arm, f"s{s}", "census.csv"))
        if t and t[1]:
            out[s] = dict(zip(t[0], t[1][-1]))
    return out


def num(x):
    try:
        v = float(x)
        return v if math.isfinite(v) else None
    except ValueError:
        return None


arms = {a: last_rows(a) for a in ("base", "tip", "base2")}
cols = []
if arms["base"]:
    cols = [c for c in next(iter(arms["base"].values())) if c != "sim_min"]
flagged, compared = [], 0
lines = []
for c in cols:
    vals = {a: [v for v in (num(r.get(c, "")) for r in arms[a].values()) if v is not None] for a in arms}
    if any(len(v) < 2 for v in vals.values()):
        continue
    compared += 1
    m = {a: statistics.mean(v) for a, v in vals.items()}
    # The standard error of a difference of two arms' means over the seeds' spread.
    se = statistics.stdev(vals["base"]) * math.sqrt(2.0 / len(vals["base"]))
    gap_t, gap_2 = abs(m["tip"] - m["base"]), abs(m["base2"] - m["base"])
    if gap_t > 0 and gap_t > gap_2 and gap_t > 3 * se:
        flagged.append((c, m["base"], m["tip"], m["base2"], se))
    if c.startswith(KEY) or c in KEY:
        lines.append(f"  {show(c)}: base {m['base']:.4g} tip {m['tip']:.4g} base2 {m['base2']:.4g} (se {se:.3g})")
print(f"last-row means over {len(seeds)} seeds, key columns:")
print("\n".join(lines) if lines else "  (none)")
print(f"columns compared {compared}; tip outside base2's gap and 3 se: {len(flagged)}")
for c, b, t, b2, se in flagged[:40]:
    print(f"  FLAG {show(c)}: base {b:.4g} tip {t:.4g} base2 {b2:.4g} se {se:.3g}")


def tick_ms(arm):
    v = []
    for s in seeds:
        t = table(os.path.join(R, "census", arm, f"s{s}", "census.csv"))
        if t and "tick_ms" in t[2][0]:
            i = t[2][0].index("tick_ms")
            v += [float(r[i]) for r in t[2][1:] if i < len(r) and num(r[i]) is not None]
    return statistics.mean(v) if v else float("nan")


print("tick_ms mean per arm (wall clock, not compared): "
      + ", ".join(f"{a} {tick_ms(a):.2f}" for a in ("base", "tip", "base2")))
