#!/usr/bin/env python3
"""One-binary sleeping-water A/B: wide eight pairs and available m90 torus starts.

Uses ab.py's resolved-config guards, stage launcher and early-read tripwire.
Defaults stay unchanged. Ecology rule: identify an unbalanced stock's missing or
unresponsive role before tuning rates; construct the conditions that make a
behaviour pay, never reward movement or the behaviour itself.
"""
import argparse
from collections import Counter
import csv
import json
import math
from pathlib import Path
import shutil
import statistics
import subprocess
import sys

import ab
from batch import labd_quota


def rows(path):
    with path.open(newline="") as stream:
        return list(csv.DictReader(stream))


def write_csv(path, data):
    if not data:
        return
    with path.open("w", newline="") as stream:
        writer = csv.DictWriter(stream, fieldnames=list(data[0]))
        writer.writeheader()
        writer.writerows(data)


def enrich(root):
    """Join the existing per-minute water-phase timings to the census for early_read."""
    times, bio = {}, {}
    for line in (root / "err.log").read_text().splitlines():
        if line.startswith("phases: "):
            fields = dict(token.split("=", 1) for token in line.split()[1:])
            times[int(fields["min"])] = float(fields["water"])
            bio[int(fields["min"])] = float(fields.get("flora", 0)) + float(fields.get("fauna", 0))
    data = rows(root / "census.csv")
    for row in data:
        minute = int(row["sim_min"])
        row["water_ms"] = times.get(minute, "")
        row["bio_ms"] = bio.get(minute, "")
    write_csv(root / "census.csv", data)
    return data


def extinct(initial, final):
    """Only founded fauna count; a clutch or gestating body keeps a lineage alive."""
    return [key.removeprefix("founders_") for key, value in initial.items()
            if key.startswith("founders_") and float(value) > 0
            and sum(float(final[prefix + key.removeprefix("founders_")])
                    for prefix in ("founders_", "eggs_", "gestating_")) == 0]


