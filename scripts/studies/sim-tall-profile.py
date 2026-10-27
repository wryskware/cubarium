#!/usr/bin/env python3
"""Profile freshly founded 512-square worlds, serially on one labd L3 slot.

Run through labd with its cached tick_profile binary. Keep compact per-tick phase
samples (including the first live ticks), minute summaries and the resolved inputs.
The stacked config reproduces WorldSpec's terrain override: replace the entire
landform table, preserving the terrarium config's ecology and execution settings.
"""

import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import socket
import statistics
import subprocess
import sys
import tomllib


TICKS_PER_MINUTE = 1200


def emit(stream, row):
    stream.write(json.dumps(row, separators=(",", ":")) + "\n")
    stream.flush()


def phase_lines(row):
    phases = {p["phase"]: p["ms_per_tick"] for p in row["phases"]}
    common = f'min={row["minute"]} tick_start={row["tick_start"]} tick_end={row["tick_end"]}'
    groups = {
        "phases": {"tick_ms": row["ms_per_tick"], **{
            key: phases[phase] for key, phase in (
                ("begin", "Begin"), ("read_copy", "ReadCopy"), ("water", "WaterLeg"),
                ("exchange", "Exchange"), ("flora", "FloraStep"), ("light", "Light"),
                ("drink", "Drink"), ("grow", "Grow"), ("cover", "Cover"),
                ("fauna", "FaunaStep"), ("sense", "FaunaSense"), ("settle", "Settle"),
            )}},
        "fauna": {key.removeprefix("Fauna"): value for key, value in phases.items()
                  if key.startswith("Fauna")},
        "flora": {key: phases[key] for key in (
            "FloraStep", "Prune", "SkyCache", "Drown", "Light", "Drink", "Feed",
            "Grow", "Cover", "Decompose", "SeedBank", "Propagate", "Crowns")},
        "water": {key: value for key, value in phases.items()
                  if key not in {"WorldStep", "Settle", "Colony"}
                  and not key.startswith("Fauna")
                  and key not in {"FloraStep", "Prune", "SkyCache", "Drown", "Light",
                                  "Drink", "Feed", "Grow", "Cover", "Decompose",
                                  "SeedBank", "Propagate", "Crowns"}},
    }
    return [f"{name}: {common} " + " ".join(f"{k}={v:.3f}" for k, v in values.items())
            for name, values in groups.items()]


def affinity(pid, allowed):
    masks = {}
    for task in Path(f"/proc/{pid}/task").iterdir():
        try:
            cpus = sorted(os.sched_getaffinity(int(task.name)))
        except ProcessLookupError:
            continue
        if not set(cpus) <= allowed:
            raise RuntimeError(f"thread {task.name} escaped the assigned CPUs: {cpus}")
        masks[task.name] = cpus
    if not masks:
        raise RuntimeError("no simulation threads found for the affinity check")
    return masks


