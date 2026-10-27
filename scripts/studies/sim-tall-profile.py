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


def measure(args, name, height, config):
    dest = args.out / name
    dest.mkdir(parents=True)
    command = [sys.executable, str(args.tree / "scripts/run-study.py"), "--slot", "0", "--",
               str(args.binary), "--config", str(config), "--size", f"512x{height}x512",
               "--seeds", "1", "--threads", "8", "--warmup", "0", "--ticks", "1",
               "--windows", str(args.minutes * TICKS_PER_MINUTE)]
    allowed = set(os.sched_getaffinity(0))
    (dest / "inputs.json").write_text(json.dumps({
        "command": command, "commit": args.commit, "host": socket.gethostname(),
        "allowed_cpus": sorted(allowed), "slot": 0, "threads": 8,
        "binary_sha256": hashlib.sha256(args.binary.read_bytes()).hexdigest(),
        "config_sha256": hashlib.sha256(config.read_bytes()).hexdigest(),
        "overlap_split_env": os.environ.get("CUBARIUM_OVERLAP_SPLIT"),
    }, indent=2) + "\n")
    samples, wall_s, sums, count, start = [], 0.0, {}, 0, None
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
                    emit(events, row)
                    continue
                if row["ticks"] != 1 or (expected_tick is not None and row["tick_start"] != expected_tick):
                    raise RuntimeError("profile skipped a tick")
                expected_tick = row["tick_end"]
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
                (args.out / "progress").write_text(str(minute + (args.minutes if name == "stacked" else 0)))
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
               "p99_ms": ordered[int(len(samples) * .99)], "max_ms": max(samples)}
    (dest / "summary.json").write_text(json.dumps(summary, indent=2) + "\n")
    return summary


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--tree", type=Path, required=True)
    parser.add_argument("--binary", type=Path, required=True)
    parser.add_argument("--commit", required=True)
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--minutes", type=int, default=10)
    args = parser.parse_args()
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
    for name, height, text in (("terrarium", 128, source), ("stacked", 256, stack)):
        config = args.out / f"{name}.toml"
        config.write_text(text)
        summaries.append(measure(args, name, height, config))
    (args.out / "summary.json").write_text(json.dumps(summaries, indent=2) + "\n")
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