def summarize(out, stages, stops):
    per_seed, populations, deaths = [], [], []
    for arm in ("base", "tip"):
        for seed in range(1, 9):
            observations, timings, tick_times, causes = {}, [], [], Counter()
            for stage in stages:
                root = out / stage / arm / f"s{seed}"
                if not (root / "census.csv").is_file():
                    continue
                data = rows(root / "census.csv")
                if not data:
                    continue
                start = int(data[0]["sim_min"])
                for row in data:
                    observations[int(row["sim_min"])] = row
                    # The first measured minute includes process startup/founding/loading.
                    if int(row["sim_min"]) > start + 1 and row.get("water_ms"):
                        timings.append(float(row["water_ms"]))
                        if row.get("tick_ms"):
                            tick_times.append(float(row["tick_ms"]))
                life = root / "vitals/life.csv"
                if life.is_file():
                    for row in rows(life):
                        died = row.get("died_minute")
                        if died and start < float(died) <= int(data[-1]["sim_min"]):
                            causes[row["lineage"], row["cause"]] += 1
            if not observations:
                continue
            ordered = [observations[k] for k in sorted(observations)]
            first, last = ordered[0], ordered[-1]
            item = dict(arm=arm, seed=seed, end_minute=int(last["sim_min"]),
                        water_ms_per_tick=statistics.mean(timings) if timings else None,
                        tick_ms_per_tick=statistics.mean(tick_times) if tick_times else None,
                        total_water_m3_start=float(first["total_water_m3"]),
                        total_water_m3_end=float(last["total_water_m3"]),
                        total_water_drift_m3=float(last["total_water_m3"]) - float(first["total_water_m3"]),
                        lake_area_m2_start=float(first["lake_m2"]),
                        lake_area_m2_end=float(last["lake_m2"]),
                        lake_area_drift_m2=float(last["lake_m2"]) - float(first["lake_m2"]),
                        water_ledger_error_max_abs_m3=max(abs(float(r["water_ledger_error_m3"])) for r in ordered),
                        total_ledger_error_max_abs_m3=max(abs(float(r["residual"])) for r in ordered),
                        fauna_deaths=int(last["fauna_deaths"]) - int(first["fauna_deaths"]),
                        stop_reason=stops.get(str(seed), ""))
            # Keep start/end/range and drift for every water stock and each closure,
            # alongside the complete per-minute census and full ledger JSON.
            for key in ("lake_level_v", "lake_m3", "table_head_m", "stored", "atmosphere",
                        "free_m3", "pore_m3", "aquifer_m3", "water_expected_m3",
                        "water_sky_error_m3", "water_cloud_error_m3", "water_core_error_m3",
                        "water_cloud_m3", "water_core_m3"):
                if key not in first:
                    continue
                values = [float(r[key]) for r in ordered]
                item.update({key + "_start": values[0], key + "_end": values[-1],
                             key + "_min": min(values), key + "_max": max(values),
                             key + "_drift": values[-1] - values[0]})
            if any(isinstance(v, float) and not math.isfinite(v) for v in item.values()):
                raise ValueError(f"nonfinite diagnostic: {arm}/s{seed}")
            per_seed.append(item)
            for key in first:
                if key.startswith(("stands_", "animals_", "founders_", "eggs_", "gestating_", "gc_")):
                    populations.append(dict(arm=arm, seed=seed, lineage=key, start=float(first[key]),
                                            end=float(last[key]), minimum=min(float(r[key]) for r in ordered)))
            for (lineage, cause), count in sorted(causes.items()):
                deaths.append(dict(arm=arm, seed=seed, lineage=lineage, cause=cause, deaths=count))
    write_csv(out / "per-seed.csv", per_seed)
    write_csv(out / "populations.csv", populations)
    # An explicit empty table still means the reader ran and observed zero deaths.
    if not deaths:
        (out / "deaths-by-cause.csv").write_text("arm,seed,lineage,cause,deaths\n")
    else:
        write_csv(out / "deaths-by-cause.csv", deaths)
    aggregate = {}
    for arm in ("base", "tip"):
        selected = [r for r in per_seed if r["arm"] == arm]
        aggregate[arm] = {key: statistics.mean(r[key] for r in selected if r[key] is not None)
                          for key in ("water_ms_per_tick", "tick_ms_per_tick", "total_water_drift_m3", "lake_area_drift_m2", "fauna_deaths")
                          if any(r[key] is not None for r in selected)}
    paired = []
    for seed in range(1, 9):
        pair = {r["arm"]: r for r in per_seed if r["seed"] == seed}
        if set(pair) == {"base", "tip"}:
            base, tip = pair["base"], pair["tip"]
            paired.append(dict(seed=seed, end_minute=min(base["end_minute"], tip["end_minute"]),
                               **{key + "_tip_minus_base": tip[key] - base[key]
                                  for key in sorted(base.keys() & tip.keys())
                                  if key not in ("seed", "end_minute")
                                  and isinstance(base[key], (int, float))
                                  if base[key] is not None and tip[key] is not None}))
    write_csv(out / "paired.csv", paired)
    mortality_pairs = [r["fauna_deaths_tip_minus_base"] for r in paired]
    mortality = dict(paired_deltas=mortality_pairs,
                     mean_delta=statistics.mean(mortality_pairs) if mortality_pairs else None,
                     standard_error=(statistics.stdev(mortality_pairs) / math.sqrt(len(mortality_pairs))
                                     if len(mortality_pairs) > 1 else None))
    if all(aggregate[a].get("fauna_deaths") is not None for a in ("base", "tip")):
        base_deaths = aggregate["base"]["fauna_deaths"]
        mortality["percent_change"] = (100 * (aggregate["tip"]["fauna_deaths"] / base_deaths - 1)
                                        if base_deaths else None)
    report = dict(mortality=mortality, arms=aggregate, per_seed=per_seed, paired=paired, extinction_stops=stops,
                  timing="mean of minute phase water ms/tick; excludes first measured minute of each process",
                  readiness="no default flip; compare paired water books, table, lakes, all populations and deaths by cause",
                  mortality_watch="old +25% was inconclusive: review paired death deltas and lineage/cause counts across seeds",
                  prediction="water -25 to -40%; late torus tick gain under 5 ms; no systematic ecology or closure drift")
    ab.atomic(out / "summary.json", json.dumps(report, indent=2) + "\n")


