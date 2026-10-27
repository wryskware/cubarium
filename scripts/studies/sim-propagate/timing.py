#!/usr/bin/env python3
"""Pinned sequential builds, then grown-checkpoint base/tip/base daytime timing.

ab.py does not accept external saved starts; this study uses the same staged census
checks and run-study placement. Run only as a labd command job, never interactively.
"""
import argparse
import csv
import hashlib
import json
import math
import os
from pathlib import Path
import shlex
import statistics
import subprocess
import sys
import tomllib


def write(path, value):
    path.write_text(json.dumps(value, indent=2) + "\n")


def build(args):
    snapshot = [sys.executable, str(args.snaprun), "--repo", str(args.repo),
                "--slots", str(args.slots), "--slot-count", "4", "--seed", str(args.repo / "target")]
    alias = "!bash scripts/studies/sim-propagate/checks.sh " + shlex.quote(str(args.out / "verify"))
    subprocess.run([*snapshot, "--commit", args.tip, "--profile", "debug", "--out", str(args.out / "checks"),
                    "--", "cargo", "--config", "alias.sim-propagate-checks=" + json.dumps(alias),
                    "sim-propagate-checks"], check=True)
    # Use labd's existing leased snapshot slots. Never build either arm in a live tree,
    # and never run two task-owned cargo builds together.
    for arm, commit in [("base", args.base), ("tip", args.tip)]:
        command = [*snapshot, "--commit", commit, "--profile", "release",
                   "--artifact", "voxel_census=release/examples/voxel_census",
                   "--out", str(args.out / ("build-" + arm)), "--", "cargo", "build",
                   "--release", "-p", "cubarium", "--example", "voxel_census", "-j", "4"]
        subprocess.run(command, check=True)


def census(args, binary, checkpoint, directory, minutes):
    directory.mkdir(parents=True)
    command = [sys.executable, str(args.study), "--slot", "0", "--", str(binary),
               str(minutes / 60), "load=" + str(checkpoint), "threads=" + str(args.threads),
               "water_every=1", "run=" + str(directory / "run"), "segment_min=10",
               "check_min=3", "keep=1", "params=" + str(directory / "params.toml")]
    write(directory / "command.json", command)
    affinity = None
    with (directory / "census.csv").open("w") as stdout, (directory / "err.log").open("w") as stderr:
        with subprocess.Popen(command, stdout=stdout, stderr=subprocess.PIPE, text=True) as process:
            for line in process.stderr:
                stderr.write(line)
                stderr.flush()
                if line.startswith("phases:") and affinity is None:
                    # run-study execs the binary: its PID is unchanged. Verify every
                    # existing thread after the pools have run, without a polling loop.
                    affinity = {p.name: sorted(os.sched_getaffinity(int(p.name)))
                                for p in Path(f"/proc/{process.pid}/task").iterdir()}
                    masks = {tuple(mask) for mask in affinity.values()}
                    write(directory / "affinity.json", affinity)
                    if len(masks) != 1 or len(next(iter(masks))) < args.threads:
                        process.terminate()
                        raise RuntimeError("worker affinity differs or pool exceeds assigned CPUs")
            code = process.wait()
    if code or not (directory / "run/DONE").exists() or (directory / "run/FAILED").exists():
        raise RuntimeError(f"{directory}: census failed ({code}); read err.log and run/FAILED")
    if affinity is None:
        raise RuntimeError(f"{directory}: no phase reports")
    with (directory / "census.csv").open() as stream:
        rows = list(csv.DictReader(stream))
    return rows


def phases(directory):
    rows = []
    for line in (directory / "err.log").read_text().splitlines():
        if line.startswith("flora:"):
            rows.append({k: float(v) for word in line.split()[1:] if "=" in word
                         for k, v in [word.split("=", 1)]})
    # Exclude the first measured minute's cold caches.
    rows = rows[1:]
    if not rows or not any(row["propagate"] > 0 for row in rows):
        raise RuntimeError("propagation did not fire in the measured windows")
    return {key: statistics.mean(row[key] for row in rows) for key in ["total", "propagate"]}


def compare(base, tip):
    if len(base) != len(tip):
        raise RuntimeError("census lengths differ")
    diffs = []
    for a, b in zip(base, tip, strict=True):
        if a.keys() != b.keys():
            raise RuntimeError("census columns differ")
        for key in a:
            if key == "tick_ms" or a[key] == b[key]:
                continue
            try:
                equal = math.isclose(float(a[key]), float(b[key]), rel_tol=1e-10, abs_tol=1e-9)
            except ValueError:
                equal = False
            if not equal:
                diffs.append({"minute": a["sim_min"], "column": key, "base": a[key], "tip": b[key]})
    return diffs


