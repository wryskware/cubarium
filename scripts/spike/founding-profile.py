#!/usr/bin/env python3
"""Founding-only eidolon measurements; labd completion hooks publish fetched results.

No job waits, client status queries, sleep loops, renderer, or snapshots.
"""
import argparse
import fcntl
import hashlib
import json
import os
from pathlib import Path
import re
import resource
import selectors
import shutil
import signal
import subprocess
import sys
import time


def dump(path, data):
    path.write_text(json.dumps(data, indent=2) + "\n")


def build(a):
    """Share one serialized build/check result across the two independent jobs."""
    root = a.snaprun.parent.parent
    build_root = root / "founding-build" / a.commit
    build_root.mkdir(parents=True, exist_ok=True)
    with (root / "founding-profile-build.lock").open("w") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX)
        status = build_root / "status.json"
        if not status.exists():
            command = [sys.executable, str(a.snaprun), "--commit", a.commit,
                       "--source-tar", str(a.source), "--trees", str(root / "trees"),
                       "--target-dir", str(root / "target"), "--profile", "release",
                       "--artifact", "tick_profile=release/examples/tick_profile",
                       "--out", str(build_root), "--", "bash", str(a.build_script), str(build_root)]
            with (build_root / "snaprun.log").open("w") as log:
                rc = subprocess.run(command, stdout=log, stderr=log,
                                    env=os.environ | {"CARGO_BUILD_JOBS": "4"}).returncode
            dump(status, dict(rc=rc, commit=a.commit))
        result = json.loads(status.read_text())
        for p in build_root.glob("*.log"):
            shutil.copy2(p, a.out / p.name)
        shutil.copy2(status, a.out / "build-status.json")
        if result["rc"]:
            raise RuntimeError(f"build/check prerequisite failed rc={result['rc']}; see build logs")
        return build_root / "artifact" / "tick_profile"


def descendants(pid):
    todo, found = [pid], set()
    while todo:
        n = todo.pop()
        if n in found:
            continue
        found.add(n)
        try:
            todo += [int(c) for c in Path(f"/proc/{n}/task/{n}/children").read_text().split()]
        except (FileNotFoundError, ProcessLookupError):
            pass
    return found


def sample(pid):
    masks, peak = {}, 0
    for n in descendants(pid):
        for task in Path(f"/proc/{n}/task").glob("*"):
            try:
                fields = dict(line.split(":", 1) for line in (task / "status").read_text().splitlines())
                masks[task.name] = fields["Cpus_allowed_list"].strip()
                peak = max(peak, int(fields.get("VmHWM", "0 kB").split()[0]))
            except (FileNotFoundError, ProcessLookupError):
                pass
    return masks, peak


