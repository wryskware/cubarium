#!/usr/bin/env python3
"""Read minute act windows: sim-act-read.py OUT [--roster].

ms/tick and calls/tick match fauna-act. us/body/tick divides by the measured
mean roster of that species (all species for wall scopes). Worker scopes sum
elapsed time across workers. Nested scopes overlap; drive_* belongs to senses.
"""
import argparse
from pathlib import Path
import sys


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("out", type=Path)
    parser.add_argument("--roster", action="store_true", help="print species/lane mean bodies per minute")
    args = parser.parse_args()
    paths = [args.out] if args.out.is_file() else sorted(args.out.rglob("err.log"))
    rows = 0
    print("run\tminute\tspecies\tstage\tms/tick\tcalls/tick\tbodies\tus/body/tick\tus/call")
    for path in paths:
        with path.open() as stream:
            for line in stream:
                roster = line.startswith("fauna-act-roster:")
                if not line.startswith("fauna-act:") and not (args.roster and roster):
                    continue
                row = dict(item.split("=", 1) for item in line.split()[1:])
                name = path.parent.name
                bodies = float(row["bodies"])
                if roster:
                    print(f"{name}\t{row['min']}\t{row['species']}\tlane:{row['lane']}\t-\t-\t{bodies:.3f}\t-\t-")
                    continue
                ms, calls = float(row["ms"]), float(row["calls"])
                per_body = f"{ms * 1000 / bodies:.6f}" if bodies else "-"
                per_call = f"{ms * 1000 / calls:.6f}" if calls else "-"
                print(f"{name}\t{row['min']}\t{row['species']}\t{row['stage']}\t{ms:.6f}\t{calls:.6f}\t{bodies:.3f}\t{per_body}\t{per_call}")
                rows += 1
    if not rows:
        sys.exit("no completed fauna-act windows yet")


if __name__ == "__main__":
    main()
