#!/usr/bin/env python3
"""SIM-BENCH reducer: OUT/arms/*.jsonl (gpu_water_probe) -> OUT/table.txt, table.tsv, phases.tsv.

    reduce.py OUT

table.txt: the header (host, threads, water route, fixture, windows), one row per arm (ticks a
second, the mean tick, its p50 / p95 / p99 / max, the main phase totals), then per condition each
tip against the mean of its two base runs, with the base-to-base spread beside it as the noise.
phases.tsv: every phase's mean ms/tick per arm, in tick order; `total` marks a phase that contains
others (its parts must not be added to it). Phases are timed across threads; the water leg runs
beside the plants and animals, so phase sums are not the tick.
"""

import json
from pathlib import Path
import shlex
import sys

MAIN = ["WaterLeg", "FloraStep", "FaunaStep", "Colony", "FaunaSync", "Settle", "Crowns", "Propagate", "Drink"]


def summary(path):
    lines = [json.loads(l) for l in path.read_text().splitlines() if l.startswith("{")]
    start = next((l for l in lines if l.get("kind") == "start"), {})
    warm = next((l for l in lines if l.get("kind") == "warmed"), {})
    end = next((l for l in lines if l.get("kind") == "summary"), None)
    windows = [l for l in lines if l.get("kind") == "window"]
    return start, warm, end, windows


def check_cpu_summary(path, start, end, probe):
    if not end:
        raise ValueError(f"{path}: missing summary")
    if end.get("backend") != "Cpu" or end.get("device") is not None:
        raise ValueError(f"{path}: expected CPU water, got {end.get('backend')!r} on {end.get('device')!r}")
    ticks, threads = probe["ticks"], probe["threads"]
    if start.get("sim_threads") != threads or end.get("threads") != threads:
        raise ValueError(f"{path}: expected {threads} workers, got {end.get('threads')} requested "
                         f"and {start.get('sim_threads')} configured")
    # gpu_off reports the state of the optional GPU route, not which backend stepped the water.
    counts = end.get("gpu", {})
    if (ticks <= 0 or end.get("measured_ticks") != ticks or counts.get("cpu_ticks") != ticks
            or counts.get("gpu_ticks") != 0):
        raise ValueError(f"{path}: expected {ticks} measured CPU ticks, got {end.get('measured_ticks')} "
                         f"measured, {counts.get('cpu_ticks')} CPU, {counts.get('gpu_ticks')} GPU")


def check_gpu_summary(path, end, ticks, card="RTX 5090"):
    if not end:
        raise ValueError(f"{path}: missing summary")
    device = end.get("device") or ""
    gpu = end.get("gpu", {})
    # Case-blind: a labd lane names its card as CUBARIUM_GPU does ("3080 ti", core.GPU_ADAPTER_NAMES).
    if card.lower() not in device.partition(" (")[0].lower() or end.get("gpu_off") is not False:
        raise ValueError(f"{path}: expected an active {card}, got {device!r}, gpu_off={end.get('gpu_off')}")
    if (ticks <= 0 or end.get("measured_ticks") != ticks or gpu.get("gpu_ticks") != ticks
            or gpu.get("cpu_ticks") != 0):
        raise ValueError(f"{path}: expected {ticks} measured GPU ticks, got {end.get('measured_ticks')} "
                         f"measured, {gpu.get('gpu_ticks')} GPU, {gpu.get('cpu_ticks')} CPU")
    if gpu.get("gpu_ms", 0) <= 0 or "gpu.follow" not in end.get("phases_ms_per_tick", {}):
        raise ValueError(f"{path}: missing device timestamps or GPU-LEG CPU clocks")