def measure(args, name, height, config, binary=None, commit=None, pad_height=None):
    dest = args.out / name
    dest.mkdir(parents=True)
    binary, commit = binary or args.binary, commit or args.commit
    command = [sys.executable, str(args.tree / "scripts/run-study.py"), "--slot", "0", "--",
               str(binary), "--config", str(config), "--size", f"512x{height}x512",
               "--seeds", "1", "--threads", "8", "--warmup", "0", "--ticks", "1",
               "--windows", str(args.minutes * TICKS_PER_MINUTE)]
    if pad_height is not None:
        command += ["--pad-height", str(pad_height)]
    allowed = set(os.sched_getaffinity(0))
    (dest / "inputs.json").write_text(json.dumps({
        "command": command, "commit": commit, "host": socket.gethostname(),
        "allowed_cpus": sorted(allowed), "slot": 0, "threads": 8,
        "binary_sha256": hashlib.sha256(binary.read_bytes()).hexdigest(),
        "config_sha256": hashlib.sha256(config.read_bytes()).hexdigest(),
        "overlap_split_env": os.environ.get("CUBARIUM_OVERLAP_SPLIT"),
    }, indent=2) + "\n")
    samples, wall_s, sums, count, start = [], 0.0, {}, 0, None
    water_contents = {}
    startup_s, opening_stalls = None, {}
    expected_tick = None
    with (dest / "err.log").open("w") as err, \
         (dest / "ticks.jsonl").open("w") as ticks, \
         (dest / "windows.jsonl").open("w") as windows, \
         (dest / "events.jsonl").open("w") as events, \
         (dest / "profiles.log").open("w") as profiles, \
         subprocess.Popen(command, cwd=args.tree, stdout=subprocess.PIPE,
                          stderr=err, text=True) as child:
        try:
            for line in child.stdout:
                row = json.loads(line)
                if row["kind"] != "window":
                    if row["kind"] == "startup":
                        startup_s = row["startup_s"]
                    if "water_contents" in row:
                        water_contents[row["kind"]] = row["water_contents"]
                    emit(events, row)
                    continue
                if row["ticks"] != 1 or (expected_tick is not None and row["tick_start"] != expected_tick):
                    raise RuntimeError("profile skipped a tick")
                expected_tick = row["tick_end"]
                if row["tick_end"] in (41, 45):
                    opening_stalls[str(row["tick_end"])] = {
                        "tick_ms": row["ms_per_tick"],
                        **{p["phase"]: p["ms_per_tick"] for p in row["phases"]
                           if p["phase"] in ("FaunaReflex", "FaunaMaintenance")},
                    }
                if count == 0:
                    start = row
                if not samples:
                    emit(events, {"kind": "affinity", "threads": affinity(child.pid, allowed),
                                  "phase_order": [p["phase"] for p in row["phases"]]})
                samples.append(row["ms_per_tick"])
                emit(ticks, {"tick": row["tick_end"], "ms": row["ms_per_tick"],
                             "nanos": [p["nanos"] for p in row["phases"]]})
                if len(samples) <= 80:
                    emit(events, row)
                wall_s += row["wall_s"]
                count += 1
                for p in row["phases"]:
                    pair = sums.setdefault(p["phase"], [0, 0])
                    pair[0] += p["nanos"]
                    pair[1] += p["calls"]
                if count != TICKS_PER_MINUTE:
                    continue
                minute = len(samples) // TICKS_PER_MINUTE
                window = {"kind": "window", "minute": minute, "ticks": count,
                          "tick_start": start["tick_start"], "tick_end": row["tick_end"],
                          "wall_s": wall_s, "ms_per_tick": wall_s * 1000 / count,
                          "roster_start": start["roster_start"], "roster_end": row["roster_end"],
                          "phases": [{**p, "nanos": sums[p["phase"]][0],
                                      "calls": sums[p["phase"]][1],
                                      "ms_per_tick": sums[p["phase"]][0] / 1e6 / count,
                                      "wall_fraction": sums[p["phase"]][0] / 1e9 / wall_s}
                                     for p in row["phases"]]}
                emit(windows, window)
                for text in phase_lines(window):
                    profiles.write(text + "\n")
                    print(name, text, flush=True)
                profiles.flush()
                # labd's minute_file reads the literal `minute=N`, not a bare number.
                (args.out / "progress").write_text(f"minute={minute + args.progress_offset}\n")
                wall_s, sums, count = 0.0, {}, 0
        except BaseException:
            child.terminate()
            raise
        code = child.wait()
    if code or len(samples) != args.minutes * TICKS_PER_MINUTE or count:
        raise RuntimeError(f"{name}: exit {code}, only {len(samples)} ticks")
    ordered = sorted(samples)
    summary = {"world": name, "ticks": len(samples), "ms_per_tick": statistics.mean(samples),
               "p50_ms": statistics.median(samples), "p95_ms": ordered[int(len(samples) * .95)],
               "p99_ms": ordered[int(len(samples) * .99)], "max_ms": max(samples),
               "water_contents": water_contents, "startup_s": startup_s,
               "opening_stalls": opening_stalls}
    (dest / "summary.json").write_text(json.dumps(summary, indent=2) + "\n")
    return summary


