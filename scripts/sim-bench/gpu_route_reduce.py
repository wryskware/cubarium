#!/usr/bin/env python3
"""GPU-ROUTE reducer: `gpu_route_reduce.py RES` prints the report for scripts/sim-bench/gpu-route.sh's
outputs (RES/arms/<arm>.jsonl with one `window` record a tick, RES/arms.tsv). Standard library only.

Per arm: the tick's mean, p50, p95, p99 and max ms (nearest rank, as the probe's `tick_stats`);
the mean of every phase over all ticks, over the ticks that carried a plant slice and over the
others; the GPU leg's own numbers; and the 10 slowest ticks with their phases.
"""

import json
import math
import sys
from pathlib import Path

HEADER = """\
GPU-ROUTE: World 5 (fixture world5-162129), shared desktop. Each arm reports its device below.
Where recorded, arms.tsv gives the load before and after each arm.

How to read the GPU route's phases (crates/cubarium-voxel-sim/src/lib.rs sys_water_in_place,
crates/cubarium-water-gpu/src/leg.rs step_with, src/lib.rs GpuWater tick):
- On the GPU route there is no second leg: one system records and submits the water's tick to
  the GPU, runs ALL the biology (plants, animals, colony: FloraStep, FaunaStep...) on the CPU
  while the GPU works, then waits at the readback join and scatters the result into the CPU's
  copy of the water (the mirror). The tick's wall time is therefore about
  WaterLeg + the biology + the tick's fixed rest.
- WaterLeg (GPU route) = the water's whole CPU side, the biology excluded (its timer stops
  around the biology): following the CPU's writes into the upload, the soil rooms, the weather
  plan, record+upload (gpu.upload_ms), the readback wait (gpu.readback_wait_ms), the scatter
  into the mirror and the infiltration's columns (gpu.scatter_ms), the infiltration's finish,
  and the slow phases on the slow clock (Drain, WaterTable, Spring, Outlet, also timed apart).
- gpu.leg_wall_ms = upload + wait + scatter (+ small rest), the biology excluded.
  gpu.cpu_side_ms = leg_wall - readback_wait. The gpu.* profile spots time individual CPU tasks.
  gpu.follow includes gpu.write_journal; gpu.weather includes Rain. These overlap the older
  Tick counters. The residual sums the disjoint CPU intervals on GPU ticks only. Older probes
  report WaterLeg - leg_wall instead.
- The tick time INCLUDES waiting for the GPU, but only the part of the GPU's work that outlasts
  the biology: gpu.readback_wait_ms is the wait after the biology finished. gpu.gpu_ms is the
  device's own time (timestamps), which mostly overlaps the biology.
- On the CPU route (cpu_* arms) WaterLeg is the CPU water leg that runs BESIDE the biology on
  its own threads; the tick is about max(WaterLeg, biology) + the fixed rest.
- A slice tick is one whose FloraStep > 0 (the plants step on their clock, a slice a plant tick).
"""


def rank(sorted_ms, q):
    """Nearest rank: the smallest value with at least share q of the ticks at or below it."""
    return sorted_ms[min(max(math.ceil(q * len(sorted_ms)), 1), len(sorted_ms)) - 1]


def stats(ms):
    if not ms:
        return dict(n=0, mean=float("nan"), p50=float("nan"), p95=float("nan"), p99=float("nan"), max=float("nan"))
    s = sorted(ms)
    return dict(n=len(s), mean=sum(s) / len(s), p50=rank(s, 0.50), p95=rank(s, 0.95), p99=rank(s, 0.99), max=s[-1])


def fmt_stats(st):
    return (f"n {st['n']:5d}  mean {st['mean']:7.2f}  p50 {st['p50']:7.2f}  p95 {st['p95']:7.2f}  "
            f"p99 {st['p99']:7.2f}  max {st['max']:7.2f}")


GPU_KEYS = ("leg_wall_ms", "readback_wait_ms", "cpu_side_ms", "upload_ms", "scatter_ms", "gpu_ms",
            "readback_bytes", "scattered_cells", "deltas", "writes", "saved_fills",
            "infiltration_columns", "room_entries", "discharge_readback_bytes")