def run_suite(args):
    out, tree, binary = args.out.resolve(), args.tree.resolve(), args.binary.resolve()
    out.mkdir(parents=True, exist_ok=True)
    if (out / "ab.json").exists():
        raise ValueError("refusing to overwrite an existing study")
    source_path = args.config_path
    source = ab.git(tree, "show", f"{args.commit}:{source_path}").decode()
    arms = {}
    for name, deadband in (("base", "1e-6"), ("tip", "1e-4")):
        root = out / name
        root.mkdir()
        config = root / "config.toml"
        enabled = name == "tip"
        config.write_text(source.replace("[world]\n", f"[world]\nfree_flow_deadband = {deadband}\n", 1)
                          + f"\n[world.water_sleep]\nenabled = {str(enabled).lower()}\n")
        arms[name] = dict(tree=str(tree), commit=args.commit, binary=str(binary), dirty=False,
                          binary_sha256=ab.sha256(binary), config=str(config),
                          config_path=str(tree / source_path), config_sha256=ab.sha256(config),
                          config_origin=f"git:{args.commit}:{source_path} + deadband={deadband}, sleep={enabled}",
                          commands=[])
    wrapper = tree / "scripts/run-study.py"
    groups = ab.topology(wrapper)
    if args.threads > min(map(len, groups)):
        raise ValueError("pool does not fit its assigned L3 group")
    manifest = dict(arms=arms, seeds=args.seeds, expect=["world.free_flow_deadband", "world.water_sleep.enabled"],
                    expect_metric=["water_ms"], args=vars(args), stages={})
    manifest["diff"] = ab.preflight(out, arms, manifest["expect"], wrapper)
    expected = {"tip": {"world.free_flow_deadband": [1e-6, 1e-4], "world.water_sleep.enabled": [False, True]}}
    if manifest["diff"] != expected:
        raise ValueError(f"unexpected resolved config diff: {manifest['diff']}")
    ab.save_manifest(out, manifest)
    starts = None
    if args.starts:
        starts = {(arm, seed): args.starts[seed] for seed in args.seeds for arm in arms}
        manifest["saved_starts"] = {str(seed): {f.name: ab.sha256(f) for f in path.iterdir() if f.is_file()}
                                    for seed, path in args.starts.items()}
        loaded_values = {}
        for seed in args.seeds:
            for arm in arms:
                target = out / arm / f"loaded-s{seed}.toml"
                command = ab.prefix(wrapper, 0) + [str(binary), "0", f"load={args.starts[seed]}",
                          *water_overrides(arm), f"params={target}", "threads=1", "water_every=1"]
                values = ab.parameter_probe(command, target, out / arm / f"loaded-s{seed}.log")
                loaded_values[arm] = ab.resolved_values(values, arms[arm])
            diff = {k: [loaded_values["base"][k], loaded_values["tip"][k]] for k in loaded_values["base"]
                    if loaded_values["base"][k] != loaded_values["tip"][k]}
            if {"tip": diff} != expected:
                raise ValueError(f"saved-start parameter mismatch: {diff}")
        ab.save_manifest(out, manifest)
    if args.preflight_only:
        return
    active, initial, stages, stops = args.seeds.copy(), {}, [], {}
    try:
        # Every pair finishes the 20-minute smoke before any pair continues. Subsequent
        # ten-minute segments permit seed-local extinction stops without a polling loop.
        previous = args.minute0
        for end in [previous + 20, *range(previous + 30, previous + 121, 10)]:
            if not active:
                break
            name = "early" if previous == args.minute0 else f"m{end:06d}"
            stage = out / name
            stage.mkdir()
            stages.append(name)
            for arm in arms.values():
                ab.unchanged(arm)
            manifest["seeds"] = active
            jobs = ab.jobs_for(stage, arms, active, args, wrapper, (end - previous) / 60, starts)
            for job in jobs:
                job_root = stage / job["arm"] / f's{job["seed"]}'
                job["command"] = ["keep=1" if a == "keep=3" else a for a in job["command"]]
                job["command"].extend(["water_every=1", f"params={job_root / 'params.toml'}"])
                if previous == args.minute0 and args.starts:
                    job["command"].extend(water_overrides(job["arm"]))
            manifest["stages"][name] = jobs
            ab.save_manifest(out, manifest)
            ab.execute(stage, jobs, args.parallel, groups, args.threads, quota=labd_quota(groups))
            failed = []
            consumed = starts
            starts = {}
            for job in jobs:
                arm, seed = job["arm"], job["seed"]
                root = stage / arm / f"s{seed}"
                if job["state"] != "done":
                    failed.append(f"{arm}/s{seed}: {job['state']}")
                if not (root / "census.csv").exists():
                    continue
                data = enrich(root)
                if not data:
                    continue
                initial.setdefault((arm, seed), data[0])
                lost = extinct(initial[arm, seed], data[-1])
                if lost:
                    stops[str(seed)] = f"extinction at checkpoint {end}, {arm}: {', '.join(lost)}"
                checkpoint = root / "run/ckpt" / f"m{end:06d}"
                if not (checkpoint / "minute").is_file():
                    failed.append(f"missing checkpoint {checkpoint}")
                starts[arm, seed] = checkpoint
            ab.save_manifest(out, manifest)
            summarize(out, stages, stops)
            if failed:
                raise ValueError("; ".join(failed))
            # These are task-created temporary starts, already consumed by successful
            # successors. Keep their census/vitals, and only the newest world checkpoint.
            for checkpoint in (consumed or {}).values():
                if checkpoint.is_relative_to(out):
                    shutil.rmtree(checkpoint)
            if end == args.minute0 + 20:
                with (out / "smoke.txt").open("w") as log:
                    import contextlib
                    with contextlib.redirect_stdout(log):
                        different = ab.early_read(out, stage, list(arms), active, ["water_ms"], end)
                        for arm in arms:
                            samples = [float(r["water_ms"]) for seed in active
                                       for r in rows(stage / arm / f"s{seed}/census.csv")
                                       if int(r["sim_min"]) > args.minute0 + 1 and r["water_ms"]]
                            if not samples or not all(math.isfinite(x) and x > 0 for x in samples):
                                raise ValueError(f"invalid water timing in {arm}")
                            print(f"{arm}: minutes 2-20 water ms/tick mean={statistics.mean(samples):.6f}")
                if not different:
                    raise ValueError("20-minute smoke: identical water timings")
            active = [s for s in active if str(s) not in stops]
            previous = end
        manifest["seeds"] = args.seeds
        manifest["extinction_stops"] = stops
        ab.save_manifest(out, manifest)
        ab.atomic(out / "DONE", "ok: paired study and reader finished; see summary.json and extinction_stops\n")
    except Exception as error:
        summarize(out, stages, stops)
        ab.atomic(out / "DONE", f"aborted: {error}\n")
        raise