def paired_summary(args, names):
    windows = {name: [json.loads(line) for line in
                     (args.out / name / "windows.jsonl").read_text().splitlines()] for name in names}
    def means(name, selection):
        rows = windows[name][selection]
        phases = {p["phase"]: statistics.mean(next(q["ms_per_tick"] for q in r["phases"]
                  if q["phase"] == p["phase"]) for r in rows) for p in rows[0]["phases"]}
        return {"tick_ms": statistics.mean(r["ms_per_tick"] for r in rows), **phases}
    result = {}
    for label, selection in (("opening_minute", slice(0, 1)), ("steady_minutes_6_to_10", slice(5, 10))):
        arm = {name: means(name, selection) for name in names}
        base = {p: (arm["base-1"][p] + arm["base-2"][p]) / 2 for p in arm["tip"]}
        height = {p: arm["terrarium-padded"][p] - arm["terrarium"][p] for p in base}
        gap = {p: arm["tip"][p] - arm["terrarium"][p] for p in base}
        result[label] = {"arms": arm, "base_mean": base,
                         "tip_minus_base": {p: arm["tip"][p] - base[p] for p in base},
                         "tip_minus_each_base": {
                             name: {p: arm["tip"][p] - arm[name][p] for p in base}
                             for name in ("base-1", "base-2")},
                         "empty_height_cost": height,
                         "stacked_contents_and_interactions": {p: gap[p] - height[p] for p in base},
                         "base_drift": {p: arm["base-2"][p] - arm["base-1"][p] for p in base}}
        control = {p: (arm["terrarium-base-1"][p] + arm["terrarium-base-2"][p]) / 2 for p in base}
        result[label].update({
            "terrarium_base_mean": control,
            "terrarium_tip_minus_base": {p: arm["terrarium"][p] - control[p] for p in base},
            "terrarium_base_drift": {p: arm["terrarium-base-2"][p] - arm["terrarium-base-1"][p] for p in base},
            "terrarium_tick_regression_fraction": arm["terrarium"]["tick_ms"] / control["tick_ms"] - 1,
        })
    (args.out / "paired-deltas.json").write_text(json.dumps(result, indent=2) + "\n")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--tree", type=Path, required=True)
    parser.add_argument("--binary", type=Path, required=True)
    parser.add_argument("--commit", required=True)
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--minutes", type=int, default=10)
    parser.add_argument("--base-binary", type=Path)
    parser.add_argument("--base-commit")
    args = parser.parse_args()
    if bool(args.base_binary) != bool(args.base_commit):
        parser.error("paired mode requires both --base-binary and --base-commit")
    if args.minutes < 10:
        parser.error("use at least ten sim-minutes to include startup and steady ticks")
    args.tree, args.binary, args.out = args.tree.resolve(), args.binary.resolve(), args.out.resolve()
    args.out.mkdir(parents=True, exist_ok=True)
    # Read the config at the same commit as the cached binary, even if the tree moves.
    source = subprocess.check_output(["git", "-C", str(args.tree), "show",
                                      f"{args.commit}:config/desktop/terrarium-512.toml"], text=True)
    stack, substitutions = re.subn(r"(?ms)^\[world\.landform\]\n.*?(?=^\[)",
                                   '[world.landform]\npreset = "terrain-stack"\n\n', source)
    if substitutions != 1:
        raise RuntimeError("could not replace exactly one landform table")
    original, replaced = tomllib.loads(source), tomllib.loads(stack)
    expected = tomllib.loads(source)
    expected["world"]["landform"] = {"preset": "terrain-stack"}
    if replaced != expected or original["world"]["height"] != 128:
        raise RuntimeError("stacked config changed inputs outside the landform override")
    summaries = []
    if args.base_binary:
        args.base_binary = args.base_binary.resolve()
        base_source = subprocess.check_output(["git", "-C", str(args.tree), "show",
                                               f"{args.base_commit}:config/desktop/terrarium-512.toml"], text=True)
        if base_source != source:
            raise RuntimeError("paired arms differ in their shipped config")
        arms = [("base-1", 256, stack, args.base_binary, args.base_commit, None),
                ("tip", 256, stack, args.binary, args.commit, None),
                ("base-2", 256, stack, args.base_binary, args.base_commit, None),
                ("terrarium-base-1", 128, source, args.base_binary, args.base_commit, None),
                ("terrarium", 128, source, args.binary, args.commit, None),
                ("terrarium-base-2", 128, source, args.base_binary, args.base_commit, None),
                ("terrarium-padded", 128, source, args.binary, args.commit, 256)]
    else:
        arms = [("terrarium", 128, source, args.binary, args.commit, None),
                ("stacked", 256, stack, args.binary, args.commit, None)]
    for index, (name, height, config_text, binary, commit, pad) in enumerate(arms):
        args.progress_offset = index * args.minutes
        config = args.out / f"{name}.toml"
        config.write_text(config_text)
        summaries.append(measure(args, name, height, config, binary, commit, pad))
    (args.out / "summary.json").write_text(json.dumps(summaries, indent=2) + "\n")
    if args.base_binary:
        paired_summary(args, [arm[0] for arm in arms])
        (args.out / "DONE").write_text("done: stacked and terrarium base/tip/base plus padded-height control\n")
        return
    windows = {name: [json.loads(line) for line in
                      (args.out / name / "windows.jsonl").read_text().splitlines()]
               for name in ("terrarium", "stacked")}
    deltas = {}
    for label, rows in (("opening_minute", slice(0, 1)), ("steady_minutes_6_to_10", slice(5, 10))):
        means = {}
        for name, values in windows.items():
            selected = values[rows]
            means[name] = {phase: statistics.mean(
                next(p["ms_per_tick"] for p in row["phases"] if p["phase"] == phase)
                for row in selected) for phase in (p["phase"] for p in selected[0]["phases"])}
            means[name]["tick_ms"] = statistics.mean(row["ms_per_tick"] for row in selected)
        deltas[label] = [{"phase": phase, "terrarium_ms": base,
                          "stacked_ms": means["stacked"][phase],
                          "delta_ms": means["stacked"][phase] - base,
                          "ratio": means["stacked"][phase] / base if base else None}
                         for phase, base in means["terrarium"].items()]
        deltas[label].sort(key=lambda p: p["delta_ms"], reverse=True)
    (args.out / "height-deltas.json").write_text(json.dumps(deltas, indent=2) + "\n")
    (args.out / "DONE").write_text("done: ten sim-minutes per world; profiles and first live ticks recorded\n")


if __name__ == "__main__":
    main()
