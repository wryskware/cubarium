#!/usr/bin/env python3
"""FOOD-BOOK yardsticks.json: real-animal comparisons as ratios, beside the sim's own.

    python3 scripts/food-book/yardsticks.py DATA_DIR

The sim's time and units are its own, so every comparison is a dimensionless ratio. The
real-animal side is written here by hand: each entry says how sure it is (`approx`), its
source (a named rule or a review), and whether it was checked against that source in this
package (`checked: false` means general knowledge, recalled and not re-read). The sim side
is computed from budget.json and runs.json in DATA_DIR. Focus species: bellwing, capgnawer,
the Veilhound.
"""

import json
import os
import sys

FOCUS = ["bellwing", "capgnawer", "chorister"]


def load(d, name):
    with open(os.path.join(d, name)) as fh:
        return json.load(fh)


def adult(sp):
    return next(z for z in sp["sizes"] if z["label"] == "adult")


def best(z):
    return max(z["foods"].items(), key=lambda kv: kv[1]["reserve_gain_max"]["per_s"] or -1e300)


def mean_over_hours(rows, key):
    vs = [r[key] for r in rows if r.get(key) is not None]
    return sum(vs) / len(vs) if vs else None


def main():
    d = sys.argv[1]
    budget = load(d, "budget.json")
    runs = load(d, "runs.json")
    by = {s["species"]: s for s in budget["species"]}
    mvb = runs["measured_vs_budget"]["groups"]["all"]
    plants = runs["groups"]["all"]["plants"]

    def sim_for(fn):
        out = {}
        for f in FOCUS:
            try:
                out[f] = fn(by[f], mvb[f]["rows"])
            except (KeyError, TypeError, ZeroDivisionError, StopIteration):
                out[f] = None
        return out

    consumed = [p["consumed_share_of_fixed"]["mean"] for p in plants if p.get("consumed_share_of_fixed")]
    leaf = [p["eaten_share_of_leaf"]["mean"] for p in plants if p.get("eaten_share_of_leaf")]
    entries = [
        {
            "name": "sustained intake / resting metabolism (sustained metabolic scope)",
            "real": {"typical": [1.5, 5.0], "ceiling": 7.0},
            "real_note": "Sustained energy budgets of free-living and lab animals and of humans run at about 1.5-5 x basal metabolic rate, rarely above ~5; lactating mice reach ~7, the highest known sustained scope. Field metabolic rate is typically ~2-4 x BMR.",
            "source": "Peterson, Nagy & Diamond 1990, PNAS 87:2324 (sustained metabolic scope); Hammond & Diamond 1997, Nature 386:457 (maximal sustained energy budgets); Nagy 1987/2005 (field metabolic rates)",
            "approx": True, "checked": False,
            "sim_ceiling_adult": sim_for(lambda s, r: {k: v["headroom_rest"] for k, v in adult(s)["foods"].items()}),
            "sim_ceiling_birth": sim_for(lambda s, r: {k: v["headroom_rest"] for k, v in s["sizes"][0]["foods"].items()}),
            "sim_measured": sim_for(lambda s, r: mean_over_hours(r, "measured_headroom")),
            "sim_note": "sim_ceiling: the gut at a full stomach (laws::gut_ceiling_per_s) over awake upkeep, budget.json headroom_rest. sim_measured: measured raw intake x the mix's yield over measured upkeep + motor (runs.json measured_vs_budget), i.e. against field costs, not resting.",
        },
        {
            "name": "measured intake / the gut's full-stomach maximum",
            "real": None,
            "real_note": "No direct real-animal yardstick: wild animals feed below their digestive ceiling most of the time and approach it only under cold, lactation or migration fattening (Hammond & Diamond 1997).",
            "source": "Hammond & Diamond 1997, Nature 386:457",
            "approx": True, "checked": False,
            "sim_measured": sim_for(lambda s, r: mean_over_hours(r, "measured_over_max")),
        },
        {
            "name": "fat (energy reserve) as a share of total body mass",
            "real": {"lean_wild_mammal": [0.05, 0.15], "pre_hibernation_or_migration": [0.3, 0.5]},
            "real_note": "Wild small and mid-size mammals carry roughly 5-15 % of body mass as fat outside fattening seasons; hibernators and long-distance migrant birds reach 30-50 % (fat loads up to about the lean mass in extreme migrants).",
            "source": "general knowledge (Pond 1978, Annu Rev Ecol Syst 9:519, fat storage in mammals; Blem 1990, bird lipid reserves)",
            "approx": True, "checked": False,
            "sim": sim_for(lambda s, r: (s["inputs"]["reserve_cap"]["value"]) / (1 + s["inputs"]["reserve_cap"]["value"] + s["inputs"]["fuel_cap"]["value"])),
            "sim_with_fuel": sim_for(lambda s, r: (s["inputs"]["reserve_cap"]["value"] + s["inputs"]["fuel_cap"]["value"]) / (1 + s["inputs"]["reserve_cap"]["value"] + s["inputs"]["fuel_cap"]["value"])),
            "sim_note": "A full reserve (reserve_cap x body) over body + reserve + fuel; with_fuel adds the mineral-free fuel (fuel_cap x body).",
        },
        {
            "name": "how long an animal lasts without food, in its own days",
            "real": {"small_bird_days": [1, 2], "small_rodent_days": [2, 5], "wolf_sized_carnivore_days": [10, 20]},
            "real_note": "Fasting endurance grows with body size (about mass^0.44): a small passerine survives a day or two, a mouse a few days, a wolf-sized carnivore weeks.",
            "source": "Lindstedt & Boyce 1985, Am Nat 125:873 (seasonality, fasting endurance and body size); wolf figure general knowledge",
            "approx": True, "checked": False,
            "sim_game_days_full_reserve_typical": sim_for(lambda s, r: adult(s)["full_reserve_hours"]["typical"] * 3600 / budget["game_day_s"]),
            "sim_game_days_reserve_plus_structure": sim_for(lambda s, r: (adult(s)["full_reserve_hours"]["typical"] + adult(s)["full_reserve_hours"]["fuel_typical"] + adult(s)["full_reserve_hours"]["structure_to_body_min_typical"]) * 3600 / budget["game_day_s"]),
            "sim_note": "Adult, at the measured typical day's upkeep and motor (budget.json full_reserve_hours), in 2-h game days.",
        },
        {
            "name": "share of plant production eaten by herbivores (terrestrial ecosystems)",
            "real": {"median": 0.1, "forests": [0.02, 0.1], "productive_grasslands": [0.3, 0.6]},
            "real_note": "Terrestrial herbivores remove a median ~10 % of net primary production; most (~90 %) goes to detritus. Forests lie at a few per cent, productive grazed grasslands (Serengeti) reach 30-60 %.",
            "source": "Cyr & Pace 1993, Nature 361:148; Cebrian 1999, Am Nat 154:449; McNaughton 1985 (Serengeti)",
            "approx": True, "checked": False,
            "sim_consumed_over_fixed": sum(consumed) / len(consumed) if consumed else None,
            "sim_leaf_eaten_over_leaf_grown": sum(leaf) / len(leaf) if leaf else None,
            "sim_note": "runs.json plants: consumed_organic / fixed_in (everything consumers took over all fixation) and leaf_eaten / leaf_produced, hourly means over the 8 runs.",
        },
        {
            "name": "metabolic cost of healing an injury / resting metabolism",
            "real": {"raise_over_resting": [0.1, 0.5], "severe_burns": [0.4, 1.0]},
            "real_note": "Injury and wound repair raise resting energy expenditure by roughly 10-50 % for days to weeks (severe burns 40-100 %); the repair consumes a few per cent of body protein, not a body's worth.",
            "source": "Long et al. 1979, JPEN 3:452 (metabolic response to injury); general clinical knowledge",
            "approx": True, "checked": False,
            "sim_full_speed_over_awake_upkeep": sim_for(lambda s, r: adult(s)["healing"]["cost_at_full_speed"]["per_s"] / adult(s)["upkeep_awake"]["per_s"]),
            "sim_cost_of_half_wound_share_of_body": sim_for(lambda s, r: 0.5 * adult(s)["healing"]["cost_per_wound"] / adult(s)["body"]),
            "sim_note": "budget.json healing: heal_cost x body per unit of wound at wound_heal_per_s (step/maintenance.rs:1346-1349).",
        },
        {
            "name": "lactation or provisioning cost / the mother's sustained surplus",
            "real": {"peak_lactation_intake_over_nonbreeding": [2.0, 4.0]},
            "real_note": "Mammals pay for peak lactation by eating 2-4 x their non-breeding intake (mice up to ~4-5 x), so milk is funded by extra intake within the sustained scope, not by draining the mother.",
            "source": "Hammond & Diamond 1997, Nature 386:457; Speakman & Krol 2010 (heat dissipation limit), general knowledge",
            "approx": True, "checked": False,
            "sim_nursing_over_adult_best_reserve_gain": {f: adult(by[f])["shares_of_reserve_gain"]["nursing"] for f in ["seedporter", "loftstrider"]},
            "sim_provisioning_over_adult_best_reserve_gain": {"chorister": adult(by["chorister"])["shares_of_reserve_gain"]["provisioning"]},
            "sim_note": "budget.json shares_of_reserve_gain: the transfer rate the knob sets (nurse_rate_per_s or provision_rate_per_s x body) over the adult's best reserve gain at a full stomach. Above 1, the rate is never the limit; the reserve floor is.",
        },
        {
            "name": "assimilation efficiency by diet",
            "real": {"foliage": [0.3, 0.6], "carrion_meat": [0.8, 0.9], "nectar_sugar": [0.95, 0.99], "fungus": [0.5, 0.8]},
            "real_note": "Herbivores on leaves assimilate ~30-60 %, carnivores ~80-90 % of meat, nectarivores ~95-99 % of sugars.",
            "source": "general knowledge (Humphreys 1979, J Anim Ecol 48:427 production efficiencies; Karasov & Martinez del Rio 2007, Physiological Ecology)",
            "approx": True, "checked": False,
            "sim_yield": sim_for(lambda s, r: {k[len("yield_by_food."):]: v["value"] for k, v in s["inputs"].items() if k.startswith("yield_by_food.") and k[len("yield_by_food."):] in s["inputs"]["diet"]["value"]}),
            "sim_reserve_share_of_absorbed_adult": sim_for(lambda s, r: {k: (v["to_reserve"]["per_s"] / v["assimilate_max"]["per_s"]) if v["assimilate_max"]["per_s"] else None for k, v in adult(s)["foods"].items()}),
            "sim_note": "yield_by_food is the share absorbed; of that, only the mineral-funded share can become reserve (laws::digest N-POOL), the rest is fuel for running costs or heat.",
        },
        {
            "name": "time to adult size / lifespan",
            "real": {"small_mammal": [0.05, 0.15], "wolf": [0.1, 0.2]},
            "real_note": "Small mammals reach adult mass in ~2-3 months of a 1-2 year wild life; wolves in ~1 year of 5-8.",
            "source": "general knowledge",
            "approx": True, "checked": False,
            "sim_full_stomach_to_birth_body_over_median_life": sim_for(lambda s, r: s["growth"]["gut_limited"]["hours_to_birth_body"] / s["lifespan"]["median_h"]),
            "sim_full_stomach_to_adult_over_median_life": sim_for(lambda s, r: s["growth"]["gut_limited"]["hours_to_adult"] / s["lifespan"]["median_h"]),
            "sim_note": "budget.json growth.gut_limited (stomach always full, typical-day costs) over lifespan.median_h. The bellwing has no free-living growth (larva field).",
        },
    ]
    doc = {
        "what": "Real-animal yardsticks as dimensionless ratios beside the sim's. real: ranges from the named source; approx: every one is approximate; checked: false = general knowledge, not re-read in this package.",
        "focus": {f: by[f]["display"] for f in FOCUS},
        "entries": entries,
    }
    with open(os.path.join(d, "yardsticks.json"), "w") as fh:
        json.dump(doc, fh, indent=1)
    print(f"wrote {os.path.join(d, 'yardsticks.json')}: {len(entries)} yardsticks")


if __name__ == "__main__":
    main()