def load_arm(path):
    start = warmed = summary = None
    ticks = []
    for line in path.read_text().splitlines():
        line = line.strip()
        if not line.startswith("{"):
            continue
        rec = json.loads(line)
        kind = rec.get("kind")
        if kind == "start":
            start = rec
        elif kind == "warmed":
            warmed = rec
        elif kind == "summary":
            summary = rec
        elif kind == "window":
            if rec.get("ticks") != 1:
                raise SystemExit(f"{path}: a window of {rec.get('ticks')} ticks; this reducer needs window=1")
            g = dict(rec.get("gpu") or {})
            on_gpu = g.get("gpu_ticks", 0) == 1
            if on_gpu:
                g["cpu_side_ms"] = g.get("leg_wall_ms", 0.0) - g.get("readback_wait_ms", 0.0)
            phases = rec.get("phases_ms_per_tick") or {}
            ticks.append(dict(tick=rec.get("tick_end"), ms=rec["tick_ms"]["max"], phases=phases,
                              slice=phases.get("FloraStep", 0.0) > 0.0, gpu=g if on_gpu else None))
    return start, warmed, summary, ticks


def phase_means(ticks, names):
    n = max(len(ticks), 1)
    return {p: sum(t["phases"].get(p, 0.0) for t in ticks) / n for p in names}


def gpu_means(ticks):
    on = [t["gpu"] for t in ticks if t["gpu"]]
    if not on:
        return None, 0
    return {k: sum(g.get(k, 0.0) for g in on) / len(on) for k in GPU_KEYS}, len(on)


def read_tsv(res):
    rows = {}
    path = res / "arms.tsv"
    if path.exists():
        lines = path.read_text().splitlines()
        head = lines[0].split("\t")
        for line in lines[1:]:
            row = dict(zip(head, line.split("\t")))
            rows[row["arm"]] = row
    return rows


