#!/usr/bin/env python3
"""FOOD-BOOK runs.json: what the food web actually did, read from runs that already exist.

    python3 scripts/food-book/runs.py OUT_DIR [RUN_DIR ...]

Reads each run's `census.csv`, `vitals/vitals.csv` and `vitals/life.csv` (no sims), bins them
by sim hour from the run's own start minute, and writes `OUT_DIR/runs.json`:

- per species per hour: population by age class, births, deaths by cause, intake by food,
  upkeep and motor paid, time shares, reserve fullness percentiles for young and adults,
  measured intake per body-hour, the motor effort the budget reads;
- per hour for the plants: leaf production, leaf eaten (and by whom), leaf not eaten, the
  litter and foliage stocks, gross fixation and everything consumers took;
- `budget_inputs`: each species' measured awake share and motor effort, which the budget
  example (`food_book.rs`) reads as its "typical day".

Each value is a mean over runs with its sd, min and max, for all runs and per world age.
Every column's source is named in `sources`. The pack predator's rows carry
`display: "Veilhound"`; its code id appears only as a key.
"""

import csv
import json
import math
import os
import sys
import tomllib
from collections import defaultdict

DEFAULT_RUNS = "runs/lab/1029-041712-fork-bw-starve-fix-9fbc/continuation/tip"
PARAMS = "runs/lab/1029-041712-fork-bw-starve-fix-9fbc/tip/fork/1a240.params.toml"
VH512 = "runs/lab/1029-052027-vh-512-28ec"
# Founder::ALL order: params.toml writes `[[fauna.founders]]` as an array in this order
# (the lab spec's registry_aliases.founders, ab.json).
FOUNDERS = ["littershredder", "frondgrazer", "lanternjaw", "capgnawer", "loftstrider", "ripple-snail",
            "bellwing", "seedporter", "chorister", "colony", "colonist"]
FOODS = ["litter", "cap_tissue", "carrion", "foliage", "film", "nectar", "fruit", "larva"]
DISPLAY = {"chorister": "Veilhound"}


def display(f):
    return DISPLAY.get(f, f.replace("-", " ").capitalize())


def num(x):
    if x is None or x == "":
        return None
    try:
        v = float(x)
    except ValueError:
        return None
    return v if math.isfinite(v) else None


def read_csv(path):
    with open(path, newline="") as fh:
        return list(csv.DictReader(fh))


def stats(values):
    vs = [v for v in values if v is not None]
    if not vs:
        return None
    m = sum(vs) / len(vs)
    sd = math.sqrt(sum((v - m) ** 2 for v in vs) / (len(vs) - 1)) if len(vs) > 1 else 0.0
    return {"mean": m, "sd": sd, "min": min(vs), "max": max(vs), "n": len(vs)}


