#!/usr/bin/env python3
"""CHOICE-PROBE read (design/handoffs/choice-probe-2026-10-15.md).

    python3 -I scripts/studies/choice_probe_read.py DIR [DIR ...] [--score judge|teacher|own]
        [--z 2] [--temps 1,2,4,inf] [--by-situation]

Each DIR is a probe's output (it holds forks.jsonl; a lab job dir is searched for it). Per
lineage and horizon it prints:

- spread: best - worst forced intent, and best forced - baseline, mean and median, beside
  the noise floor. The floor is the spread of same-choice outcomes in one fork (the
  baseline and its perturbed copies): sigma is their pooled standard deviation, and a gap
  between two single branches "beats the floor" when it exceeds z * sigma * sqrt(2) (z = 2 by
  default; never below --min-floor, float rounding). |perturbed - baseline| percentiles are
  printed too.
- beats: the share of decisions where some other intent beats the clone's own choice (its
  argmax, forced) by more than the floor, the mean margin when it does, and the clone's
  probability on that better intent (how often today's learner would even try it).
- null references: what noise alone would give with the same number of forced arms: the
  expected best - worst range (d2(k) * sigma) and the share "beating" the floor
  (1 - Phi(z)^(k-1), alternatives treated as independent).
- carriers: which intents are the better alternative, and (--by-situation) the gaps by the
  focal body's held intent at the fork.
- pg: the decisions a policy-gradient step needs for half its gradient to be signal,
  N = mean tr Var(g) / mean |E g|^2 over decisions, where g = (Q_a + eps - V)(e_a - pi) is
  the score-function gradient on the intent logits with a ~ pi, Q the forced branches'
  outcomes, V = sum pi Q (an ideal baseline) and eps the floor's noise (sigma^2). Optimistic:
  it assumes every decision's signal points the same way and the value baseline is perfect.
  Printed at the clone's own distribution (temperature x1) and at higher exploration
  (pi^(1/T) renormalised over the valid intents), with each level's mean entropy.

With force_hold_s set (HUNT-HOLD: a forced intent kept that long unless released), one more
header line gives the forced arms' holds (median, p90; "inf" held to the branch's end) and
how many locks were released early, so the read shows the choices were kept.

Reproduction lines: repeat - baseline (the same bytes run twice) and the trunk-vs-branch gap
of the fork decision's probabilities (how lossless a save is).
"""

import argparse
import json
import math
import statistics
import sys
from collections import defaultdict
from pathlib import Path


def find(dirs):
    for d in dirs:
        p = Path(d)
        if p.is_file():
            yield p
            continue
        hits = sorted(p.rglob("forks.jsonl"))
        if not hits:
            print(f"# no forks.jsonl under {p}", file=sys.stderr)
        yield from hits


def pct(xs, q):
    if not xs:
        return float("nan")
    xs = sorted(xs)
    i = min(len(xs) - 1, max(0, int(round(q * (len(xs) - 1)))))
    return xs[i]


def mean(xs):
    return sum(xs) / len(xs) if xs else float("nan")


def entropy(p):
    return -sum(x * math.log(x) for x in p if x > 0)


def tempered(p, t):
    if t == math.inf:
        n = sum(1 for x in p if x > 0)
        return [1.0 / n if x > 0 else 0.0 for x in p]
    w = [x ** (1.0 / t) if x > 0 else 0.0 for x in p]
    s = sum(w)
    return [x / s for x in w]


# Expected range of k independent standard normals (d2), for the noise-only reference.
D2 = {2: 1.128, 3: 1.693, 4: 2.059, 5: 2.326, 6: 2.534, 7: 2.704, 8: 2.847, 9: 2.970, 10: 3.078,
      11: 3.173, 12: 3.258, 13: 3.336, 14: 3.407}


def phi(x):
    return 0.5 * (1 + math.erf(x / math.sqrt(2)))


def pg_terms(pi, q, noise):
    """(tr Var g, |E g|^2) for one decision: pi over the forced intents, q their outcomes."""
    v = sum(p * x for p, x in zip(pi, q))
    a = [x - v for x in q]
    g2 = sum((p * ai) ** 2 for p, ai in zip(pi, a))
    s2 = sum(p * p for p in pi)
    e = sum(p * (ai * ai + noise) * (1 - 2 * p + s2) for p, ai in zip(pi, a))
    return e - g2, g2


