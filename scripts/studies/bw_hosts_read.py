#!/usr/bin/env python3
"""Tabulate the BW-COVER census and adult life records. Times are game hours.

Usage: python3 -I scripts/studies/bw_hosts_read.py PATH/TO/bw-cover-2026-11-04/lab
"""
import argparse
import csv
from collections import Counter
from pathlib import Path
from statistics import mean

LARVAL_CAUSES = (
    "larva_eaten_seedporter", "larva_eaten_colony", "larva_eaten_browser",
    "larva_died_background", "larva_died_starved", "larva_died_host",
)
LARVAL_FLOW = ("eggs_laid_bellwing", "larva_eggs_in", "eggs_hatched_bellwing",
               *LARVAL_CAUSES, "larvae_emerged")
CROWN_STOCK = (
    "stands_vaulttree", "crowned_vaulttrees", "crowned_guarded", "mean_crown_m2",
    "larvae_vaulttree", "larva_pool", "larva_mass", "larva_crown_fullness", "larva_cover",
    "reach_larvae_in_tree", "reach_larvae_out_tree", "donors_vaulttree", "under_vaulttree",
)
KILLERS = {"lanternjaw": "lanternjaw", "seedporter": "seedporter", "chorister": "Veilhound"}
ARMS = (("tip", "s1", 20), ("tip", "s2", 20), ("main", "s1", 20), ("main", "s2", 12))


def records(path):
    with path.open(newline="") as stream:
        yield from csv.DictReader(stream)


def read_arm(root, arm, seed):
    census, vitals, life = {}, {}, {}
    census_seam = []
    for stage in ("early", "continuation"):
        path = root / stage / arm / seed
        for row in records(path / "census.csv"):
            minute = int(row["sim_min"])
            converted = {}
            for key, value in row.items():
                try:
                    converted[key] = float(value)
                except ValueError:
                    continue
            if minute in census:
                census_seam.append((census[minute], converted))
            census[minute] = converted
        for row in records(path / "vitals/vitals.csv"):
            if row["lineage"] == "bellwing":
                vitals[float(row["minute"])] = row
        for row in records(path / "vitals/life.csv"):
            if row["lineage"] != "bellwing":
                continue
            identity = row["id"]
            given = float(row["organic_given"])
            # The observed founder records carry the animal's cumulative allocation
            # across the load. Keep the last active row and cross-check overlap below.
            if identity in life and given + 1e-9 < float(life[identity]["organic_given"]):
                raise ValueError(f"allocation reset for bellwing {identity} in {arm} {seed}")
            life[identity] = row
    return census, vitals, life, census_seam


def differences(before, after, keys):
    return [after[k] - before[k] for k in keys]


def totals(row):
    return row["larvae_vine"] + row["larvae_vaulttree"] + row["larva_pool"]


def print_row(*values):
    print("| " + " | ".join("—" if x is None else f"{x:.6g}" if isinstance(x, float) else str(x)
                            for x in values) + " |")


