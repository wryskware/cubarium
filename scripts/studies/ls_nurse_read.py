#!/usr/bin/env python3
"""Read an LS-NURSE run (`ls_nurse.py`): per arm, seed and calf, by age band.

    python3 -I scripts/studies/ls_nurse_read.py OUT [--band-min 30] [--contact-m 2.2]

For each calf born in the run (first seen younger than one band), per age band: the mean and
median ground distance to its mother, the share of samples within `--contact-m` (3D), its
reserve over its cap (mean and minimum), its size over the adult's at the band's end, its
mother's reserve over her cap (mean), the lineage's milk received in the band (the ledger's
`nursed_received`, all loftstrider calves together), and the layers that steered it most.
"""

import argparse
import csv
from collections import Counter, defaultdict
from pathlib import Path
from statistics import mean, median


def f(x):
    return float(x) if x not in ("", None) else None


def main():
    p = argparse.ArgumentParser()
    p.add_argument("out", type=Path)
    p.add_argument("--band-min", type=float, default=30.0)
    p.add_argument("--contact-m", type=float, default=2.2)
    a = p.parse_args()
    band_s = a.band_min * 60
    for path in sorted(a.out.glob("*/s*/calves.csv")):
        arm, seed = path.parent.parent.name, path.parent.name
        rows = list(csv.DictReader(path.open()))
        calves = defaultdict(list)
        for r in rows:
            calves[r["calf"]].append(r)
        print(f"== {arm} {seed}: {len(calves)} calves traced")
        for calf, rs in sorted(calves.items(), key=lambda kv: float(kv[1][0]["minute"])):
            if float(rs[0]["age_s"]) > band_s:
                continue  # older than a band at the load: not one of this run's newborns
            print(f"  calf {calf} (mother {rs[0]['mother']}), born ~m{float(rs[0]['minute']) - float(rs[0]['age_s']) / 60:.0f},"
                  f" last seen m{float(rs[-1]['minute']):.0f} at {float(rs[-1]['age_s']) / 3600:.2f} h")
            print("    age_h    dist_mean dist_med contact  res_mean res_min  size_end  mom_res  milk_rcvd  dep  steer")
            bands = defaultdict(list)
            for r in rs:
                bands[int(float(r["age_s"]) // band_s)].append(r)
            for b in sorted(bands):
                br = bands[b]
                d = [f(r["dist_m"]) for r in br if f(r["dist_m"]) is not None]
                d3 = [f(r["dist3d_m"]) for r in br if f(r["dist3d_m"]) is not None]
                res = [float(r["calf_reserve_frac"]) for r in br]
                mom = [f(r["mother_reserve_frac"]) for r in br if f(r["mother_reserve_frac"]) is not None]
                milk = float(br[-1]["milk_received"]) - float(br[0]["milk_received"])
                steer = ",".join(f"{k}:{v * 100 // len(br)}%" for k, v in Counter(r["steer"] for r in br).most_common(3))
                dep = mean(int(r["dependent"]) for r in br)
                contact = sum(x <= a.contact_m for x in d3) / len(d3) if d3 else float("nan")
                print(f"    {b * a.band_min / 60:4.1f}-{(b + 1) * a.band_min / 60:<4.1f}"
                      f" {mean(d) if d else float('nan'):8.2f} {median(d) if d else float('nan'):8.2f} {contact:7.2f}"
                      f"  {mean(res):7.3f} {min(res):7.3f}  {float(br[-1]['calf_size']):7.3f}"
                      f"  {mean(mom) if mom else float('nan'):7.3f}  {milk:9.1f}  {dep:3.1f}  {steer}")


if __name__ == "__main__":
    main()
