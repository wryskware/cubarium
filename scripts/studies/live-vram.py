#!/usr/bin/env python3
"""Run inside one shared labd GPU job; every arm/size gets a fresh process."""

import argparse
import csv
from itertools import count
import json
import os
from pathlib import Path
import subprocess

ARMS = ("off", "skin", "live")
SIZES = ("3840x2160", "1920x1080")
PHASES = ("bounded-warm", "drawn", "settled")


def labels(report):
    result = {}
    for allocation in report["allocations"]:
        size, count = result.get(allocation["label"], (0, 0))
        result[allocation["label"]] = (size + allocation["bytes"], count + 1)
    return result


def differences(before, after):
    a, b = labels(before), labels(after)
    for label in sorted(a.keys() | b.keys()):
        size = b.get(label, (0, 0))[0] - a.get(label, (0, 0))[0]
        count = b.get(label, (0, 0))[1] - a.get(label, (0, 0))[1]
        if size or count:
            yield size, count, label


def run(args):
    repo = Path(__file__).resolve().parents[2]
    out = args.out.resolve()
    binary = args.binary.resolve(strict=True)
    env = dict(os.environ, RAYON_NUM_THREADS=os.environ.get("RAYON_NUM_THREADS", "4"))
    commit = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=repo, text=True).strip()
    if commit != args.commit:
        raise RuntimeError(f"checkout moved: expected {args.commit}, got {commit}")
    metadata = {
        "commit": commit,
        "binary": str(binary), "config": str(args.config.resolve()),
        "models": str(args.models.resolve()), "rig": str(args.rig.resolve()),
        "device_selector": env.get("MESA_VK_DEVICE_SELECT"),
        "note": "allocation study, no timing conclusions; one fresh process per arm/size",
    }
    (out / "inputs.json").write_text(json.dumps(metadata, indent=2) + "\n")
    slots = count()

    def capture(size, arm, child):
        child.mkdir(parents=True)
        command = [
            "python3", str(repo / "scripts/run-study.py"), "--slot", str(next(slots)), "--",
            str(binary), "app-vram", str(child), "--config", str(args.config.resolve()),
            "--models", str(args.models.resolve()), "--rig", str(args.rig.resolve()),
            "--arm", arm, "--size", size,
        ]
        (child / "command.json").write_text(json.dumps(command, indent=2) + "\n")
        print(f"start {size} {arm}", flush=True)
        with (child / "capture.log").open("w") as log:
            result = subprocess.run(command, cwd=repo, env=env, stdout=log, stderr=subprocess.STDOUT)
        (child / "exit.json").write_text(json.dumps({"returncode": result.returncode}) + "\n")
        result.check_returncode()
        if not (child / "DONE").is_file():
            raise RuntimeError(f"missing marker: {child / 'DONE'}")
        snapshots = {}
        for phase in PHASES:
            report = json.loads((child / f"{phase}-allocations.json").read_text())
            expected_size = [160, 90] if phase == "bounded-warm" else [int(n) for n in size.split("x")]
            if report["arm"] != arm or report["phase"] != phase or report["size"] != expected_size:
                raise RuntimeError(f"mislabeled snapshot: {child} {phase}")
            snapshots[phase] = report
        print(f"done {size} {arm}", flush=True)
        return snapshots

    # New capture plumbing runs bounded first, then the six requested fresh processes.
    for arm in ARMS:
        capture("160x90", arm, out / "smoke" / arm)
    reports = {}
    with (out / "summary.tsv").open("w") as summary:
        rows = csv.writer(summary, delimiter="\t")
        rows.writerow(("size", "arm", "phase", "pid", "allocated_bytes", "reserved_bytes", "nvidia_smi_mib"))
        for size in SIZES:
            for arm in ARMS:
                child = out / f"{size}-{arm}"
                for phase, report in capture(size, arm, child).items():
                    reports[size, arm, phase] = report
                    rows.writerow((size, arm, phase, report["pid"], report["allocated_bytes"], report["reserved_bytes"], report["nvidia_smi_mib"]))
                summary.flush()
    with (out / "deltas.tsv").open("w") as delta:
        rows = csv.writer(delta, delimiter="\t")
        rows.writerow(("size", "phase", "comparison", "bytes_change", "count_change", "label"))
        for size in SIZES:
            for phase in PHASES:
                for before, after in (("off", "skin"), ("skin", "live")):
                    for row in differences(reports[size, before, phase], reports[size, after, phase]):
                        rows.writerow((size, phase, f"{after}-{before}", *row))
            for arm in ARMS:
                for before, after in zip(PHASES, PHASES[1:]):
                    for row in differences(reports[size, arm, before], reports[size, arm, after]):
                        rows.writerow((size, f"{after}-{before}", arm, *row))
        for phase in PHASES:
            for arm in ARMS:
                for row in differences(reports["1920x1080", arm, phase], reports["3840x2160", arm, phase]):
                    rows.writerow(("4K-1080p", phase, arm, *row))
    (out / "DONE").write_text("six fresh processes finished; read summary.tsv, deltas.tsv and */*-allocations.json\n")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("binary", "out", "config", "models", "rig"):
        parser.add_argument(f"--{name}", type=Path, required=True)
    parser.add_argument("--commit", required=True, help="full commit compiled by prebuild")
    args = parser.parse_args()
    args.out = args.out.resolve()
    args.out.mkdir(parents=True, exist_ok=True)
    # Refuse partial results too, before entering the failure handler for this invocation.
    if any(args.out.iterdir()):
        raise RuntimeError(f"output is not empty: {args.out}")
    try:
        run(args)
    except Exception as error:
        (args.out / "FAILED").write_text(f"{type(error).__name__}: {error}\n")
        raise


if __name__ == "__main__":
    main()