def water_overrides(arm):
    return [f"water_sleep={'on' if arm == 'tip' else 'off'}",
            f"water_deadband={'1e-4' if arm == 'tip' else '1e-6'}"]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("out", type=Path)
    parser.add_argument("--tree", type=Path, required=True)
    parser.add_argument("--commit", required=True)
    parser.add_argument("--binary", type=Path, required=True)
    parser.add_argument("--threads", type=int, default=2)
    parser.add_argument("--parallel", type=int, default=8)
    parser.add_argument("--preflight-only", action="store_true")
    parser.add_argument("--torus-start", action="append", default=[], help="SEED=minute-90 checkpoint")
    args = parser.parse_args()
    args.slot_base, args.segment_min = 0, 10
    try:
        from argparse import Namespace
        root = args.out
        suites = [("wide", "config/desktop/terrarium-wide.toml", list(range(1, 9)), {}, 0)]
        starts = {int(k): Path(v).resolve() for k, v in (s.split("=", 1) for s in args.torus_start)}
        if starts:
            if any((p / "minute").read_text().strip() != "90" for p in starts.values()):
                raise ValueError("torus inputs must be minute-90 checkpoints")
            # Load and validate the older starts before spending time on fresh worlds.
            suites.insert(0, ("torus", "config/desktop/terrarium-512.toml", sorted(starts), starts, 90))
        for name, config, seeds, starts, minute0 in suites:
            run_suite(Namespace(**(vars(args) | dict(out=root / name, config_path=config,
                                                     seeds=seeds, starts=starts, minute0=minute0))))
        ab.atomic(root / "DONE", "ok: wide and supplied torus pairs; read each summary.json before any flip\n")
    except Exception as error:
        ab.atomic(args.out / "DONE", f"aborted: {error}\n")
        print(f"sleep deadband: {error}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
