"""HARVEST-PROBE reader (design/7_Research/harvest-budget-2026-10-19.md §5).

    python3 -I read.py              # table of every arm against its seed's control; writes read.txt
    python3 -I read.py --finish     # writes DONE here once every arm in arms.json has its DONE

Each arm's files live in arms/<arm>/ (a link to its labd task dir): census.csv, harvest.csv, err.log,
run/ (staged checkpoints), DONE. Phases come from arms.json: harvest h0 -> h1 at the rate, light
h1 -> h2 at `light` of it. Calls (budget §3): CRASH when, at the end of the harvest phase, the pathway's
stock or its consumer's intake is below half the control's; RECOVERS when over the light phase the
arm's stock or intake ratio to control rises (or the stock grows on its own).
"""
import csv
import json
import pathlib
import sys

D = pathlib.Path(__file__).resolve().parent
M = json.loads((D / "arms.json").read_text())
H0, H1, H2 = M["h0"], M["h1"], M["h2"]


def finish():
    done = [a["arm"] for a in M["arms"] if (D / "arms" / a["arm"] / "DONE").exists()]
    if len(done) == len(M["arms"]) and not (D / "DONE").exists():
        (D / "DONE").write_text(f"all {len(done)} arms done; read with python3 -I {D}/read.py\n")
    print(f"{len(done)}/{len(M['arms'])} arms done")


def rows(path):
    try:
        with open(path) as f:
            return {int(float(r.get("sim_min") or r.get("minute"))): r for r in csv.DictReader(f)}
    except (OSError, ValueError, TypeError):
        return {}


def at(t, minute, col):
    """The column at `minute`, or the last row before it (an unfinished arm)."""
    keys = [m for m in t if m <= minute]
    if not keys:
        return None
    try:
        return float(t[max(keys)][col])
    except (KeyError, ValueError):
        return None


def last(t):
    return max(t) if t else None


def rate(t, a, b, col):
    """d(col)/dt per hour over [a, b] (clipped to the rows there)."""
    va, vb = at(t, a, col), at(t, b, col)
    end = min(b, last(t) or a)
    if va is None or vb is None or end <= a:
        return None
    return (vb - va) / ((end - a) / 60)


def summed(t, a, b, col):
    return sum(float(r[col]) for m, r in t.items() if a < m <= b and r.get(col) not in (None, ""))


# The pathway's stock (from census `c` or harvest `h` rows) and its consumer's intake column (a census
# cumulative, read as a rate).
PATH = {
    "fruit": dict(stock=lambda c, h, m: None if at(c, m, "lantern_fruit") is None else at(c, m, "lantern_fruit") + at(c, m, "vine_fruit"),
                  intake="fruit_eaten_seedporter", who="seedporter fruit/h",
                  extra=[("SP n", "c", "founders_seedporter"), ("SP body", "c", "body_seedporter"),
                         ("SP starved", "c", "starved_seedporter"), ("SP larva", "c", "larva_eaten_seedporter")]),
    "fell": dict(stock=lambda c, h, m: at(c, m, "crowned_vaulttrees"),
                 intake="ls_foliage_bites_vaulttree", who="LS vaulttree bites/h",
                 extra=[("vt stands", "c", "stands_vaulttree"), ("vt foliage", "h", "vt_foliage"),
                        ("colonies", "c", "colonies"), ("host lost", "c", "colony_died_host_lost"),
                        ("larva host died", "c", "larva_died_host"), ("LS n", "c", "founders_loftstrider")]),
    "hunt": dict(stock=lambda c, h, m: at(h, m, "adults_frondgrazer"),
                 intake="kills_chorister_frondgrazer", who="VH grazer kills/h",
                 extra=[("FG n", "h", "n_frondgrazer"), ("VH kills SP", "c", "kills_chorister_seedporter"),
                        ("VH carrion", "c", "carrion_eaten_chorister"), ("VH n", "c", "founders_chorister")]),
}


def fmt(x, nd=3):
    return "-" if x is None else f"{x:.{nd}g}"


def ratio(x, y):
    return None if x is None or y in (None, 0) else x / y