def main():
    out = Path(sys.argv[1])
    manifest = json.loads((out / "manifest.json").read_text())
    host = json.loads((out / "host.json").read_text())
    gpu = manifest.get("water") == "gpu"
    rows, order = [], []
    for arm in manifest["arms"]:
        path = out / "arms" / f"{arm['name']}.jsonl"
        start, warm, end, windows = summary(path)
        if gpu:
            check_gpu_summary(path, end, manifest["probe"]["ticks"],
                              (manifest.get("remote_gpu") or {}).get("device", "RTX 5090"))
        else:
            check_cpu_summary(path, start, end, manifest["probe"])
        order = order or [name for name, _ in end.get("phase_order", [])]
        rows.append(dict(arm=arm, start=start, warm=warm, end=end, windows=windows))
    totals = {name for r in rows for name, total in r["end"].get("phase_order", []) if total}

    p = manifest["probe"]
    overrides = []
    for row in rows:
        arm = row["arm"]
        sets = arm.get("sets", [])
        expected = [assignment.split("=", 1)[0].strip() for assignment in sets]
        applied = [edit["knob"] for edit in row["end"].get("overrides", [])]
        if applied != expected:
            raise SystemExit(f"{arm['name']}: expected override names {expected!r}, got {applied!r}")
        overrides.append(f"{arm['name']} overrides: " + (shlex.join(sets) if sets else "saved values"))
    water = "Water ran on the CPU in every arm (backend=cpu, CUBARIUM_WATER_GPU=off)."
    in_place = bool(manifest.get("in_place"))
    if in_place:
        water += (" In place (CUBARIUM_OVERLAP_INPLACE=1): the plants and animals ran first, alone, then the "
                  "water. no_water = mean - WaterLeg is the tick as GPU water gives it to the game, less the water.")
    if gpu:
        device = rows[0]["end"]["device"]
        lane = "remote GPU" if manifest.get("remote_gpu") else "exclusive timing phase on the desktop"
        water = (f"Water ran on {device} ({lane}). WaterLeg includes the readback wait. "
                 "Device work can overlap biology.")
    inputs = []
    for key, label in (("save", manifest["save_label"]), ("save-tip", manifest.get("tip_save_label"))):
        if not label:
            continue
        ticks = {r["start"].get("tick") for r in rows if r["arm"].get("save", "save") == key}
        if len(ticks) != 1 or None in ticks:
            raise ValueError(f"{label}: expected one starting tick per fixture, got {ticks}")
        who = ("base" if key == "save" else "tip") if manifest.get("tip_save_label") else "all"
        inputs.append(f"{who} arms load {label} at tick {ticks.pop()} (SHA-256 checked before and after)")
    head = [
        f"SIM-BENCH {manifest['label']}  host {host['host']} ({host['cpu'].split(':')[-1].strip()}), "
        f"{host['nproc']} logical CPUs; L3 groups: {host['groups']!s}".replace("\n", "; "),
        ("each arm on run-study slot 0 (one L3 group)" if manifest.get("pin", True) else
         f"no CPU pinning (macOS): each arm floats over all {host['nproc']} cores (P and E)")
        + f", sim threads {p['threads']}; load avg start {host.get('loadavg_start')} end "
        f"{host.get('loadavg_end')}",
        water,
        *inputs,
        f"warm {p['warm_ticks']} ticks, then {p['ticks']} measured ticks in windows of {p['window']}",
        "dry = rain held off; steady = a downpour forced on from the first warm tick (a transient: the "
        "water keeps rising through the window)",
        "probe overlaid from the bench (the commit's own probe lacked tick_ms; the sim is the commit's): "
        + ", ".join(f"{c[:12]}={'yes' if v else 'no'}" for c, v in manifest["overlay"].items()),
        *overrides,
        "",
    ]
    cols = ["cond", "arm", "commit", "ticks/s", "mean", "p50", "p95", "p99", "max", "n", "first_ms", "warm_ms", "load_s",
            "wet_cells"] + MAIN
    device_fields = ("gpu_ms", "readback_wait_ms", "upload_ms", "scatter_ms") if gpu else ()
    cols.extend(device_fields)
    if in_place:
        cols.append("no_water")
    table = []
    for r in rows:
        e, a, tk = r["end"], r["arm"], r["end"].get("tick_ms", {})
        ph = e.get("phases_ms_per_tick", {})
        wet = r["windows"][-1].get("wet_cells") if r["windows"] else None
        table.append([a["rain"], a["name"], a["commit"][:9], f"{e.get('ticks_per_s', 0):.2f}",
                      f"{e['ms_per_tick']:.2f}"] + [f"{tk.get(k, float('nan')):.2f}" for k in ("p50", "p95", "p99", "max")]
                     + [str(e.get("measured_ticks")), f"{(r['warm'].get('first_ticks_ms') or [float('nan')])[0]:.0f}",
                        f"{r['warm'].get('warm_ms_per_tick', float('nan')):.1f}",
                        f"{e.get('load_s', float('nan')):.2f}", str(wet)]
                     + [f"{ph.get(k, 0.0):.2f}" for k in MAIN] + [f"{e['gpu'][k]:.3f}" for k in device_fields]
                     + ([f"{e['ms_per_tick'] - ph.get('WaterLeg', 0.0):.2f}"] if in_place else []))
    widths = [max(len(c), *(len(t[i]) for t in table)) for i, c in enumerate(cols)]
    fmt = lambda cells: "  ".join(c.rjust(w) for c, w in zip(cells, widths))
    text = head + ["ms per tick (wall); first_ms = the first tick after the load (not in the measured ticks); warm_ms = the warm ticks' mean; phase columns are mean ms/tick of that phase:", fmt(cols)] + [fmt(t) for t in table]

    if gpu:
        text.extend(["", "Water CPU phases (ms/tick). Follow includes write_journal; weather includes Rain."])
        phases = [row["end"]["phases_ms_per_tick"] for row in rows]
        clocks = sorted({k for ph in phases for k in ph if k.startswith("gpu.")})
        arms = [row["arm"]["name"] for row in rows]
        widths = [max(len(arm), 8) for arm in arms]
        text.append(f"{'phase':24}" + "  ".join(a.rjust(w) for a, w in zip(arms, widths)))
        for k in [*clocks, "Drain", "WaterTable", "Spring", "Outlet"]:
            text.append(f"{k:24}" + "  ".join(f"{ph.get(k, 0):{w}.3f}" for ph, w in zip(phases, widths)))

    # Tip against the mean of the bases, per condition, with the base spread as the noise.
    text += ["", "== tip vs base (base = mean of the two base runs; spread = |base1 - base2|) =="]
    keys = ["mean"] + (["no_water"] if in_place else []) + ["p50", "p95", "p99", "max", "first_ms"] + MAIN + list(device_fields)

    def value(r, k):
        if k in device_fields:
            return r["end"]["gpu"][k]
        if k == "mean":
            return r["end"]["ms_per_tick"]
        if k == "no_water":
            return r["end"]["ms_per_tick"] - r["end"].get("phases_ms_per_tick", {}).get("WaterLeg", 0.0)
        if k == "first_ms":
            return (r["warm"].get("first_ticks_ms") or [float("nan")])[0]
        if k in ("p50", "p95", "p99", "max"):
            return r["end"].get("tick_ms", {}).get(k, float("nan"))
        return r["end"].get("phases_ms_per_tick", {}).get(k, 0.0)

    for cond in dict.fromkeys(r["arm"]["rain"] for r in rows):
        bases = [r for r in rows if r["arm"]["rain"] == cond and r["arm"]["role"] == "base"]
        tips = [r for r in rows if r["arm"]["rain"] == cond and r["arm"]["role"] == "tip"]
        if not bases:
            continue
        for tip in tips:
            text.append(f"-- {cond}: {tip['arm']['name']} ({tip['arm']['commit'][:9]}) vs base "
                        f"({bases[0]['arm']['commit'][:9]}, {len(bases)} runs)")
            for k in keys:
                bv = [value(b, k) for b in bases]
                b = sum(bv) / len(bv)
                spread = max(bv) - min(bv)
                t = value(tip, k)
                pct = (t - b) / b * 100 if b else float("nan")
                text.append(f"  {k:>10}  base {b:9.2f}  spread {spread:7.2f}  tip {t:9.2f}  delta {t - b:+8.2f}  {pct:+6.1f}%")
    report = "\n".join(text) + "\n"
    (out / "table.txt").write_text(report)
    (out / "summary.txt").write_text(report)
    (out / "table.tsv").write_text("\n".join("\t".join(r) for r in [cols] + table) + "\n")

    names = [r["arm"]["name"] for r in rows]
    lines = ["\t".join(["phase", "total"] + names)]
    seen = set()
    for name in order + sorted({k for r in rows for k in r["end"].get("phases_ms_per_tick", {})}):
        if name in seen:
            continue
        seen.add(name)
        vals = [r["end"].get("phases_ms_per_tick", {}).get(name, 0.0) for r in rows]
        if any(vals):
            lines.append("\t".join([name, "total" if name in totals else ""] + [f"{v:.4f}" for v in vals]))
    (out / "phases.tsv").write_text("\n".join(lines) + "\n")
    print("\n".join(text))


if __name__ == "__main__":
    main()
