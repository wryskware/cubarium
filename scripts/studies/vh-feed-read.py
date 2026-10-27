#!/usr/bin/env python3
"""Read a finished VH-FEED job; no polling or waiting. Stdlib only.
Usage: python3 scripts/studies/vh-feed-read.py [OUTPUT_FOLDER]
"""
import csv
import importlib.util
from pathlib import Path
import sys


def main():
    root = Path(sys.argv[1] if len(sys.argv) > 1 else
                "/home/wrysk/wryskware/cubarium/runs/vh-feed-2026-10-26")
    if not (root / "DONE").exists():
        raise SystemExit("No DONE marker: read this job after it finishes.")
    reader = Path("/home/wrysk/wryskware/cubarium/runs/eco-health-2026-10-25/eco_read.py")
    spec = importlib.util.spec_from_file_location("eco_read", reader)
    eco = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(eco)
    # Use the existing ecosystem reader for populations, litters, deaths and recruitment.
    original = sys.argv
    sys.argv = [str(reader), str(root / "ecology.txt"), str(root)]
    try:
        eco.main()
    finally:
        sys.argv = original
    lines = ["VH-FEED: per-seed first-litter aftermath and second conception window.",
             "Reserve values are pack means (all ages), not individual breeder reserves.",
             "Eligible or gestating in m720–810 corroborates reaching the breeder floor."]
    for (arm, seed), files in sorted(eco.runs_of([root]).items()):
        rows = eco.life(files["life"])
        pups = [r for r in rows if r["lineage"] == eco.VH and r["origin"] == "born"]
        intake = sum(eco.num(r["intake_carrion"]) for r in pups)
        lines.append(f"{arm}/s{seed}: born={len(pups)} lifetime carrion intake={intake:.6f} ou (includes later independence)")
        v = eco.vitals(files["vitals"], eco.VH)
        for minute in (240, 480):
            r = eco.at(v, minute)
            lines.append(f"  m{minute}: mean reserve fraction={r.get('fullness_mean') if r else 'missing'}")
        window = [r for m, r in v.items() if 720 <= m <= 810]
        reached = any(eco.num(r.get("breeding_eligible_n")) > 0 or
                      eco.num(r.get("gestating_or_clutch_n")) > 0 for r in window)
        lines.append(f"  second conception floor: {'reached' if reached else 'not demonstrated'} (window rows={len(window)})")
        paths = {p.parent / "pup_feeds.csv" for p in files["life"]}
        diagnostic = [p for p in paths if p.exists()]
        if not diagnostic:
            lines.append("  dependent kill-site visits/intake: unavailable in baseline binary")
            continue
        # Stage processes have disjoint time ranges. Retries can append a repeated tail:
        # retain only the latest event per (minute, pup) to avoid counting it twice.
        events = {}
        for path in sorted(diagnostic):
            with path.open() as f:
                for r in csv.DictReader(f):
                    events[(r["minute"], r["pup"])] = r
        visits = sum(int(r["visit"]) for r in events.values())
        dependent = sum(float(r["intake_carrion"]) for r in events.values())
        lines.append(f"  dependent support-face visit onsets={visits}; positive carrion stomach changes={dependent:.6f} ou")
        lines.append("  Stomach-rise intake is conservative (simultaneous digestion lowers it); life.csv has exact meal-event intake.")
    text = "\n".join(lines) + "\n"
    (root / "feeding.txt").write_text(text)
    print(text, end="")


if __name__ == "__main__":
    main()
