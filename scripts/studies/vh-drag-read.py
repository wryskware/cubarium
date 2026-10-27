#!/usr/bin/env python3
"""Read a finished VH-DRAG job; no polling or waiting. Stdlib only.
Usage: python3 scripts/studies/vh-drag-read.py [OUTPUT_FOLDER]
Per arm and seed: kills judged at the den's drag radius, due a drag or left too big (with
their mean carrion), drags home, mean metres and seconds; pups' dependent carrion intake and
its share of the Veilhounds' carrion eaten; mean pack reserve at m240 and m480. Columns a
baseline binary lacks are marked unavailable, never zero.
"""
import csv
import importlib.util
from pathlib import Path
import sys

TICK_HZ = 20  # cubarium_voxel::TICK_HZ



def last_rows(paths):
    rows = []
    for p in sorted(paths):
        with p.open() as f:
            rows.extend(csv.DictReader(f))
    rows.sort(key=lambda r: float(r["sim_min"]))
    return rows


def main():
    root = Path(sys.argv[1] if len(sys.argv) > 1 else
                "/home/wrysk/wryskware/cubarium/runs/vh-drag-2026-10-26")
    if not (root / "DONE").exists():
        raise SystemExit("No DONE marker: read this job after it finishes.")
    reader = Path("/home/wrysk/wryskware/cubarium/runs/eco-health-2026-10-25/eco_read.py")
    spec = importlib.util.spec_from_file_location("eco_read", reader)
    eco = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(eco)
    original = sys.argv
    sys.argv = [str(reader), str(root / "ecology.txt"), str(root)]
    try:
        eco.main()
    finally:
        sys.argv = original
    lines = ["VH-DRAG: kills dragged home or left, pup intake and pack reserve, per arm and seed."]
    for (arm, seed), files in sorted(eco.runs_of([root]).items()):
        rows = last_rows(files["census"])
        if not rows:
            lines.append(f"{arm}/s{seed}: no census rows")
            continue
        end = rows[-1]
        lines.append(f"{arm}/s{seed}: through m{float(end['sim_min']):.0f}")
        if "hound_kills_drag" in end:
            g = lambda k: float(end[k])
            home, drag, left = g("hound_kills_home"), g("hound_kills_drag"), g("hound_kills_left")
            judged = home + drag + left
            done = g("hound_drags_home")
            lines.append(f"  kills judged={judged:.0f}: in radius={home:.0f}, due a drag={drag:.0f}"
                         f" (mean carrion {g('hound_kills_drag_organic') / drag if drag else 0:.1f} ou),"
                         f" left too big={left:.0f} (mean carrion {g('hound_kills_left_organic') / left if left else 0:.1f} ou)")
            lines.append(f"  drags home={done:.0f}; metres dragged={g('hound_drag_m'):.1f}"
                         f" (per drag due {g('hound_drag_m') / drag if drag else 0:.2f} m);"
                         f" ticks kill to home={g('hound_drag_ticks'):.0f}"
                         f" (per drag home {g('hound_drag_ticks') / done / TICK_HZ if done else 0:.1f} s)")
        else:
            lines.append("  drag readouts: unavailable in this binary")
        eaten = float(end.get("carrion_eaten_chorister", "nan"))
        paths = {p.parent / "pup_feeds.csv" for p in files["life"]}
        events = {}
        for path in sorted(p for p in paths if p.exists()):
            with path.open() as f:
                for r in csv.DictReader(f):
                    events[(r["minute"], r["pup"])] = r
        pups = sum(float(r["intake_carrion"]) for r in events.values())
        share = pups / eaten if eaten and eaten == eaten else float("nan")
        lines.append(f"  pups' dependent carrion intake={pups:.3f} ou of Veilhound carrion eaten={eaten:.3f} ou (share {share:.3f})")
        v = eco.vitals(files["vitals"], eco.VH)
        for minute in (240, 480):
            r = eco.at(v, minute)
            lines.append(f"  m{minute}: mean pack reserve fraction={r.get('fullness_mean') if r else 'missing'}")
    text = "\n".join(lines) + "\n"
    (root / "drag.txt").write_text(text)
    print(text, end="")


if __name__ == "__main__":
    main()