def run(a):
    a.out.mkdir(parents=True, exist_ok=True)
    result = dict(commit=a.commit, size=a.size, host=os.uname().nodename,
                  complete=False, profile_status="not attempted", trace=[], water_phases=[], peak_rss_kib=0)
    start, child = time.monotonic(), None
    try:
        binary = build(a)
        simulation = [str(binary), "--config", str(a.config), "--size", a.size,
                      "--seeds", "1", "--threads", "12", "--founding-only"]
        profiler = []
        if shutil.which("perf"):
            probe = subprocess.run(["perf", "stat", "-e", "cpu-clock", "--", "true"],
                                   capture_output=True, text=True, timeout=15)
            result["perf_probe"] = probe.stderr
            if probe.returncode == 0:
                # Rolling files bound retained samples below ~256 MiB per arm.
                profiler = ["perf", "record", "-q", "-e", "cpu-clock", "-F", "9",
                            "--call-graph", "dwarf,2048", "--switch-output=64M",
                            "--switch-max-files=3", "-o", str(a.out / "perf.data"), "--"]
                result["profile_status"] = "perf software CPU samples, 9 Hz, DWARF 2048, rolling 3 x 64 MiB"
            else:
                result["profile_status"] = "perf denied; timer attribution available; see perf_probe"
        else:
            result["profile_status"] = "perf unavailable; timer attribution available"
        command = [sys.executable, str(a.study), "--slot", str(a.slot), "--", *profiler, *simulation]
        dump(a.out / "inputs.json", dict(command=command, commit=a.commit, memory_gib=a.memory,
             config_sha256=hashlib.sha256(a.config.read_bytes()).hexdigest(),
             binary_sha256=hashlib.sha256(binary.read_bytes()).hexdigest()))

        def limits():
            cap = a.memory * 1024**3
            resource.setrlimit(resource.RLIMIT_AS, (cap, cap))
            resource.setrlimit(resource.RLIMIT_CORE, (0, 0))

        child = subprocess.Popen(command, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                                 env=os.environ | {"CUBARIUM_FOUNDING_PROFILE": "1"},
                                 preexec_fn=limits, start_new_session=True)
        selector = selectors.DefaultSelector()
        buffers = {"stdout": b"", "stderr": b""}
        for stream in buffers:
            selector.register(getattr(child, stream), selectors.EVENT_READ, stream)
        last_masks, last_sample = {}, 0.0
        with (a.out / "run.jsonl").open("w") as stdout, (a.out / "err.log").open("w") as stderr, \
             (a.out / "affinity.jsonl").open("w") as affinity:
            def line_received(channel, line):
                if channel == "stderr":
                    if line.startswith("founding_profile "):
                        result["trace"].append(json.loads(line.removeprefix("founding_profile ")))
                    if line.startswith("founding_water_profile "):
                        result["water_phases"].append(json.loads(line.removeprefix("founding_water_profile ")))
                    # Keep measurements; native ecological prose is outside this study.
                    if any(token in line for token in ("founding_profile ", "founding_water_profile ", "founding phase ",
                        "founding timing ", "terrain timing ", "founding attempts ", "run-study")):
                        stderr.write(line + "\n")
                        stderr.flush()
                    elif not line.startswith("cubarium voxel:"):
                        stderr.write(line + "\n")
                        stderr.flush()
                else:
                    stdout.write(line + "\n")
                    stdout.flush()
                    row = json.loads(line)
                    if row.get("kind") == "founding":
                        result["founding"] = row

            while selector.get_map():
                now = time.monotonic()
                if now - last_sample >= 1:
                    masks, peak = sample(child.pid)
                    result["peak_rss_kib"] = max(result["peak_rss_kib"], peak)
                    if masks and masks != last_masks:
                        affinity.write(json.dumps(dict(wall_s=now-start, threads=masks)) + "\n")
                        affinity.flush()
                        last_masks = masks
                    last_sample = now
                    if now - start > 7200 or peak > a.memory * 1024**2:
                        raise RuntimeError("two-hour wall or RSS ceiling reached")
                for key, _ in selector.select(timeout=1):
                    data = os.read(key.fileobj.fileno(), 65536)
                    channel = key.data
                    buffers[channel] += data
                    while b"\n" in buffers[channel]:
                        line, buffers[channel] = buffers[channel].split(b"\n", 1)
                        line_received(channel, line.decode(errors="replace"))
                    if not data:
                        selector.unregister(key.fileobj)
                        key.fileobj.close()
            for channel, data in buffers.items():
                if data:
                    line_received(channel, data.decode(errors="replace"))
            result["rc"] = child.wait(timeout=5)
            selector.close()
        founded = result.get("founding", {}).get("founding_s", 0)
        root = [r for r in result["trace"] if r["path"] == "prepare_new"]
        accounted = sum(r["exclusive_s"] for r in result["trace"] if r["path"].startswith("prepare_new"))
        result.update(accounted_s=accounted, root_s=sum(r["inclusive_s"] for r in root),
                      accounting_error_fraction=abs(accounted-founded)/founded if founded else None)
        result["complete"] = result["rc"] == 0 and founded > 0 and result["accounting_error_fraction"] <= .02
        samples = sorted(a.out.glob("perf.data*"))
        for data in samples:
            if data.suffix == ".old" or not data.is_file():
                continue
            with (a.out / (data.name + ".report.txt")).open("w") as report:
                subprocess.run(["perf", "report", "--stdio", "--no-children", "--sort", "symbol",
                                "--percent-limit", "0.2", "-i", str(data)], stdout=report,
                               stderr=subprocess.STDOUT, timeout=60)
        if profiler and not samples:
            result["profile_status"] = "perf selected but no samples produced"
    except Exception as error:
        result["error"] = str(error)
    finally:
        if child is not None:
            try:
                os.killpg(child.pid, signal.SIGTERM)
            except ProcessLookupError:
                pass
            if child.poll() is None:
                try:
                    child.wait(timeout=5)
                except subprocess.TimeoutExpired:
                    os.killpg(child.pid, signal.SIGKILL)
                    child.wait(timeout=5)
        result["wall_s"] = time.monotonic() - start
        dump(a.out / "result.json", result)
        (a.out / "DONE").write_text(f"complete={result['complete']}; see result.json and build logs\n")