def report(root, arm, seed, end):
    rows, vitals, life, seam = read_arm(root, arm, seed)
    rows = {minute: row for minute, row in rows.items() if minute <= end * 60}
    killer_keys = sorted(k for k in rows[0] if k.startswith("kills_") and k.endswith("_bellwing"))
    print(arm, seed)
    for old, new in seam:
        keys = (*LARVAL_FLOW, "larva_leaf_eaten", "starved_bellwing", "killed_bellwing")
        print("seam counter differences, early minus continuation",
              {k: old[k] - new[k] for k in keys if old[k] != new[k]})
        reach_keys = ("larvae_vaulttree", "reach_larvae_in_tree", "reach_larvae_out_tree", "mean_crown_m2")
        print("seam tree larvae / in / out / edible area",
              [old[k] for k in reach_keys], "→", [new[k] for k in reach_keys])
    print("h | laid/field | generic hatch | SP/colony/browser/bg/starve/host | emerged | adults | starved/killed/drowned/aged/dispersed | LJ/SP/VH/other kills | dead without giving/all dead | field residual | body residual | minimum/mean adult p50 reserve | sips | flowers BC/VT ranges | eggs per adult-hour")
    for a, b in [*zip(range(0, end, 4), range(4, end + 1, 4)), (0, end)]:
        first, last = rows[a * 60], rows[b * 60]
        laid, into_field, generic_hatch, *larval = differences(first, last, LARVAL_FLOW)
        emerged = larval.pop()
        starved, killed, drowned, dispersed = differences(
            first, last, ("starved_bellwing", "killed_bellwing", "drowned_bellwing", "dispersed_bellwing"))
        start_adults, end_adults = first["founders_bellwing"], last["founders_bellwing"]
        # Emergence makes an adult body; the life row's last size can fall below
        # the adult cutoff before a death, especially a starvation death.
        dead = [r for r in life.values() if r["died_minute"]
                and a * 60 < float(r["died_minute"]) <= b * 60]
        causes = Counter(r["cause"] for r in dead)
        never_gave = Counter(r["cause"] for r in dead if float(r["organic_given"]) == 0)
        by_killer = dict(zip(killer_keys, differences(first, last, killer_keys)))
        named = [by_killer.pop(f"kills_{k}_bellwing", 0.0) for k in KILLERS]
        adult_p50 = [float(r["fullness_p50_adult"]) for m, r in vitals.items()
                     if a * 60 < m <= b * 60 and r["fullness_p50_adult"]]
        flower_ranges = []
        for f in ("bloomcrown_in_flower", "vaulttree_in_flower"):
            samples = [r[f] for m, r in rows.items() if a * 60 < m <= b * 60]
            flower_ranges.append(f"{min(samples):g}–{max(samples):g}")
        body_minutes = sum(rows[m]["founders_bellwing"] for m in range(a * 60, b * 60))
        fmt = lambda values: "/".join(f"{n:g}" for n in values)
        print_row(f"{a}–{b}", fmt([laid, into_field]), generic_hatch, fmt(larval), emerged,
                  f"{start_adults:g}→{end_adults:g}",
                  fmt([starved, killed, drowned, causes["aged"], dispersed]),
                  fmt([named[0], named[1], named[2], sum(by_killer.values())]),
                  f"{sum(never_gave.values())}/{len(dead)}",
                  totals(first) + into_field - sum(larval) - emerged - totals(last),
                  start_adults + emerged - starved - killed - drowned - dispersed - causes["aged"] - end_adults,
                  f"{min(adult_p50):.2f}/{mean(adult_p50):.2f}",
                  last["sips_bloomcrown"] - first["sips_bloomcrown"], "/".join(flower_ranges),
                  laid * 60 / body_minutes)
        if (a, b) == (0, end):
            anonymize = lambda counts: {k.replace("chorister", "Veilhound"): n for k, n in counts.items()}
            print("life causes", anonymize(causes), "without giving", anonymize(never_gave))
    print("hour | " + " | ".join(CROWN_STOCK) + " | eggs+larvae per crowned stand | cumulative recruits")
    for h in sorted({0, 2, *range(4, end + 1, 4)}):
        row = rows[h * 60]
        print_row(h, *(row.get(k) for k in CROWN_STOCK),
                  row["larvae_vaulttree"] / row["crowned_vaulttrees"], row["recruits_vaulttree"])
    print("hour | Δleaf | ΔLS bites | crown eaten | take fullness | thin share | adult p50 | bloom sips | blooms flowering | vaulttrees flowering | starved / all field deaths")
    for a, b in zip(range(0, end, 2), range(2, end + 1, 2)):
        first, last = rows[a * 60], rows[b * 60]
        leaf, bites = differences(first, last, ("larva_leaf_eaten", "ls_foliage_bites_vaulttree"))
        taken = f = thin = None
        if "larva_eaten_crown" in last:
            taken, f, thin = differences(first, last, ("larva_eaten_crown", "larva_eaten_crown_fullness", "larva_eaten_thin"))
        larval = differences(first, last, LARVAL_CAUSES)
        print_row(f"{a}–{b}", leaf, bites, taken, f / taken if taken else None,
                  thin / taken if taken else None, float(vitals[b * 60]["fullness_p50_adult"]),
                  last["sips_bloomcrown"] - first["sips_bloomcrown"], last["bloomcrown_in_flower"],
                  last["vaulttree_in_flower"], larval[-2] / sum(larval))
    print("max census discrepancies",
          "eggs", max(abs(r["larva_eggs_in"] - r["eggs_laid_bellwing"]) for r in rows.values()),
          "reach", max(abs(r["larvae_vaulttree"] - r["reach_larvae_in_tree"] - r["reach_larvae_out_tree"]) for r in rows.values()),
          "kills", max(abs(r["killed_bellwing"] - sum(r[k] for k in killer_keys)) for r in rows.values()))
    print("h2 egg flow", rows[120]["eggs_laid_bellwing"], "eggs;",
          rows[120]["eggs_laid_bellwing"] * 60 / sum(rows[m]["founders_bellwing"] for m in range(120)),
          "eggs per body-hour")
    if arm == "tip":
        print("max predator total minus crown takes",
              max(abs(sum(r[k] for k in LARVAL_CAUSES[:3]) - r["larva_eaten_crown"]) for r in rows.values()))
        for key in ("larva_eaten_thin", "larva_died_starved"):
            print("first nonzero", key, next(m for m, r in rows.items() if r[key] > 0))
        print("per 4h eligible share and mean standing nectar")
        for a, b in zip(range(0, end, 4), range(4, end + 1, 4)):
            samples = [r for m, r in vitals.items() if a * 60 < m <= b * 60]
            eligible_share = (sum(int(r["breeding_eligible_n"]) for r in samples)
                              / sum(int(r["n_adult"]) for r in samples))
            print_row(f"{a}–{b}", eligible_share,
                      mean(rows[m]["bloom_nectar"] for m in range(a * 60 + 1, b * 60 + 1)))
    if end == 20:
        print("life offspring and organic given",
              sum(int(r["offspring"]) for r in life.values()),
              sum(float(r["organic_given"]) for r in life.values()))
    print()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("lab", type=Path)
    root = parser.parse_args().lab
    for arm, seed, end in ARMS:
        report(root, arm, seed, end)


if __name__ == "__main__":
    main()