def read():
    data = {a["arm"]: (rows(D / "arms" / a["arm"] / "census.csv"), rows(D / "arms" / a["arm"] / "harvest.csv"))
            for a in M["arms"]}
    out = []
    p = out.append
    p(f"HARVEST-PROBE read: harvest m{H0}-m{H1}, light ({M['light']} of the rate) m{H1}-m{H2}")
    p("residuals (max |rel|) and progress per arm:")
    for a in M["arms"]:
        c, h = data[a["arm"]]
        res = [abs(float(r[k])) for r in list(c.values()) for k in ("residual", "flora_res_organic") if r.get(k)]
        res += [abs(float(r[k])) for r in list(h.values()) for k in ("flora_res", "fauna_res") if r.get(k)]
        done = (D / "arms" / a["arm"] / "DONE").exists()
        p(f"  {a['arm']:<16} last m{last(c)} {'DONE' if done else 'running/absent'} max residual {fmt(max(res) if res else None)}")
    for path, spec in PATH.items():
        p("")
        p(f"== {path}: stock, {spec['who']}, ratio to control (r); taken and shortfall in the harvest phase")
        for seed in sorted({a["seed"] for a in M["arms"]}):
            ctl = data.get(f"control-s{seed}", ({}, {}))
            cs = {m: spec["stock"](ctl[0], ctl[1], m) for m in (H0, H1, H2)}
            ci = (rate(ctl[0], H0, H1, spec["intake"]), rate(ctl[0], H1, H2, spec["intake"]))
            p(f" seed {seed} control: stock m{H0} {fmt(cs[H0])} m{H1} {fmt(cs[H1])} m{H2} {fmt(cs[H2])}; "
              f"intake {fmt(ci[0])} / {fmt(ci[1])}")
            for a in [a for a in M["arms"] if a["path"] == path and a["seed"] == seed]:
                c, h = data[a["arm"]]
                if not c:
                    p(f"  {a['arm']:<14} rate {a['rate']:>4}: no rows yet")
                    continue
                s = {m: spec["stock"](c, h, m) for m in (H0, H1, H2)}
                i = (rate(c, H0, H1, spec["intake"]), rate(c, H1, H2, spec["intake"]))
                rs = (ratio(s[H1], cs[H1]), ratio(s[H2], cs[H2]))
                ri = (ratio(i[0], ci[0]), ratio(i[1], ci[1]))
                taken = (summed(h, H0 - 1, H1, "take_n"), summed(h, H0 - 1, H1, "take_organic"), summed(h, H0 - 1, H1, "take_short"))
                crash = any(x is not None and x < 0.5 for x in (rs[0], ri[0]))
                rec = any(x1 is not None and x0 is not None and x1 > x0 for x0, x1 in (rs, ri)) or (
                    s[H2] is not None and s[H1] is not None and s[H2] > s[H1])
                call = ("CRASH" if crash else "no crash") + (", recovers" if rec else ", no recovery yet")
                p(f"  {a['arm']:<14} rate {a['rate']:>4}: stock {fmt(s[H0])} -> {fmt(s[H1])} (r {fmt(rs[0], 2)}) -> {fmt(s[H2])} (r {fmt(rs[1], 2)}); "
                  f"intake {fmt(i[0])} (r {fmt(ri[0], 2)}) / {fmt(i[1])} (r {fmt(ri[1], 2)}); "
                  f"took n {fmt(taken[0])} org {fmt(taken[1])} short {fmt(taken[2])}  [{call}]")
                ex = []
                for label, src, col in spec["extra"]:
                    t, tc = (c, ctl[0]) if src == "c" else (h, ctl[1])
                    ex.append(f"{label} {fmt(at(t, H0, col))}->{fmt(at(t, H1, col))}->{fmt(at(t, H2, col))} (ctl {fmt(at(tc, H2, col))})")
                p("      " + "; ".join(ex))
                gm = (at(h, H0, "ground_mineral"), at(h, H2, "ground_mineral"))
                p(f"      ground mineral {fmt(gm[0], 6)} -> {fmt(gm[1], 6)} (ctl {fmt(at(ctl[1], H2, 'ground_mineral'), 6)})")
    text = "\n".join(out)
    (D / "read.txt").write_text(text + "\n")
    print(text)


if __name__ == "__main__":
    finish() if "--finish" in sys.argv else read()