def hour_of(minute, start):
    return int((minute - start) // 60.0)


def one_run(run, params):
    meta = json.load(open(os.path.join(run, "vitals", "meta.json")))
    start, end = float(meta["minute_start"]), float(meta["minute_end"])
    hours = int(math.ceil((end - start) / 60.0))
    founders = params["fauna"]["founders"]
    vit = read_csv(os.path.join(run, "vitals", "vitals.csv"))
    life = read_csv(os.path.join(run, "vitals", "life.csv"))
    census = read_csv(os.path.join(run, "census.csv"))

    sp = defaultdict(lambda: defaultdict(lambda: defaultdict(float)))
    cnt = defaultdict(lambda: defaultdict(lambda: defaultdict(float)))
    for r in vit:
        m = num(r["minute"])
        h = hour_of(m, start)
        if h < 0 or h >= hours:
            continue
        f = r["lineage"]
        a = sp[f][h]
        c = cnt[f][h]
        n = num(r["n"]) or 0.0
        c["minutes"] += 1
        for k in ["n", "n_rider", "n_pup", "n_juvenile", "n_adult", "n_larva", "wounded_n", "emergency_n", "eating_n"]:
            v = num(r[k])
            if v is not None:
                a[k] += v
        for k in ["intake_organic", "upkeep_organic", "motor_organic"]:
            a[k] += num(r[k]) or 0.0
        bs, aw = num(r["body_s"]), num(r["awake_body_s"])
        if bs:
            a["body_s"] += bs
            a["awake_body_s"] += aw or 0.0
            for k in ["moving_share", "feeding_share", "resting_share", "fleeing_share", "hunting_share", "flying_share"]:
                v = num(r[k])
                if v is not None and aw:
                    a[k + "_w"] += v * aw
        body_max = founders[f]["core"]["body_max"]
        size = num(r["size_mean"])
        if size is not None and n > 0:
            a["body_n"] += size * body_max * n  # summed organic structure x minutes
            if aw:
                a["body_awake_s"] += size * body_max * aw
        for k in ["fullness_mean", "fullness_p10", "fullness_p50", "fullness_p90",
                  "fullness_p10_pup", "fullness_p50_pup", "fullness_p10_juvenile", "fullness_p50_juvenile",
                  "fullness_p10_adult", "fullness_p50_adult", "fullness_p10_rider", "fullness_p50_rider",
                  "stomach_fill_mean", "wound_mean"]:
            v = num(r[k])
            if v is not None and n > 0:
                a[k] += v
                c[k] += 1
        for k in ["starving_n_juvenile", "starving_n_adult", "starving_n_pup", "n_fullness_juvenile", "n_fullness_adult", "n_fullness_pup"]:
            v = num(r[k])
            if v is not None:
                a[k] += v

    # Lives: births, deaths by cause, intake by food spread over each life's observed window.
    births = defaultdict(lambda: defaultdict(float))
    deaths = defaultdict(lambda: defaultdict(lambda: defaultdict(float)))
    intake = defaultdict(lambda: defaultdict(lambda: defaultdict(float)))
    for r in life:
        f = r["lineage"]
        b = num(r["born_minute"])
        if r["origin"] == "born" and b is not None and start <= b < end:
            h = hour_of(b, start)
            if 0 <= h < hours:
                births[f][h] += 1
        d = num(r["died_minute"])
        if d is not None and start <= d <= end:
            h = min(hour_of(d, start), hours - 1)
            deaths[f][h][r["cause"] or "unknown"] += 1
        lo = max(num(r["observed_minute"]) or start, start)
        hi = d if d is not None else (num(r["last_seen_minute"]) or end)
        hi = min(hi, end)
        span = hi - lo
        for food in FOODS:
            q = num(r["intake_" + food]) or 0.0
            if q <= 0:
                continue
            if span <= 0:
                h = min(max(hour_of(lo, start), 0), hours - 1)
                intake[f][h][food] += q
                continue
            for h in range(hours):
                a0, a1 = start + 60 * h, min(start + 60 * (h + 1), end)
                ov = max(0.0, min(hi, a1) - max(lo, a0))
                if ov > 0:
                    intake[f][h][food] += q * ov / span

    per_species = {}
    for f in founders:
        rows = []
        for h in range(hours):
            a, c = sp[f][h], cnt[f][h]
            mins = c["minutes"] or 0
            row = {"hour": h}
            if mins:
                for k in ["n", "n_rider", "n_pup", "n_juvenile", "n_adult", "n_larva", "wounded_n"]:
                    row[k] = a[k] / mins
            body_h = a["n"] / 60.0  # body-hours
            row["intake_raw"] = a["intake_organic"]
            row["upkeep_paid"] = a["upkeep_organic"]
            row["motor_paid"] = a["motor_organic"]
            row["mean_body"] = a["body_n"] / a["n"] if a["n"] else None
            row["intake_raw_per_body_h"] = a["intake_organic"] / body_h if body_h else None
            row["intake_raw_per_unit_body_h"] = a["intake_organic"] / (a["body_n"] / 60.0) if a["body_n"] else None
            row["upkeep_per_unit_body_h"] = a["upkeep_organic"] / (a["body_n"] / 60.0) if a["body_n"] else None
            row["motor_per_unit_body_h"] = a["motor_organic"] / (a["body_n"] / 60.0) if a["body_n"] else None
            if a["body_s"]:
                row["asleep_or_resting_bout_share"] = 1.0 - a["awake_body_s"] / a["body_s"]
                if a["awake_body_s"]:
                    for k in ["moving_share", "feeding_share", "resting_share", "fleeing_share", "hunting_share", "flying_share"]:
                        row[k + "_of_awake"] = a[k + "_w"] / a["awake_body_s"]
            for k in ["fullness_mean", "fullness_p10", "fullness_p50", "fullness_p90",
                      "fullness_p10_pup", "fullness_p50_pup", "fullness_p10_juvenile", "fullness_p50_juvenile",
                      "fullness_p10_adult", "fullness_p50_adult", "fullness_p10_rider", "fullness_p50_rider",
                      "stomach_fill_mean", "wound_mean"]:
                if c[k]:
                    row[k] = a[k] / c[k]
            for st in ["juvenile", "adult", "pup"]:
                if a["n_fullness_" + st]:
                    row["starving_share_" + st] = a["starving_n_" + st] / a["n_fullness_" + st]
            row["births"] = births[f][h]
            row["deaths"] = dict(deaths[f][h])
            row["intake_by_food_raw"] = dict(intake[f][h])
            rows.append(row)
        tot = {
            "motor": sum(sp[f][h]["motor_organic"] for h in range(hours)),
            "body_awake_s": sum(sp[f][h]["body_awake_s"] for h in range(hours)),
            "awake_s": sum(sp[f][h]["awake_body_s"] for h in range(hours)),
            "body_s": sum(sp[f][h]["body_s"] for h in range(hours)),
        }
        per_species[f] = {"rows": rows, "totals": tot}

    # Plants and the flows between layers, from the census (cumulative columns differenced).
    cen = [r for r in census if num(r["sim_min"]) is not None]
    first = cen[0]

    def at(h_end):
        target = start + 60 * h_end
        best = None
        for r in cen:
            if num(r["sim_min"]) <= target + 1e-9:
                best = r
        return best

    cum = ["leaf_produced", "leaf_eaten", "larva_leaf_eaten", "fixed_in", "consumed_organic",
           "eaten_springturf", "eaten_velvetpad", "eaten_stonecushion", "fruit_eaten_seedporter",
           "larva_eaten_seedporter_organic"]
    cum += ["carrion_eaten_" + f for f in founders]
    stocks = ["standing_foliage", "edible_foliage", "gc_foliage", "litter", "carrion", "film_organic",
              "larva_mass", "bloom_nectar", "vine_nectar"]
    acum = ["larva_eggs_in", "larvae_emerged", "larva_died_background", "larva_died_starved", "larva_eaten_seedporter"]
    for f in founders:
        acum += [f"eggs_laid_{f}", f"eggs_hatched_{f}", f"healed_{f}", f"hits_{f}", f"strikes_{f}", f"killed_{f}", f"starved_{f}"]
    plants = []
    animals = []
    prev = first
    for h in range(hours):
        cur = at(h + 1) if h + 1 < hours else cen[-1]
        row = {"hour": h, "minutes": num(cur["sim_min"]) - num(prev["sim_min"])}
        for k in cum:
            if k in cur:
                row[k] = (num(cur[k]) or 0.0) - (num(prev[k]) or 0.0)
        for k in stocks:
            if k in cur:
                row[k + "_end"] = num(cur[k])
                row[k + "_change"] = (num(cur[k]) or 0.0) - (num(prev[k]) or 0.0)
        row["leaf_not_eaten"] = row["leaf_produced"] - row["leaf_eaten"]
        row["leaf_lost_est"] = row["leaf_produced"] - row["leaf_eaten"] - row["standing_foliage_change"]
        row["eaten_share_of_leaf"] = row["leaf_eaten"] / row["leaf_produced"] if row["leaf_produced"] else None
        row["consumed_share_of_fixed"] = row["consumed_organic"] / row["fixed_in"] if row["fixed_in"] else None
        row["foliage_eaten_by"] = {f: per_species[f]["rows"][h]["intake_by_food_raw"].get("foliage", 0.0) for f in founders}
        row["foliage_eaten_by"]["bellwing_larvae"] = row.get("larva_leaf_eaten", 0.0)
        plants.append(row)
        arow = {"hour": h}
        for k in acum:
            if k in cur:
                arow[k] = (num(cur[k]) or 0.0) - (num(prev[k]) or 0.0)
        for f in founders:
            if f"wounded_{f}" in cur:
                arow[f"wounded_{f}_end"] = num(cur[f"wounded_{f}"])
        animals.append(arow)
        prev = cur
    return {"start": start, "end": end, "seed": meta.get("seed"), "species": per_species, "plants": plants, "census_animals": animals}


def flatten(d, prefix=""):
    out = {}
    for k, v in d.items():
        key = f"{prefix}{k}"
        if isinstance(v, dict):
            out.update(flatten(v, key + "."))
        elif isinstance(v, (int, float)) and not isinstance(v, bool):
            out[key] = v
    return out


def aggregate(runs, hours, founders):
    species = {}
    for f in founders:
        rows = []
        for h in range(hours):
            flats = [flatten(r["species"][f]["rows"][h]) for r in runs if h < len(r["species"][f]["rows"])]
            keys = sorted(set().union(*flats)) if flats else []
            row = {"hour": h}
            for k in keys:
                if k == "hour":
                    continue
                # A missing count (no death of that cause, no intake of that food) is 0.
                zero = k.startswith(("deaths.", "intake_by_food_raw.")) or k == "births"
                row[k] = stats([fl.get(k, 0.0 if zero else None) for fl in flats])
            rows.append(row)
        species[f] = {"display": display(f), "rows": rows}
    plants = []
    for h in range(hours):
        flats = [flatten(r["plants"][h]) for r in runs if h < len(r["plants"])]
        keys = sorted(set().union(*flats)) if flats else []
        plants.append({"hour": h, **{k: stats([fl.get(k) for fl in flats]) for k in keys if k != "hour"}})
    animals = []
    for h in range(hours):
        flats = [flatten(r["census_animals"][h]) for r in runs if h < len(r["census_animals"])]
        keys = sorted(set().union(*flats)) if flats else []
        animals.append({"hour": h, **{k: stats([fl.get(k) for fl in flats]) for k in keys if k != "hour"}})
    return {"species": species, "plants": plants, "census_animals": animals}


SOURCES = {
    "n, n_rider, n_pup, n_juvenile, n_adult, n_larva, wounded_n": "vitals/vitals.csv, same-named columns, mean over the hour's minute rows (n_larva: bellwing larvae in the field).",
    "births": "vitals/life.csv: lives with origin=born whose born_minute falls in the hour.",
    "deaths.<cause>": "vitals/life.csv: died_minute in the hour, by the `cause` column (killed_by_<lineage>, aged, drowned, starved, groomed, ...).",
    "intake_by_food_raw.<food>": "vitals/life.csv intake_<food> (raw organic swallowed over each life's observed window), spread evenly over that window and summed per hour. APPROXIMATE in time: a life's meals are not time-stamped.",
    "intake_raw, upkeep_paid, motor_paid": "vitals/vitals.csv intake_organic (swallowed, raw), upkeep_organic, motor_organic (the fauna ledger), summed over the hour; organic units.",
    "mean_body": "vitals/vitals.csv size_mean x the lineage's core.body_max (params.toml), weighted by n.",
    "intake_raw_per_unit_body_h, upkeep_per_unit_body_h, motor_per_unit_body_h": "the hour's sums over sum(n x mean body) x 1/60 h: organic units per unit of body per hour.",
    "asleep_or_resting_bout_share": "1 - awake_body_s / body_s (vitals.csv; awake = not asleep and not in a rest bout).",
    "<activity>_share_of_awake": "vitals.csv moving/feeding/resting/fleeing/hunting/flying_share, weighted by awake_body_s.",
    "fullness_*": "vitals.csv fullness percentiles (reserve / reserve cap, 0..1), by stage, mean over minutes with bodies of that stage.",
    "starving_share_<stage>": "vitals.csv starving_n_<stage> / n_fullness_<stage> (starving = fullness under 0.05, meta.json starving_fullness).",
    "plants.leaf_produced, leaf_eaten": "census.csv leaf_produced / leaf_eaten (flora ledger foliage_built / foliage_taken, photosynthetic species), differenced over the hour.",
    "plants.leaf_lost_est": "DERIVED: leaf_produced - leaf_eaten - change in standing_foliage. Leaf that left the plants other than by eating (litterfall, senescence, stand deaths). standing_foliage counts every stand (glowcap included) and the ground cover, so this is approximate.",
    "plants.fixed_in, consumed_organic": "census.csv fixed_in (all organic matter fixed from light) and consumed_organic (everything consumers took from the plant layer: foliage, wood, litter, caps, film, nectar, fruit), differenced.",
    "plants.<stock>_end, <stock>_change": "census.csv stocks at the hour's end and their change: standing_foliage, edible_foliage, gc_foliage, litter, carrion, film_organic, larva_mass, bloom_nectar, vine_nectar.",
    "plants.eaten_<groundcover>": "census.csv eaten_springturf/velvetpad/stonecushion, differenced.",
    "plants.carrion_eaten_<lineage>": "census.csv carrion_eaten_<lineage>, differenced.",
    "plants.foliage_eaten_by": "life.csv intake_foliage per lineage (approximate in time, see above) and census larva_leaf_eaten for the bellwing larvae.",
    "census_animals.<counter>": "census.csv cumulative animal counters differenced per hour: eggs_laid_<lineage>, eggs_hatched_<lineage>, healed_<lineage> (wound units healed), hits_<lineage> and strikes_<lineage> (by that lineage as striker), killed_<lineage>, starved_<lineage>; larva_eggs_in, larvae_emerged, larva_died_*, larva_eaten_seedporter (the bellwing larva field). wounded_<lineage>_end: bodies wounded now, at the hour's end.",
    "plants.decomposed": "NOT AVAILABLE: the census has no litterfall or decomposition column (litter decay is inside flora respired_out, which the census does not write).",
}


def data_root(repo):
    """Where `runs/` lives: this checkout, or the main checkout a worktree belongs to."""
    if os.path.isdir(os.path.join(repo, DEFAULT_RUNS)):
        return repo
    import subprocess
    common = subprocess.run(["git", "-C", repo, "rev-parse", "--git-common-dir"], capture_output=True, text=True).stdout.strip()
    return os.path.dirname(os.path.abspath(os.path.join(repo, common)))


def main():
    out = sys.argv[1]
    repo = os.path.abspath(os.path.join(os.path.dirname(__file__), "..", ".."))
    root = os.environ.get("FOOD_BOOK_DATA_ROOT") or data_root(repo)
    runs_arg = sys.argv[2:] or [os.path.join(root, DEFAULT_RUNS)]
    run_dirs = []
    for r in runs_arg:
        subs = sorted(d for d in os.listdir(r) if os.path.isfile(os.path.join(r, d, "census.csv")))
        run_dirs += [os.path.join(r, d) for d in subs] if subs else [r]
    params = tomllib.load(open(os.path.join(root, PARAMS), "rb"))
    table = params["fauna"]["founders"]
    assert len(table) == len(FOUNDERS), f"{len(table)} founders in params, {len(FOUNDERS)} named"
    params["fauna"]["founders"] = dict(zip(FOUNDERS, table))
    founders = FOUNDERS
    runs = []
    for d in run_dirs:
        r = one_run(d, params)
        r["dir"] = d
        r["age"] = int(d.rstrip("/").split("a")[-1]) if "a" in os.path.basename(d) else None
        runs.append(r)
    hours = min(len(r["plants"]) for r in runs)
    groups = {"all": runs}
    for age in sorted({r["age"] for r in runs if r["age"] is not None}):
        groups[f"age{age}"] = [r for r in runs if r["age"] == age]
    result = {
        "what": "FOOD-BOOK: per species per sim hour and per plant flow per hour, from existing runs. Each number is {mean, sd, min, max, n} over runs.",
        "runs": [{"dir": r["dir"], "seed": r["seed"], "world_age_min": r["age"], "minute_start": r["start"], "minute_end": r["end"]} for r in runs],
        "hours": [{"hour": h, "minutes_from_start": [60 * h, 60 * (h + 1)]} for h in range(hours)],
        "units": "organic units (org-units) unless named; hours are sim (real) hours from each run's start; a game day is 2 h.",
        "sources": SOURCES,
        "groups": {g: aggregate(rs, hours, founders) for g, rs in groups.items()},
    }
    vh = os.path.join(root, VH512)
    result["vh512"] = ("present: not read by this version" if os.path.isdir(vh)
                       else f"{VH512} did not exist when this was generated, so it is not included")
    # The budget's typical day: measured awake share and motor effort (motor paid over
    # motor_respiration_per_s x body x awake seconds), over every run and hour.
    inputs = {}
    for f in founders:
        body_s = sum(r["species"][f]["totals"]["body_s"] for r in runs)
        awake_s = sum(r["species"][f]["totals"]["awake_s"] for r in runs)
        motor = sum(r["species"][f]["totals"]["motor"] for r in runs)
        body_awake = sum(r["species"][f]["totals"]["body_awake_s"] for r in runs)
        rate = params["fauna"]["founders"][f]["motor_respiration_per_s"]
        if body_s > 0 and body_awake > 0 and rate > 0:
            inputs[f] = {"awake_share": awake_s / body_s, "motor_effort": motor / (rate * body_awake),
                         "source": "measured: awake_body_s/body_s and motor_organic/(motor_respiration_per_s x body x awake_body_s), vitals.csv, all runs"}
        else:
            inputs[f] = {"awake_share": 0.5, "motor_effort": 0.5,
                         "source": "fallback (no bodies observed): awake 0.5, effort 0.5 (the webmodel's unfitted motor effort)"}
        inputs[f]["display"] = display(f)
    result["budget_inputs"] = inputs
    os.makedirs(out, exist_ok=True)
    with open(os.path.join(out, "runs.json"), "w") as fh:
        json.dump(result, fh, indent=1)
    print(f"wrote {os.path.join(out, 'runs.json')}: {len(runs)} runs, {hours} hours, {len(founders)} species")


if __name__ == "__main__":
    main()
