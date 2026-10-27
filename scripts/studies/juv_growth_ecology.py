"""Segment discovery and deduplication reused from eco-health-2026-10-25/eco_read.py."""


import csv
import math
from collections import defaultdict
from pathlib import Path


def runs_of(jobs):
    found = defaultdict(lambda: {"census": [], "life": [], "vitals": []})
    for job in jobs:
        for c in sorted(Path(job).glob("**/census.csv")):
            parts = c.parts
            if "starts" in parts or "inputs" in parts:
                continue
            seed, arm = c.parent.name, c.parent.parent.name
            if not seed.startswith("s"):
                continue
            key = (arm, seed[1:])
            found[key]["census"].append(c)
            for kind, name in (("life", "life.csv"), ("vitals", "vitals.csv")):
                f = c.parent / "vitals" / name
                if f.exists():
                    found[key][kind].append(f)
    return found


def num(v):
    try:
        return float(v)
    except (TypeError, ValueError):
        return float("nan")


def census(paths):
    by = {}
    for p in paths:
        with open(p) as fh:
            for r in csv.DictReader(fh):
                m = num(r.get("sim_min"))
                if not math.isnan(m):
                    by[m] = r
    return by


def counter(paths, col):
    """A cumulative ledger column summed over segments: some counters (dispersed_*) restart at a
    load, others persist; the sum of each file's (last - first), plus the first file's first
    value, is right either way."""
    series = []
    for p in paths:
        with open(p) as fh:
            vals = [(num(r.get("sim_min")), num(r.get(col))) for r in csv.DictReader(fh)]
        vals = [v for v in vals if not math.isnan(v[0]) and not math.isnan(v[1])]
        if vals:
            series.append(vals)
    if not series:
        return float("nan")
    series.sort(key=lambda v: v[0][0])
    return series[0][0][1] + sum(v[-1][1] - v[0][1] for v in series)


def life(paths):
    best = {}
    for p in paths:
        with open(p) as fh:
            for r in csv.DictReader(fh):
                k = (r["lineage"], r["id"])
                prev = best.get(k)
                if prev is None or num(r["last_seen_minute"]) >= num(prev["last_seen_minute"]):
                    if prev is not None:
                        # A later segment sees an earlier-born body as "observed": keep its
                        # birth, and the transition minutes an earlier row already booked.
                        if prev["origin"] == "born":
                            r = dict(r, origin="born", parent_id=prev["parent_id"])
                        for col in ("independent_minute", "matured_minute"):
                            if not r[col] and prev[col]:
                                r = dict(r, **{col: prev[col]})
                    best[k] = r
                elif r["origin"] == "born":
                    best[k] = dict(prev, origin="born", parent_id=r["parent_id"])
    return list(best.values())


def vitals(paths, lineage):
    by = {}
    for p in paths:
        with open(p) as fh:
            for r in csv.DictReader(fh):
                if r["lineage"] == lineage:
                    by[num(r["minute"])] = r
    return by


def at(by, m):
    ks = [k for k in by if k <= m]
    return by[max(ks)] if ks else None


def lineages(by):
    if not by:
        return []
    row = next(iter(by.values()))
    return [k[len("founders_"):] for k in row if k.startswith("founders_")]
