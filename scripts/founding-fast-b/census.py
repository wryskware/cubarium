#!/usr/bin/env python3
"""FOUNDING-FAST-B (b) and (c): voxel_census founded under both modes, with `water_report`.

(b) the founded water and founders: 512² (terrarium-512.toml) seeds 1-2 and the wide strip
    (terrarium-wide.toml) seed 1, direct and simulate; (c) 30 live minutes after founding, direct,
    for 512² seed 1 and wide seed 1 (the simulate arms run as long, for reference). Four lanes,
    6 threads each, two per L3 group (run-study.py slots 0-3). Writes {out}/<arm>/census.{csv,err},
    {out}/table.md, DONE."""
import argparse
import csv
from pathlib import Path
import re
import sys
import threading

sys.path.insert(0, str(Path(__file__).parent))
import common  # noqa: E402

p = argparse.ArgumentParser()
p.add_argument("--bin", required=True)
p.add_argument("--c512", required=True)
p.add_argument("--wide", required=True)
p.add_argument("--study", required=True)
p.add_argument("--out", required=True)
a = p.parse_args()
out = Path(a.out)
SIM = "set=world.founding.water_preroll=simulate"


def arm(slot, name, cfg, seed, hours, mode):
    d = out / name
    cmd = ["python3", a.study, "--slot", str(slot), "--", a.bin, str(hours), f"config={cfg}", f"seed={seed}",
           "threads=6", "water_report"] + ([SIM] if mode == "simulate" else [])
    r = common.run(cmd, d, wall_s=4 * 3600)
    (d / "stdout.log").rename(d / "census.csv")
    (d / "stderr.log").rename(d / "census.err")
    return r


lanes = [
    (0, [("512-s1-direct", a.c512, 1, 0.5, "direct"), ("512-s2-direct", a.c512, 2, 0.02, "direct")]),
    (1, [("512-s1-simulate", a.c512, 1, 0.5, "simulate"), ("512-s2-simulate", a.c512, 2, 0.02, "simulate")]),
    (2, [("wide-s1-direct", a.wide, 1, 0.5, "direct")]),
    (3, [("wide-s1-simulate", a.wide, 1, 0.5, "simulate")]),
]
threads = [threading.Thread(target=lambda s=s, arms=arms: [arm(s, *x) for x in arms]) for s, arms in lanes]
for t in threads:
    t.start()
for t in threads:
    t.join()


def kv(line):
    return dict(re.findall(r"(\w+)=([^\s]+)", line))


SPECIES = ["bloomcrown", "umbrellafrond", "springturf", "stonecushion", "velvetpad", "glowcap", "vaulttree",
           "lanternberry", "siphonreed"]
head = ["arm", "rc", "founded_s", "preroll_ticks", "poured_m3", "flood_faces", "lake_m3", "lake_level_y",
        "lake_visible_m2", "legible_pools", "tier_pools", "pore_m3", "aquifer_m3", "residual", "land_m2",
        "founders (lineages)", "stands"]
rows, drift = [], []
for d in sorted(p for p in out.iterdir() if p.is_dir() and (p / "census.err").exists()):
    err = (d / "census.err").read_text(errors="replace")
    water = next((kv(l) for l in err.splitlines() if l.startswith("founding water:")), {})
    seeded = next((l for l in err.splitlines() if l.startswith("seeded:")), "")
    founders = re.search(r"founders=(\[[^\]]*\])", seeded)
    rc = __import__("json").loads((d / "result.json").read_text())["rc"]
    table = list(csv.DictReader(open(d / "census.csv"))) if (d / "census.csv").stat().st_size else []
    stands = "/".join(table[0].get(f"stands_{s}", "?") for s in SPECIES) if table else "?"
    rows.append([d.name, str(rc), water.get("founded_s", "?"), water.get("preroll_ticks", "?"), water.get("poured_m3", "?"),
                 water.get("flood_faces", "?"), water.get("lake_m3", "?"), water.get("lake_level_y", "?"),
                 water.get("lake_visible_m2", "?"), water.get("legible_pools", "?"), water.get("tier_pools", "?"),
                 water.get("pore_m3", "?"), water.get("aquifer_m3", "?"), water.get("residual", "?"),
                 water.get("land_m2", "?"), founders.group(1) if founders else "?", stands])
    if len(table) > 1:
        first, last = table[0], table[-1]
        lv = [float(r["lake_level_v"]) for r in table]
        drift.append(f"|{d.name}|{first['sim_min']}→{last['sim_min']}|{first['lake_level_v']}→{last['lake_level_v']} "
                     f"(min {min(lv):.3f}, max {max(lv):.3f})|{first['lake_m3']}→{last['lake_m3']}|"
                     f"{max(abs(float(r['residual'])) for r in table):.3e}|"
                     f"{'PANIC' if 'panicked' in err else 'none'}|")
md = ["# FOUNDING-FAST-B founded water, direct against simulate", "",
      "Stands at minute 0 in the order " + ", ".join(SPECIES) + "; founders per lineage as `seeded: founders=`.", "",
      "|" + "|".join(head) + "|", "|" + "---|" * len(head)]
md += ["|" + "|".join(r) + "|" for r in rows]
md += ["", "## Live after founding (lake level in voxels, lake m³, worst |residual| over the run, panics)", "",
       "|arm|minutes|lake level|lake m³|max abs residual|asserts|", "|---|---|---|---|---|---|"] + drift
(out / "table.md").write_text("\n".join(md) + "\n")
(out / "DONE").write_text("census arms finished; read table.md, <arm>/census.err and census.csv\n")