def run(args):
    args.out.mkdir(parents=True, exist_ok=True)
    binaries = {arm: args.builds / ("build-" + arm) / "artifact/voxel_census" for arm in ["base", "tip"]}
    write(args.out / "inputs.json", {arm: {
        "binary": str(binary), "sha256": hashlib.sha256(binary.read_bytes()).hexdigest(),
        "build": json.loads(binary.with_name("meta.json").read_text()),
    } for arm, binary in binaries.items()})
    summary = []
    for seed, checkpoint in enumerate(args.checkpoints, 1):
        minute0 = int((checkpoint / "minute").read_text())
        if minute0 != 90:
            raise RuntimeError(f"expected m90 checkpoint, got {minute0}")
        root = args.out / f"seed{seed}"
        # Warm once under the baseline. All three arms load this identical m120 world.
        census(args, binaries["base"], checkpoint, root / "warm", 30)
        start = root / "warm/run/ckpt/m000120"
        if not start.exists():
            raise RuntimeError("common daytime checkpoint was not written")
        arms = {}
        for arm in ["base1", "tip", "base2"]:
            directory = root / arm
            rows = census(args, binaries["tip" if arm == "tip" else "base"], start, directory, 5)
            # Validate the measured windows against the saved day's own parameters.
            day = tomllib.loads((directory / "params.toml").read_text())["world"]["day"]
            if day["mode"] != "cycle" or day["length_min"] != 120:
                raise RuntimeError("this timing window expects the supplied two-hour cycle")
            for row in rows[1:]:
                phase = float(row["day_phase"])
                if abs(phase - 0.5) >= day["daylight"] / 2:
                    raise RuntimeError(f"nighttime timing row: phase {phase}")
            arms[arm] = rows
        diffs = compare(arms["base1"], arms["tip"]) + compare(arms["base1"], arms["base2"])
        write(root / "ecology-diffs.json", diffs)
        # Compare seed cohorts' counts per species (g/c/l/d/x), including the final
        # bank total, independently of the minute CSV's stocks and populations.
        seed_lines = {arm: [s for s in (root / arm / "err.log").read_text().splitlines()
                            if s.startswith("seedmodes:")] for arm in arms}
        if not seed_lines["base1"] or any(value != seed_lines["base1"] for value in seed_lines.values()):
            raise RuntimeError("seed-mode accounting differs; read err.log")
        timing = {arm: phases(root / arm) for arm in arms}
        write(root / "timing.json", timing)
        baseline = statistics.mean(timing[arm]["total"] for arm in ["base1", "base2"])
        summary.append({"seed": seed, "timing": timing, "ecology_differences": len(diffs),
                        "baseline_drift_fraction": abs(timing["base2"]["total"] - timing["base1"]["total"]) / baseline,
                        "flora_gain_ms": baseline - timing["tip"]["total"],
                        "predicted_flora_ms": [12, 15], "seed_modes": seed_lines["tip"]})
        write(args.out / "summary.json", summary)
        if diffs:
            raise RuntimeError("ecology differs; read ecology-diffs.json")
    (args.out / "DONE").write_text("base/tip/base complete; compare total and propagate against both bases\n")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    sub = parser.add_subparsers(dest="mode", required=True)
    for mode in ["build", "run", "all"]:
        command = sub.add_parser(mode)
        command.add_argument("--out", type=Path, required=True)
        if mode in ("build", "all"):
            for key in ["repo", "snaprun", "slots"]:
                command.add_argument("--" + key, type=Path, required=True)
            for key in ["base", "tip"]:
                command.add_argument("--" + key, required=True)
        if mode in ("run", "all"):
            command.add_argument("--study", type=Path, required=True)
            command.add_argument("--checkpoints", nargs="+", type=Path, required=True)
            command.add_argument("--threads", type=int, default=12)
        if mode == "run":
            command.add_argument("--builds", type=Path, required=True)
    args = parser.parse_args()
    try:
        if args.mode == "all":
            build_args = argparse.Namespace(**vars(args))
            build_args.out = args.out / "builds"
            build(build_args)
            args.builds = build_args.out
            run(args)
        elif args.mode == "build":
            build(args)
        else:
            run(args)
    except Exception as error:
        args.out.mkdir(parents=True, exist_ok=True)
        (args.out / "FAILED").write_text(str(error) + "\n")
        raise
