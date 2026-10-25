#!/usr/bin/env python3
"""One-binary deadband pair, using ab.py's config guards and placed stage launcher.

R2 precedent: lab jobs 1019-113550-sleep-ab-wide-11f0 and
1019-131336-r2-cost-wide-db4-4def; water_sleep_pair's sleep toggle is deliberately
not used here. Both arms retain the shipped sleep and pipe settings.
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
    times = {}
    for line in (root / "err.log").read_text().splitlines():
        if line.startswith("phases: "):
            fields = dict(token.split("=", 1) for token in line.split()[1:])
            times[int(fields["min"])] = float(fields["water"])
    data = rows(root / "census.csv")
    for row in data:
        minute = int(row["sim_min"])
        row["water_ms"] = times.get(minute, "")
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
            observations, timings, causes = {}, [], Counter()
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
            per_seed.append(item)
            for key in first:
                if key.startswith(("stands_", "founders_")):
                    populations.append(dict(arm=arm, seed=seed, lineage=key, start=int(first[key]),
                                            end=int(last[key]), minimum=min(int(r[key]) for r in ordered)))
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
                          for key in ("water_ms_per_tick", "total_water_drift_m3", "lake_area_drift_m2")
                          if any(r[key] is not None for r in selected)}
    paired = []
    for seed in range(1, 9):
        pair = {r["arm"]: r for r in per_seed if r["seed"] == seed}
        if set(pair) == {"base", "tip"}:
            base, tip = pair["base"], pair["tip"]
            paired.append(dict(seed=seed, end_minute=min(base["end_minute"], tip["end_minute"]),
                               **{key + "_tip_minus_base": tip[key] - base[key]
                                  for key in ("water_ms_per_tick", "total_water_drift_m3",
                                              "lake_area_drift_m2", "fauna_deaths")
                                  if base[key] is not None and tip[key] is not None}))
    write_csv(out / "paired.csv", paired)
    report = dict(arms=aggregate, per_seed=per_seed, paired=paired, extinction_stops=stops,
                  timing="mean of minute phase water ms/tick; excludes first measured minute of each process",
                  readiness="review paired drift, ledgers, populations and deaths before merging")
    ab.atomic(out / "summary.json", json.dumps(report, indent=2) + "\n")


def run(args):
    out, tree, binary = args.out.resolve(), args.tree.resolve(), args.binary.resolve()
    out.mkdir(parents=True, exist_ok=True)
    if (out / "ab.json").exists():
        raise ValueError("refusing to overwrite an existing study")
    source_path = "config/desktop/terrarium-wide.toml"
    source = ab.git(tree, "show", f"{args.commit}:{source_path}").decode()
    arms = {}
    for name, deadband in (("base", "1e-6"), ("tip", "1e-4")):
        root = out / name
        root.mkdir()
        config = root / "config.toml"
        config.write_text(source.replace("[world]\n", f"[world]\nfree_flow_deadband = {deadband}\n", 1))
        arms[name] = dict(tree=str(tree), commit=args.commit, binary=str(binary), dirty=False,
                          binary_sha256=ab.sha256(binary), config=str(config),
                          config_path=str(tree / source_path), config_sha256=ab.sha256(config),
                          config_origin=f"git:{args.commit}:{source_path} + world.free_flow_deadband={deadband}",
                          commands=[])
    wrapper = tree / "scripts/run-study.py"
    groups = ab.topology(wrapper)
    if args.threads > min(map(len, groups)):
        raise ValueError("pool does not fit its assigned L3 group")
    manifest = dict(arms=arms, seeds=list(range(1, 9)), expect=["world.free_flow_deadband"],
                    expect_metric=["water_ms"], args=vars(args), stages={})
    manifest["diff"] = ab.preflight(out, arms, manifest["expect"], wrapper)
    if manifest["diff"] != {"tip": {"world.free_flow_deadband": [1e-6, 1e-4]}}:
        raise ValueError(f"unexpected resolved config diff: {manifest['diff']}")
    ab.save_manifest(out, manifest)
    if args.preflight_only:
        return
    active, starts, initial, stages, stops = list(range(1, 9)), None, {}, [], {}
    try:
        # Every pair finishes the 20-minute smoke before any pair continues. Subsequent
        # ten-minute segments permit seed-local extinction stops without a polling loop.
        previous = 0
        for end in [20, *range(30, 121, 10)]:
            if not active:
                break
            name = "early" if previous == 0 else f"m{end:06d}"
            stage = out / name
            stage.mkdir()
            stages.append(name)
            for arm in arms.values():
                ab.unchanged(arm)
            manifest["seeds"] = active
            jobs = ab.jobs_for(stage, arms, active, args, wrapper, (end - previous) / 60, starts)
            for job in jobs:
                job["command"] = ["keep=1" if a == "keep=3" else a for a in job["command"]]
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
            if end == 20:
                with (out / "smoke.txt").open("w") as log:
                    import contextlib
                    with contextlib.redirect_stdout(log):
                        different = ab.early_read(out, stage, list(arms), active, ["water_ms"], 20)
                        for arm in arms:
                            samples = [float(r["water_ms"]) for seed in active
                                       for r in rows(stage / arm / f"s{seed}/census.csv")
                                       if int(r["sim_min"]) > 1 and r["water_ms"]]
                            if not samples or not all(math.isfinite(x) and x > 0 for x in samples):
                                raise ValueError(f"invalid water timing in {arm}")
                            print(f"{arm}: minutes 2-20 water ms/tick mean={statistics.mean(samples):.6f}")
                if not different:
                    raise ValueError("20-minute smoke: identical water timings")
            active = [s for s in active if str(s) not in stops]
            previous = end
        manifest["seeds"] = list(range(1, 9))
        manifest["extinction_stops"] = stops
        ab.save_manifest(out, manifest)
        ab.atomic(out / "DONE", "ok: paired study and reader finished; see summary.json and extinction_stops\n")
    except Exception as error:
        summarize(out, stages, stops)
        ab.atomic(out / "DONE", f"aborted: {error}\n")
        raise


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("out", type=Path)
    parser.add_argument("--tree", type=Path, required=True)
    parser.add_argument("--commit", required=True)
    parser.add_argument("--binary", type=Path, required=True)
    parser.add_argument("--threads", type=int, default=2)
    parser.add_argument("--parallel", type=int, default=8)
    parser.add_argument("--preflight-only", action="store_true")
    args = parser.parse_args()
    args.slot_base, args.segment_min = 0, 10
    try:
        run(args)
    except Exception as error:
        print(f"sleep deadband: {error}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