def fmt(x, w=9):
    if x is None or (isinstance(x, float) and math.isnan(x)):
        return "-".rjust(w)
    if isinstance(x, float) and math.isinf(x):
        return "inf".rjust(w)
    return f"{x:{w}.3g}"


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("dirs", nargs="+")
    ap.add_argument("--score", default="judge", choices=["judge", "teacher", "own", "lineage_judge"])
    ap.add_argument("--z", type=float, default=2.0)
    ap.add_argument("--min-floor", type=float, default=1e-9,
                    help="the floor never drops below this (body references): float rounding, when no perturbed branch diverged")
    ap.add_argument("--temps", default="1,2,4,inf")
    ap.add_argument("--by-situation", action="store_true")
    args = ap.parse_args()
    temps = [math.inf if t == "inf" else float(t) for t in args.temps.split(",")]

    forks = defaultdict(list)
    for path in find(args.dirs):
        for line in open(path):
            line = line.strip()
            if line:
                forks[json.loads(line)["lineage"]].append(json.loads(line))
    if not forks:
        sys.exit("no forks")

    for lineage, rows in sorted(forks.items()):
        name = "veilhound" if lineage == "chorister" else lineage
        menu = rows[0]["menu"]
        horizons = sorted({h for r in rows for h in r["horizons_s"]})
        errors = sum(len(r["errors"]) for r in rows)
        print(f"\n=== {name}: {len(rows)} decisions over {len({r['start'] for r in rows})} starts; "
              f"score = {args.score}; branch errors {errors}")
        # Reproduction and the fork decision.
        rep, gaps, live, held_s, forced_ok, forced_n = [], [], 0, [], 0, 0
        ent = []
        lock_s = max((r.get("force_hold_s", 0.0) for r in rows), default=0.0)
        kept, released = [], []
        for r in rows:
            b = {(x["arm"], x.get("k")): x for x in r["branches"]}
            base = b.get(("baseline", None))
            if base and ("repeat", None) in b:
                rep.append(max(abs(x - y) for x, y in zip(b[("repeat", None)][args.score], base[args.score])))
            gaps += [x["trunk_probs_gap"] for x in r["branches"] if x.get("trunk_probs_gap") is not None]
            d = (base or {}).get("decision") or r["trunk"]
            if d["held_before"] is None or d["hold_age_s"] + 1e-9 >= r["hold_s"]:
                live += 1
            ent.append(entropy([p for p in d["probs"] if p > 0]))
            for x in r["branches"]:
                if x["arm"] == "forced":
                    forced_n += 1
                    forced_ok += bool(x.get("forced_held"))
                    if d["argmax"] != x["k"]:
                        held_s.append(x["held_s"] if x["held_s"] is not None else math.inf)
                    if x.get("forced_held"):
                        kept.append(x["held_s"] if x["held_s"] is not None else math.inf)
                        if x.get("lock_released_s") is not None:
                            released.append(x["lock_released_s"])
        print(f"reproduction: repeat-baseline max |d| {fmt(max(rep) if rep else None)} over {len(rep)} repeats; "
              f"trunk-vs-branch decision probs gap max {fmt(max(gaps) if gaps else None)}")
        print(f"decisions: clone entropy mean {mean(ent):.3f} nats; {live / len(rows):.0%} past the hold "
              f"(a proposal could act); forced intent held after its decision {forced_ok}/{forced_n}; "
              f"a non-argmax forced intent lasted median {fmt(pct(held_s, 0.5), 4).strip()} s "
              f"(p90 {fmt(pct(held_s, 0.9), 4).strip()} s)")
        if lock_s > 0:
            print(f"held force: lock {lock_s:g} s; forced holds median {fmt(pct(kept, 0.5), 4).strip()} s "
                  f"(p90 {fmt(pct(kept, 0.9), 4).strip()} s) over {len(kept)} forced arms; "
                  f"{len(released)} locks released early (median at {fmt(pct(released, 0.5), 4).strip()} s)")
        print(f"\n{'horizon':>8} {'n':>4} {'sigma':>9} {'floor':>9} {'|P-B|50':>9} {'|P-B|90':>9} "
              f"{'best-worst':>10} {'(median)':>9} {'null rng':>9} {'best-base':>9} {'(median)':>9} {'beats':>6} {'null':>5} "
              f"{'margin':>9} {'p(better)':>9} " + " ".join(f"N@T{'inf' if t == math.inf else f'{t:g}'}".rjust(9) for t in temps))
        carriers = defaultdict(lambda: defaultdict(int))
        situ = defaultdict(lambda: defaultdict(list))
        ent_t = {t: [] for t in temps}
        for hz in horizons:
            same_var, pb = [], []
            spreads, best_base, beats, margins, pbetter = [], [], [], [], []
            per_dec = []
            for r in rows:
                if hz not in r["horizons_s"]:
                    continue
                i = r["horizons_s"].index(hz)
                b = {(x["arm"], x.get("k")): x for x in r["branches"]}
                base = b.get(("baseline", None))
                if base is None:
                    continue
                d = base.get("decision") or r["trunk"]
                # The repeat is the reproduction check, not a noise sample.
                same = [base[args.score][i]] + [x[args.score][i] for x in r["branches"] if x["arm"] == "perturbed"]
                if len(same) > 1:
                    same_var.append(statistics.variance(same))
                pb += [abs(x[args.score][i] - base[args.score][i]) for x in r["branches"] if x["arm"] == "perturbed"]
                forced = {x["k"]: x[args.score][i] for x in r["branches"] if x["arm"] == "forced" and x.get("forced_held")}
                if len(forced) < 2:
                    continue
                spreads.append(max(forced.values()) - min(forced.values()))
                best_base.append(max(forced.values()) - base[args.score][i])
                per_dec.append((r, d, forced))
            sigma = math.sqrt(mean(same_var)) if same_var else float("nan")
            floor = max(args.z * sigma * math.sqrt(2), args.min_floor)
            n_t = {t: [] for t in temps}
            null_rng = mean([D2.get(len(f), 3.4) * sigma for _, _, f in per_dec])
            null_beat = mean([1 - phi(args.z) ** (len(f) - 1) for _, _, f in per_dec])
            for r, d, forced in per_dec:
                c = d["argmax"]
                if c in forced:
                    alt = {k: v for k, v in forced.items() if k != c}
                    k_best = max(alt, key=alt.get)
                    gap = alt[k_best] - forced[c]
                    ok = gap > floor
                    beats.append(ok)
                    if ok:
                        margins.append(gap)
                        pbetter.append(d["probs"][k_best])
                        carriers[hz][menu[k_best]] += 1
                    situ[hz][r["situation"]["held_name"]].append((max(forced.values()) - min(forced.values()), ok))
                ks = sorted(forced)
                pi = [d["probs"][k] for k in ks]
                s = sum(pi)
                if s <= 0:
                    continue
                pi = [p / s for p in pi]
                q = [forced[k] for k in ks]
                for t in temps:
                    pt = tempered(pi, t)
                    n_t[t].append(pg_terms(pt, q, sigma * sigma if sigma == sigma else 0.0))
                    if hz == horizons[0]:
                        ent_t[t].append(entropy(pt))
            cols = []
            for t in temps:
                v = mean([x[0] for x in n_t[t]])
                g = mean([x[1] for x in n_t[t]])
                cols.append(v / g if g and g > 0 else float("inf"))
            print(f"{hz:>7g}s {len(per_dec):>4} {fmt(sigma)} {fmt(floor)} {fmt(pct(pb, 0.5))} {fmt(pct(pb, 0.9))} "
                  f"{fmt(mean(spreads), 10)} {fmt(pct(spreads, 0.5))} {fmt(null_rng)} {fmt(mean(best_base))} {fmt(pct(best_base, 0.5))} "
                  f"{(mean(beats) if beats else float('nan')):>6.0%} {(null_beat if per_dec else float('nan')):>5.0%} "
                  f"{fmt(mean(margins))} {fmt(mean(pbetter))} "
                  + " ".join(fmt(x) for x in cols))
        print("exploration levels (temperature on the clone's intent distribution over the valid intents): "
              + ", ".join(f"T{'inf' if t == math.inf else f'{t:g}'} H={mean(ent_t[t]):.2f}" for t in temps))
        print("better alternatives beating the clone's choice past the floor, by intent:")
        for hz in horizons:
            c = carriers.get(hz)
            if c:
                print(f"  {hz:>5g}s " + ", ".join(f"{k} {n}" for k, n in sorted(c.items(), key=lambda kv: -kv[1])))
        if args.by_situation:
            print("by the focal body's held intent at the fork (n, mean best-worst, share beating the clone):")
            for hz in horizons:
                s = situ.get(hz, {})
                print(f"  {hz:>5g}s " + "; ".join(
                    f"{k} n={len(v)} spread={mean([x[0] for x in v]):.3g} beats={mean([x[1] for x in v]):.0%}"
                    for k, v in sorted(s.items(), key=lambda kv: -len(kv[1]))))


if __name__ == "__main__":
    main()
