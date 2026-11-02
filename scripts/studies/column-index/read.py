#!/usr/bin/env python3
"""Read a COLUMN-INDEX batch (LAYOUT-SPIKE's reader): read.py RUN_DIR -> RUN_DIR/report.txt.

Table A: per save, each arm's plant-tick FloraStep and Settle (mean of both
passes), and the change against base (the mean of base and base_end over both passes).
Table B: the plant sub-phases per arm, summed over saves, against base.
Table C ("animals"): FaunaStep on the plant ticks and on the other ticks, against base.
Table D: drift and noise: base vs base_end, and pass 1 vs pass 2 per arm.
Table E: the end-state digests (stands and animals by id) per arm and save.
"""
import csv, sys
from collections import defaultdict
from pathlib import Path

run = Path(sys.argv[1])
rows = list(csv.DictReader(open(run / "table.tsv"), delimiter="\t"))
arms = list(dict.fromkeys(r["arm"] for r in rows))
saves = list(dict.fromkeys(r["save"] for r in rows))
PH = ["Prune", "SkyCache", "Drown", "Light", "Drink", "Feed", "Grow", "Cover", "Decompose", "SeedBank", "Propagate", "Crowns"]


def mean(xs):
    xs = list(xs)
    return sum(xs) / len(xs) if xs else float("nan")


def val(arm, save, key):
    if arm == "base*":
        return mean(float(r[key]) for r in rows if r["arm"] in ("base", "base_end") and r["save"] == save)
    return mean(float(r[key]) for r in rows if r["arm"] == arm and r["save"] == save)


out = []
p = out.append
show = ["base*"] + [a for a in arms if a not in ("base", "base_end")]
p("A. plant-tick FloraStep ms (and vs base*), then Settle ms on the plant tick")
p("save\t" + "\t".join(show))
for s in saves:
    b = val("base*", s, "p_FloraStep")
    p(s + "\t" + "\t".join(f"{val(a, s, 'p_FloraStep'):.1f} ({(val(a, s, 'p_FloraStep') / b - 1) * 100:+.1f}%)" for a in show))
for s in saves:
    b = val("base*", s, "p_Settle")
    p(s + " Settle\t" + "\t".join(f"{val(a, s, 'p_Settle'):.2f} ({(val(a, s, 'p_Settle') / b - 1) * 100:+.1f}%)" for a in show))
p("")
p("B. plant sub-phases ms, summed over the library saves (s*), vs base*")
lib = [s for s in saves if s.startswith("s")]
p("phase\t" + "\t".join(show))
for ph in PH + ["FloraStep"]:
    b = sum(val("base*", s, f"p_{ph}") for s in lib)
    p(ph + "\t" + "\t".join(f"{sum(val(a, s, f'p_{ph}') for s in lib):.1f} ({(sum(val(a, s, f'p_{ph}') for s in lib) / b - 1) * 100 if b else 0:+.1f}%)" for a in show))
p("world5 phases\t" + "\t".join(show))
if "world5" in saves:
    for ph in PH + ["FloraStep"]:
        b = val("base*", "world5", f"p_{ph}")
        p(ph + "\t" + "\t".join(f"{val(a, 'world5', f'p_{ph}'):.1f} ({(val(a, 'world5', f'p_{ph}') / b - 1) * 100 if b else 0:+.1f}%)" for a in show))
p("")
p("C. FaunaStep ms: plant ticks / other ticks (vs base*)")
p("save\t" + "\t".join(show))
for s in saves:
    bp, bo = val("base*", s, "p_FaunaStep"), val("base*", s, "o_FaunaStep")
    p(s + "\t" + "\t".join(f"{val(a, s, 'p_FaunaStep'):.2f}/{val(a, s, 'o_FaunaStep'):.2f} ({(val(a, s, 'o_FaunaStep') / bo - 1) * 100:+.1f}%)" for a in show))
p("")
p("D. noise: base vs base_end, and |pass1 - pass2| / mean, FloraStep")
for s in saves:
    a, e = val("base", s, "p_FloraStep"), val("base_end", s, "p_FloraStep")
    spread = []
    for arm in arms:
        v = [float(r["p_FloraStep"]) for r in rows if r["arm"] == arm and r["save"] == s]
        if len(v) == 2:
            spread.append(abs(v[0] - v[1]) / mean(v) * 100)
    p(f"{s}\tbase {a:.1f} base_end {e:.1f} ({(e / a - 1) * 100:+.1f}%)\tpass spread mean {mean(spread):.1f}% max {max(spread):.1f}%")
p("")
p("E. end-state digests (plants/animals) per arm, pass 1")
for s in saves:
    d = defaultdict(list)
    for r in rows:
        if r["save"] == s and r["pass"] == "1":
            d[(r["digest_plants"], r["digest_animals"])].append(r["arm"])
    p(s + "\t" + " | ".join(f"{k[0][:8]}/{k[1][:8]}: {','.join(v)}" for k, v in d.items()))
p("")
p("F. layout facts (s1m723 first row): " + ", ".join(f"{k}={rows[0][k]}" for k in ("stands", "ground", "animals", "stand_bytes", "ground_bytes", "stand_columns", "ground_columns")))
if (run / "perf.tsv").exists():
    p("")
    p("G. perf (ticks only: ticks=T minus ticks=0)")
    p((run / "perf.tsv").read_text().rstrip())
text = "\n".join(out) + "\n"
(run / "report.txt").write_text(text)
print(text)