def main():
    res = Path(sys.argv[1])
    tsv = read_tsv(res)
    order = [a for a in ("gpu_dry", "gpu_steady", "cpu_dry", "cpu_steady", "gpu_dry_again")
             if (res / "arms" / f"{a}.jsonl").exists()]
    order += sorted(p.stem for p in (res / "arms").glob("*.jsonl") if p.stem not in order)
    print(HEADER)
    arms = {}
    for name in order:
        start, warmed, summary, ticks = load_arm(res / "arms" / f"{name}.jsonl")
        arms[name] = (start, warmed, summary, ticks)

    # The comparison first: one line an arm.
    print("== Arms (ms a tick; slice = ticks with a plant slice) ==")
    print(f"{'arm':14s} {'backend':7s} {'rain':6s} {'n':>5s} {'mean':>7s} {'p50':>7s} {'p95':>7s} {'p99':>7s} "
          f"{'max':>7s} {'slice':>7s} {'other':>7s} {'Water':>7s} {'Flora':>7s} {'Fauna':>7s} {'wait':>6s} "
          f"{'load before -> after'}")
    for name, (start, warmed, summary, ticks) in arms.items():
        ms = [t["ms"] for t in ticks]
        st = stats(ms)
        sl = stats([t["ms"] for t in ticks if t["slice"]])
        ot = stats([t["ms"] for t in ticks if not t["slice"]])
        pm = phase_means(ticks, ("WaterLeg", "FloraStep", "FaunaStep"))
        gm, _ = gpu_means(ticks)
        row = tsv.get(name, {})
        backend = (start or {}).get("backend", row.get("backend", "?"))
        rain = (start or {}).get("rain", row.get("rain", "?"))
        wait = f"{gm['readback_wait_ms']:6.2f}" if gm else f"{'-':>6s}"
        print(f"{name:14s} {backend:7s} {rain:6s} {st['n']:5d} {st['mean']:7.2f} {st['p50']:7.2f} {st['p95']:7.2f} "
              f"{st['p99']:7.2f} {st['max']:7.2f} {sl['mean']:7.2f} {ot['mean']:7.2f} {pm['WaterLeg']:7.2f} "
              f"{pm['FloraStep']:7.2f} {pm['FaunaStep']:7.2f} {wait} "
              f"{row.get('loadavg_before', '?')} -> {row.get('loadavg_after', '?')} (rc {row.get('rc', '?')})")
    print()

    for name, (start, warmed, summary, ticks) in arms.items():
        print(f"======== {name} ========")
        if start:
            print(f"backend {start.get('backend')}  rain {start.get('rain')}  threads {start.get('threads')}  "
                  f"size {start.get('size')}  load {start.get('load_s', 0):.1f} s")
        if warmed:
            print(f"device {warmed.get('device')}  gpu_off {warmed.get('gpu_off')}  "
                  f"warm ms/tick {warmed.get('warm_ms_per_tick', float('nan')):.2f}")
        if summary:
            print(f"summary: ticks/s {summary.get('ticks_per_s', float('nan')):.2f}  gpu_off {summary.get('gpu_off')}  "
                  f"device {summary.get('device')}")
        gm, n_gpu = gpu_means(ticks)
        if start and start.get("backend") == "Gpu" and n_gpu < len(ticks):
            print(f"WARNING: only {n_gpu} of {len(ticks)} ticks ran the water on the GPU")
        if not ticks:
            print("no ticks recorded\n")
            continue
        slices = [t for t in ticks if t["slice"]]
        others = [t for t in ticks if not t["slice"]]
        print(f"all   {fmt_stats(stats([t['ms'] for t in ticks]))}")
        print(f"slice {fmt_stats(stats([t['ms'] for t in slices]))}")
        print(f"other {fmt_stats(stats([t['ms'] for t in others]))}")

        # Every phase, in the probe's tick order (totals marked), mean ms a tick.
        phase_order = [(p, total) for p, total in (summary or {}).get("phase_order", [])]
        seen = {p for t in ticks for p in t["phases"]}
        names = [p for p, _ in phase_order if p in seen] + sorted(seen - {p for p, _ in phase_order})
        totals = {p for p, total in phase_order if total}
        a, s, o = phase_means(ticks, names), phase_means(slices, names), phase_means(others, names)
        print(f"\n{'phase (mean ms a tick; * = a total holding others)':52s} {'all':>8s} {'slice':>8s} {'other':>8s}")
        for p in names:
            if a[p] <= 0.0:
                continue
            print(f"{(p + (' *' if p in totals else '')):52s} {a[p]:8.3f} {s[p]:8.3f} {o[p]:8.3f}")
        if gm:
            gs, _ = gpu_means(slices)
            go, _ = gpu_means(others)
            print(f"\n{'GPU leg (mean over its GPU ticks)':52s} {'all':>8s} {'slice':>8s} {'other':>8s}")
            for k in GPU_KEYS:
                print(f"{k:52s} {gm[k]:8.3f} {(gs or {}).get(k, float('nan')):8.3f} {(go or {}).get(k, float('nan')):8.3f}")
            if "gpu.follow" in a:
                # Weather contains Rain/Begin/SkyTops. Follow contains write_journal.
                # Scatter and leg_wall span multiple rows and are excluded from this sum.
                # GPU-BOOKENDS: submit_map split into finish_enc, submit and map; upload and
                # encode are inside upload_ms, wait inside readback_wait_ms.
                leaves = ("gpu.before", "gpu.audit", "gpu.sources", "gpu.follow", "gpu.rooms", "gpu.weather",
                          "gpu.finish_enc", "gpu.submit", "gpu.map", "gpu.frozen_swap",
                          "gpu.unpack", "gpu.infil_columns", "gpu.mirror", "gpu.seal", "gpu.receipts", "gpu.settle",
                          "Drain", "WaterTable", "Spring", "Outlet")
                gpu_phases = phase_means([t for t in ticks if t["gpu"]], (*leaves, "WaterLeg"))
                accounted = sum(gpu_phases[k] for k in leaves) + gm["upload_ms"] + gm["readback_wait_ms"]
                print(f"{'WaterLeg residual (call boundaries and cleanup)':52s} {gpu_phases['WaterLeg'] - accounted:8.3f}")
            else:
                print(f"{'WaterLeg - leg_wall_ms (unclocked CPU bookkeeping)':52s} {a.get('WaterLeg', 0.0) - gm['leg_wall_ms']:8.3f}")

        print("\n10 slowest ticks (phases >= 0.5 ms, tick order; GPU wait where the GPU ran):")
        for t in sorted(ticks, key=lambda t: t["ms"], reverse=True)[:10]:
            parts = [f"{p} {t['phases'][p]:.1f}" for p in names if t["phases"].get(p, 0.0) >= 0.5]
            wait = f"  wait {t['gpu']['readback_wait_ms']:.1f}" if t["gpu"] else ""
            print(f"  tick {t['tick']}  {t['ms']:.1f} ms  {'slice' if t['slice'] else 'other'}{wait}: " + ", ".join(parts))
        print()


if __name__ == "__main__":
    main()