def inclusive(result, token):
    # Use the outermost matching scopes to avoid duplicate parent/child attribution.
    selected = []
    for row in sorted(result["trace"], key=lambda r: r["path"]):
        if token in row["path"].split(".") and not any(row["path"].startswith(p + ".") for p in selected):
            selected.append(row["path"])
    return sum(r["inclusive_s"] for r in result["trace"] if r["path"] in selected)


def publish(job_dir):
    """A short daemon hook over fetched files; no waits, loops over jobs, or status calls."""
    out = job_dir.parent
    arms = {size: out / size / "run" / "measurement" for size in ("512", "1024")}
    if not all((p / "DONE").is_file() for p in arms.values()):
        return
    with (out / ".publish.lock").open("w") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX)
        results = {size: json.loads((p / "result.json").read_text()) for size, p in arms.items()}
        if len({r["commit"] for r in results.values()}) != 1:
            raise RuntimeError("founding measurement commits differ")
        lines = ["# Founding performance: measured attribution and candidate fixes", "",
                 "Measurement only. Seed 1, 12 threads in one eidolon L3 group per instance; normal founding, no live ticks or snapshots.",
                 "Timer inclusive values nest. Exclusive values partition prepare_new; seconds below are instrumented runs and include profiler overhead.", "",
                 "|Size|Founding s|Exclusive sum s|Accounting error|Peak RSS GiB|Status|",
                 "|---|---:|---:|---:|---:|---|"]
        for size, r in results.items():
            f = r.get("founding", {}).get("founding_s", 0)
            error = r.get("accounting_error_fraction")
            lines.append(f"|{size}|{f:.3f}|{r.get('accounted_s', 0):.3f}|{error if error is not None else 'unavailable'}|{r['peak_rss_kib']/1024**2:.3f}|complete={r['complete']}|")
        lines += ["", "All nested stage values and call counts: each result.json trace. Each err.log retains the previous phase boundaries for comparison.",
                  "No function is declared a measured bottleneck when its trace is absent. Profiles are perf.data* and their report.txt tables; they name sampled functions, including dependencies and worker threads.", "",
                  "## Ranked candidate plan", "",
                  "Savings are conditional engineering estimates (fraction of attributed cost), not achieved speedups. Rankings use 1024² savings; preserve operation order, tie breaks and reductions for every candidate marked unchanged.", "",
                  "|Rank|Candidate and source cause|512² predicted saving s|1024² predicted saving s|Founded world|Risk|",
                  "|---:|---|---:|---:|---|---|"]
        candidates = [
            ("colony adjacency index; habitat::colonies scans the full pool per grown site, O(pool × grown); index neighbors preserving original pool order", "colonies", .7, "unchanged", "medium: DFS ordering and spacing ties"),
            ("site lookup and canopy bins; habitat::index_of is a linear scan per founder; shade_under scans every support site per crown", ("index_of", "shade_under"), .75, "unchanged", "medium: preserve shade accumulation order"),
            ("exact nearest-course acceleration; terrarium::overflow_route computes a distance to every course vertex for every column, O(area × course length)", "overflow_route", .65, "unchanged", "medium: exact wrapped distances and heap tie breaks"),
            ("reuse immutable geometry labels per exact body/wade/climb configuration within founding; judged_route_map and route_map_on_graph rebuild components per lineage and acceptance", "route_map_on_graph", .5, "unchanged", "medium: do not reuse mutable food or flooded eligibility"),
            ("water scratch/locality and exact dry-region skipping; rest_the_lake performs full World::step each tick; memory/cache cause needs the sampled water functions", "world_step", .25, "unchanged if exact", "high: wet-set invalidation and deterministic reductions"),
            ("faster exact walk gate; structural_refusal walks the terrain before pre-roll and on retries; retain its result for identical immutable geometry", "walk_gate", .5, "unchanged", "medium: water-dependent clearance invalidation"),
        ]
        rows = []
        for desc, tokens, fraction, world, risk in candidates:
            tokens = (tokens,) if isinstance(tokens, str) else tokens
            values = [sum(inclusive(results[size], token) for token in tokens) * fraction for size in ("512", "1024")]
            rows.append((values[1], desc, values, world, risk))
        for rank, (_, desc, values, world, risk) in enumerate(sorted(rows, reverse=True), 1):
            lines.append(f"|{rank}|{desc}|{values[0]:.2f}|{values[1]:.2f}|{world}|{risk}|")
        lines += ["", "The estimates overlap when stages nest; do not sum candidate savings. A zero estimate with an incomplete run means unknown, not free.",
                  "", "## Superlinear scaling and the missing remainder", "",
                  "|Stage|512² s|1024² s|Ratio (area ×4)|", "|---|---:|---:|---:|"]
        for token in ("world_new", "terrain", "overflow_route", "walk_gate", "water_gate", "lake_rest", "world_step", "wettest_watch", "placement", "colonies", "shade_under", "populate"):
            a, b = (inclusive(results[size], token) for size in ("512", "1024"))
            lines.append(f"|{token}|{a:.3f}|{b:.3f}|{b/a if a else 'unknown'}|")
        lines += ["", "Largest exclusive costs (including work previously outside phase logs):"]
        for size, r in results.items():
            lines.append(f"\n{size}²:")
            for row in sorted(r["trace"], key=lambda v: -v["exclusive_s"])[:15]:
                lines.append(f"- {row['path']}: {row['exclusive_s']:.3f}s exclusive; {row['calls']} calls")
            lines.append("Profile: " + r["profile_status"])
            lines.append("Lake-rest water subphases (nested accumulated CPU/wall timers, never additive): " + json.dumps(r["water_phases"]))
        lines += ["", "## Coarser or shorter pre-roll water", "",
            "Changing water_every, step size, shower length, lake convergence window or tolerance can change weather RNG, aquifer exchange, wettest-face maxima, flooding exclusions and the terrain seen at placement. Treat every such change as a founded-world change requiring Wrysk's choice; no such change is implemented here.",
            "An exact early exit would need a proof that every remaining state transition is a no-op, including weather, pipe flow, aquifer, soil, ledgers and wettest observations. Lake volume agreement alone is insufficient: local flow can continue at constant volume. Saving bound is at most the measured shower + lake-rest duration; no positive world-preserving saving is claimed for shortening.",
            "For an approximation study, branch identical fresh states across several seeds at both sizes, compare complete state (water cells, soil, aquifer, weather/RNG/tick and wettest sites), then placement outcomes and short downstream settling trajectories. Report convergence/error distributions and conservation; do not pin tuned defaults or golden world hashes. Wrysk chooses an acceptable world difference before adopting a coarser/shorter roll.",
            "", "CPU sample shares and code complexity are evidence for candidates, not proof of cache misses. If perf is denied or stacks truncate, request a permitted perf setup and a focused profile before claiming a hardware cause."]
        (out / "plan.md").write_text("\n".join(lines) + "\n")
        dump(out / "table.json", results)
        complete = all(r["complete"] for r in results.values())
        (out / "DONE").write_text(f"Both eidolon results fetched; complete={complete}. Read plan.md, table.json, and each run/measurement/result.json.\n")


def main():
    if len(sys.argv) == 2:
        # Executable labd hook contract: stdout must contain exactly one JSON line.
        publish(Path(sys.argv[1]))
        print(json.dumps({"stop": False, "action": "finish", "reason": "fetched founding results inspected"}))
        return
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--out", type=Path, required=True)
    for flag in ("source", "snaprun", "build-script", "config", "study"):
        p.add_argument("--" + flag, type=Path, required=True)
    p.add_argument("--commit", required=True)
    p.add_argument("--size", required=True)
    p.add_argument("--slot", type=int, required=True)
    p.add_argument("--memory", type=int, required=True)
    run(p.parse_args())


if __name__ == "__main__":
    main()
