#!/usr/bin/env python3
"""Held-out per-intent agreement of two-layer clones, side by side (RECLONE-V3).

    python3 -I scripts/studies/clone_agreement_read.py SUMMARY.json [SUMMARY.json ...]

Each argument is a `two_layer_clone` summary.json (or the directory holding it). One row per
intent: the two-layer top's agreement with the teacher on every held-out teacher record
(`held_out.all_teacher`: the held-out live seed and the held-out scenes) and the label count,
one column pair per summary, in the order given (old clone first, then the new one).
Also prints each summary's world, bodies and training label counts.
"""
import json
import sys
from pathlib import Path


def load(arg):
    p = Path(arg)
    if p.is_dir():
        p = p / "summary.json"
    return p, json.loads(p.read_text())


def main(argv):
    if not argv:
        print(__doc__.strip())
        return 2
    runs = [load(a) for a in argv]
    intents = []
    for _, s in runs:
        for r in s["held_out"]["all_teacher"]:
            if r["intent"] not in intents:
                intents.append(r["intent"])
    for k, (p, s) in enumerate(runs):
        print(f"[{k}] {p}  founder={s.get('founder')} world={s.get('world')} bodies={s.get('bodies')} "
              f"wall={s.get('wall_s', 0) / 60:.0f} min skipped={len(s.get('skipped', []))}")
    print(f"{'intent':18}" + "".join(f"  [{k}] agree  labels" for k in range(len(runs))))
    for i in intents:
        row = f"{i:18}"
        for _, s in runs:
            r = next((r for r in s["held_out"]["all_teacher"] if r["intent"] == i), None)
            a = None if r is None else r.get("agreement_two_layer")
            n = "-" if r is None else r.get("labels")
            row += f"  {'-' if a is None else f'{a:.2f}':>10} {n:>7}"
        print(row)
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
