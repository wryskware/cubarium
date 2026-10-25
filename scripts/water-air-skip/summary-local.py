#!/usr/bin/env python3
"""PIPES-LOCAL: the timing runs' medians per arm, height and mode.

    summary-local.py RUNS_DIR

Each run's file holds `<mode>-h<height>-<arm>-<n> tick median_ms X` and
`<tag> phase <name> X` lines (water_height_cost). Prints, per mode and height, every metric's
median over the arm's runs (base, main, tip) and both changes against main, then the tall-minus-short cost per arm.
"""
import re
import statistics
import sys
from collections import defaultdict
from pathlib import Path

LINE = re.compile(r"^(sim|water)-h(\d+)-(base|tip|main)-(\d+) (tick median_ms|phase) ?(.*?)\s+([0-9.]+)$")


def main():
    runs = Path(sys.argv[1])
    vals = defaultdict(list)  # (mode, h, arm, metric) -> [ms]
    metrics = defaultdict(list)  # (mode, h) -> ordered metric names
    for f in sorted(runs.glob("*.txt")):
        for line in f.read_text().splitlines():
            m = LINE.match(line.strip())
            if not m:
                continue
            mode, h, arm, _, kind, name, v = m.groups()
            metric = "tick" if kind.startswith("tick") else name.strip()
            key = (mode, int(h))
            if metric not in metrics[key]:
                metrics[key].append(metric)
            vals[(mode, int(h), arm, metric)].append(float(v))

    def med(mode, h, arm, metric):
        v = vals.get((mode, h, arm, metric))
        return statistics.median(v) if v else None

    fmt = lambda x: "    -" if x is None else f"{x:7.3f}"
    for (mode, h), names in sorted(metrics.items()):
        nb = len(vals.get((mode, h, "base", "tick"), []))
        nt = len(vals.get((mode, h, "tip", "tick"), []))
        nm = len(vals.get((mode, h, "main", "tick"), []))
        if (nb, nm, nt) != (3, 3, 3):
            raise ValueError(f"incomplete {mode} h{h}: base/main/tip counts {nb}/{nm}/{nt}")
        print(f"== {mode} h{h}: medians, ms per tick (3 runs per arm)")
        print(f"{'metric':<50} {'base':>7} {'main':>7} {'tip':>7} {'main-base':>9} {'tip-main':>9}")
        for metric in names:
            b, t = med(mode, h, "base", metric), med(mode, h, "tip", metric)
            m = med(mode, h, "main", metric)
            old = None if b is None or m is None else m - b
            new = None if m is None or t is None else t - m
            print(f"{metric:<50} {fmt(b)} {fmt(m)} {fmt(t)} {fmt(old)} {fmt(new)}")
        print()
    for mode in ("sim", "water"):
        for metric in ("tick", "exchange"):
            row = []
            for arm in ("base", "main", "tip"):
                s, t = med(mode, 128, arm, metric), med(mode, 256, arm, metric)
                if s is not None and t is not None:
                    row.append(f"{arm} {s:.3f} -> {t:.3f} (+{t - s:.3f})")
            if row:
                print(f"{mode} {metric} h128 -> h256: " + "; ".join(row))


if __name__ == "__main__":
    main()
