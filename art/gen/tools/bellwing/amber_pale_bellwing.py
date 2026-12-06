#!/usr/bin/env python3
"""BELLWING-AMBER-PALE: the clear amber pigment's half-way steps go through PALE GOLD, not green.
Options only; no look is chosen here.

    python3 amber_pale_bellwing.py           # sheet + two .glb files
    python3 amber_pale_bellwing.py --table   # print the colour tables (markdown) and the step check

Owner's reading (2026-12-05): cyan is what NO pigment looks like, not a pigment, so a part-fed
animal must never show a third colour. Same blush-lip parts and the clear amber end (row 2a of
bellwing-amber-sheet.png, lip #FFB341) from amber_bellwing.py; the magenta scale is unchanged.

Two readings of "through pale gold", per part, in OKLCH / Oklab:
  pale  (row 3)  the part's no-pigment colour loses its chroma (hue kept) while it lightens, to a
                 near-white at p = PZ; from there the hue is gold (h 88) and the chroma builds while
                 the lightness and hue walk down to the amber end. Green hues are only crossed at
                 zero chroma.
  over  (row 4)  the no-pigment colour pales out by p = 0.4 to a pale neutral-cool tone (the hue of
                 the amber's complement, a faint blue, so a straight Oklab mix with amber passes
                 through neutral and never green); the amber is laid over it in Oklab with weight
                 p ** 0.85 from the start.
Mixed diet: magenta and amber colours combined part by part; the hue turns from the magenta side
toward amber through red (never through green), weighted by each side's chroma (a weak, pale tint
moves the hue little); lightness and chroma share mix linearly. Half fed = magenta's own 0.5 colour
combined with row 3's 0.5 colour. The vane film follows the magenta blend for both pigments (its
full-pigment stops are the same for both). Plain Python; no window, no GPU.
"""
from __future__ import annotations

import math
import os
import random
import sys

import numpy as np
from PIL import Image, ImageDraw

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import amber_bellwing as A  # noqa: E402
import blush_bellwing as BL  # noqa: E402
import build_bellwing as B  # noqa: E402
import palette_bellwing as P  # noqa: E402
import recolour_bellwing as R  # noqa: E402

GROUND = A.GROUND
END0, MAG, AMB = A.END0, A.MAG, A.ENDS["clear"]
STEPS = (0.0, 0.25, 0.5, 0.75, 1.0)

PZ = 0.375         # pale: the colourless point
H_GOLD = 88.0      # pale: the hue the amber starts from (gold, short of yellow-green)
L_PALE_MIN, L_PALE_LIFT, L_PALE_MAX = 0.90, 0.05, 0.95
CYAN_EASE = 0.5    # pale: chroma share = (1 - t) ** CYAN_EASE before the colourless point
GOLD_EASE = 0.45   # pale: chroma share = t ** GOLD_EASE after the colourless point
OVER_FADE = 0.4    # over: no-pigment colour gone by here
OVER_NEUTRAL_C = 0.015
OVER_W = 0.85      # over: amber weight = p ** OVER_W


def share(L, C, h):
    return min(C / max(BL.cmax(L, h), 1e-6), 1.0)


def l_pale(a, b):
    return min(L_PALE_MAX, max(L_PALE_MIN, max(a[0], b[0]) + L_PALE_LIFT))


def pale_path(a, b, p, dip=0.0):
    L0, C0, h0 = a
    L1, C1, h1 = b
    Lw = l_pale(a, b)
    if p <= PZ:
        t = p / PZ
        L = L0 + (Lw - L0) * t
        return L, share(L0, C0, h0) * (1 - t) ** CYAN_EASE * BL.cmax(L, h0), h0
    t = (p - PZ) / (1 - PZ)
    L = Lw + (L1 - Lw) * t
    dh = ((h1 - H_GOLD + 180) % 360) - 180
    h = (H_GOLD + dh * t) % 360
    return L, share(L1, C1, h1) * t ** GOLD_EASE * BL.cmax(L, h), h


def lab(L, C, h):
    return np.array([L, C * math.cos(math.radians(h)), C * math.sin(math.radians(h))])


def lch(v):
    L, a, b = v
    return float(L), float(math.hypot(a, b)), math.degrees(math.atan2(b, a)) % 360


def over_parts(a, b, p):
    """(base lch, amber weight, cyan share left) for row 4."""
    L0, C0, h0 = a
    s = min(p / OVER_FADE, 1.0)
    Lw = l_pale(a, b)
    L = L0 + (Lw - L0) * s ** 0.5               # lightens early, so the pale point is light, not grey
    hc = (b[2] + 180) % 360
    dh = ((hc - h0 + 180) % 360) - 180
    h = (h0 + dh * min(1.0, 2 * s)) % 360
    C = share(L0, C0, h0) * (1 - s) * BL.cmax(L, h) + OVER_NEUTRAL_C * s
    return (L, C, h), p ** OVER_W, 1 - s


def over_path(a, b, p, dip=0.0):
    base, w, _ = over_parts(a, b, p)
    _, C, h = lch((1 - w) * lab(*base) + w * lab(*b))
    L = base[0] + (b[0] - base[0]) * w * w        # stays light until the amber is strong
    if h <= 110:                                  # amber side: at least the amber's own share at weight w
        C = max(C, w * share(*b) * BL.cmax(L, h))
    return L, min(C, BL.cmax(L, h)), h


def mix_lch(m, a, s):
    """Magenta-side colour m with amber-side colour a, amber share s."""
    if m == a:
        return m
    Lm, Cm, hm = m
    La, Ca, ha = a
    short = ((ha - hm + 180) % 360) - 180
    dh = short if abs(short) < 60 else (ha - hm) % 360     # through red, never through green
    wa, wm = s * Ca, (1 - s) * Cm
    f = wa / max(wa + wm, 1e-9)
    h = (hm + dh * f) % 360
    L = Lm + (La - Lm) * s
    r = share(Lm, Cm, hm) + (share(La, Ca, ha) - share(Lm, Cm, hm)) * s
    return L, r * BL.cmax(L, h), h


def path_palette(fn, p):
    body = {}
    for n in END0["body"]:
        c0, c1 = END0["body"][n], AMB["body"][n]
        body[n] = c0 if c0 == c1 else fn(c0, c1, p)
    return body, BL.palette_at("blush-lip", p)[1]


def magenta(p):
    return A.pigment("magenta", p)


def pale(p):
    return path_palette(pale_path, p)


def over(p):
    return path_palette(over_path, p)


def old(p):
    return A.pigment("clear", p)


def mixed(total, s):
    if total >= 1.0:
        mb, mf = MAG["body"], MAG["film"]
        ab = AMB["body"]
    else:
        mb, mf = magenta(total)
        ab, _ = pale(total)
    return {n: mix_lch(mb[n], ab[n], s) for n in mb}, list(mf)


# ---------------------------------------------------------------- the step check

def flags(L, C, h):
    out = []
    if 100 <= h <= 170 and C >= 0.03:
        out.append("green")
    if 270 <= h <= 330 and C >= 0.04:
        out.append("violet")
    if C < 0.035 and L < 0.80:
        out.append("grey")
    if 25 <= h <= 95 and C < 0.09 and L < 0.86:
        out.append("tan")
    return out


def hex_lch(hx):
    """Back from the shown hex (after the gamut clip) to OKLCH."""
    rgb = np.array([int(hx[i:i + 2], 16) for i in (1, 3, 5)]) / 255.0
    lin = np.where(rgb <= 0.04045, rgb / 12.92, ((rgb + 0.055) / 1.055) ** 2.4)
    m1 = np.array([[0.4122214708, 0.5363325363, 0.0514459929], [0.2119034982, 0.6806995451, 0.1073969566],
                   [0.0883024619, 0.2817188376, 0.6299787005]])
    m2 = np.array([[0.2104542553, 0.7936177850, -0.0040720468], [1.9779984951, -2.4285922050, 0.4505937099],
                   [0.0259040371, 0.7827717662, -0.8086757660]])
    return lch(m2 @ np.cbrt(m1 @ lin))


def pixel_flags(small):
    """Count game-size pixels (not ground) by flag."""
    arr = np.asarray(small).reshape(-1, 3)
    counts = {"green": 0, "violet": 0, "grey": 0, "tan": 0}
    for px in arr:
        if tuple(px) == tuple(GROUND):
            continue
        L, C, h = hex_lch("#%02X%02X%02X" % tuple(int(v) for v in px))
        for f in flags(L, C, h):
            counts[f] += 1
    return counts


# ---------------------------------------------------------------- rows

def pct(x):
    return f"{round(100 * x)}%"


def pale_note(p):
    if p == 0:
        return "no pigment"
    if p <= PZ:
        return f"cyan {pct((1 - p / PZ) ** CYAN_EASE)} left"
    return f"gold {pct(((p - PZ) / (1 - PZ)) ** GOLD_EASE)}"


def over_note(p):
    if p == 0:
        return "no pigment"
    _, w, left = over_parts(END0["body"]["rim-lip"], AMB["body"]["rim-lip"], p)
    return f"cyan {pct(left)} + amber {pct(w)}"


ROWS = [
    ("magenta\n(bloomcrown)\nas picked", [(f"pigment {p:g}", "", magenta, (p,)) for p in STEPS]),
    ("amber, old path\n(through green)", [(f"pigment {p:g}", "", old, (p,)) for p in STEPS]),
    ("amber through\npale gold", [(f"pigment {p:g}", pale_note(p), pale, (p,)) for p in STEPS]),
    ("amber laid over\na paling cyan", [(f"pigment {p:g}", over_note(p), over, (p,)) for p in STEPS]),
    ("mixed diet\nfull pigment", [(f"mag:amb {r}", "total 1", mixed, (1.0, s))
                                   for r, s in (("75:25", 0.25), ("50:50", 0.5), ("25:75", 0.75))]),
    ("mixed diet\nhalf fed", [(f"mag:amb {r}", "total 0.5, amber row 3", mixed, (0.5, s))
                               for r, s in (("75:25", 0.25), ("50:50", 0.5), ("25:75", 0.75))]),
]

MT, GT = A.MT, A.GT

MEADOW = [
    ("cyan young", pale, (0.0,)), ("cyan young", pale, (0.0,)), ("amber 0.25", pale, (0.25,)),
    ("amber 0.5", pale, (0.5,)), ("amber 0.75", pale, (0.75,)), ("amber 1", pale, (1.0,)),
    ("amber 1", pale, (1.0,)), ("magenta 0.5", magenta, (0.5,)), ("magenta 1", magenta, (1.0,)),
    ("mix 50:50", mixed, (1.0, 0.5)), ("mix 25:75", mixed, (1.0, 0.75)), ("half fed 50:50", mixed, (0.5, 0.5)),
]


def meadow(xyz, rgb_of, centre, w_px, h_px):
    rng = random.Random(20261206)
    acc = np.zeros((h_px, w_px, 3)) + np.asarray(GROUND, float)
    who = list(range(12))
    rng.shuffle(who)
    spots, gap, tries = [], 34.0, 0
    while len(spots) < 12:
        x, y = rng.randint(4, w_px - 34), rng.randint(2, h_px - 36)
        if all((x - a) ** 2 + (y - b) ** 2 > gap ** 2 for a, b in spots):
            spots.append((x, y))
        tries += 1
        if tries % 2000 == 0:
            spots, gap = [], gap - 1
    placed = []
    for (x, y), wi in sorted(zip(spots, who), key=lambda t: t[0][1]):
        lab_, kind, args = MEADOW[wi]
        az = rng.uniform(0, 360)
        off = (rng.uniform(-8, 8), rng.uniform(-8, 8))
        img, cov = A.tile45(xyz, rgb_of(kind, args), az, centre, off)
        th, tw = cov.shape
        sub = acc[y:y + th, x:x + tw]
        sub[:] = img * cov[..., None] + sub * (1 - cov[..., None])
        placed.append((x, y, tw, th, lab_))
    small = Image.fromarray(np.clip(acc + 0.5, 0, 255).astype(np.uint8))
    big = small.resize((w_px * 8, h_px * 8), Image.NEAREST)
    canvas = Image.new("RGB", (big.width, big.height + 40), GROUND)
    canvas.paste(big, (0, 0))
    d = ImageDraw.Draw(canvas)
    for x, y, tw, th, lab_ in placed:
        d.text(((x + tw / 2) * 8, min((y + th) * 8 - 6, big.height + 4)), lab_, font=B.font(28),
               fill=(235, 238, 255), anchor="ma", stroke_width=3, stroke_fill=GROUND)
    return canvas


def sheet(cells, games, mead, path):
    head, left = 240, 470
    cw = MT + 50
    W = max(left + 5 * cw + 20, mead.width + 60)
    ch = 50 + 40 + MT + 44 + GT + 30
    mh = 120
    H = head + 60 + len(ROWS) * ch + mh + mead.height + 30
    im = Image.new("RGB", (W, H), GROUND)
    d = ImageDraw.Draw(im)
    d.rectangle([0, 0, W, head], fill=(30, 24, 92))
    d.text((28, 14), "bellwing  ·  amber through pale gold, not green", font=B.font(84), fill=(235, 238, 255))
    d.multiline_text((28, 118),
                     "clear amber (lip #FFB341)  ·  blush-lip way, bell stays cobalt  ·  options, none chosen  ·  game camera, 45 degrees down\n"
                     "each cell: the model large (2 px a model voxel), below it game size (10 px a 125 mm game voxel, averaged, 8x)  ·  ground (20, 12, 48)\n"
                     "cyan = no pigment: it pales out as amber comes in (rows 3, 4)  ·  mixes turn magenta -> amber through red, never green",
                     font=B.font(28), fill=(150, 200, 255), spacing=8)
    y = head + 60
    for r, (name, cols) in enumerate(ROWS):
        d.line([(16, y), (W - 16, y)], fill=(52, 42, 112), width=3)
        d.multiline_text((24, y + 40), name, font=B.font(46), fill=(235, 238, 255), spacing=10)
        for i, (lab_, note, _, _) in enumerate(cols):
            x0 = left + i * cw
            d.text((x0 + MT // 2, y + 26), lab_, font=B.font(42), fill=(235, 238, 255), anchor="mm")
            if note:
                d.text((x0 + MT // 2, y + 66), note, font=B.font(28), fill=(150, 200, 255), anchor="mm")
            im.paste(cells[r][i], (x0, y + 90))
            d.text((x0 + MT // 2, y + 90 + MT + 22), "game size", font=B.font(26), fill=(170, 175, 230), anchor="mm")
            im.paste(games[r][i], (x0 + (MT - GT) // 2, y + 90 + MT + 44))
        y += ch
    d.rectangle([0, y, W, y + mh - 16], fill=(30, 24, 92))
    d.text((28, y + 8), "a meadow", font=B.font(60), fill=(235, 238, 255))
    d.text((28, y + 76), "twelve bellwings at game size, game camera 45 degrees down, mixed headings; amber on row 3's path",
           font=B.font(28), fill=(150, 200, 255))
    y += mh
    im.paste(mead, ((W - mead.width) // 2, y))
    im.save(path)
    return im.size


# ---------------------------------------------------------------- tables

def table():
    parts = [n for n in P.USE if END0["body"][n] != AMB["body"][n] or END0["body"][n] != MAG["body"][n]]
    out = []
    for title, fn in (("amber through pale gold (row 3)", pale), ("amber laid over a paling cyan (row 4)", over)):
        out += [f"**{title}**", "", "| part | 0 | 0.25 | 0.5 | 0.75 | 1 |", "|---|---|---|---|---|---|"]
        for n in parts:
            out.append(f"| {P.USE[n]} | " + " | ".join(BL.hx(fn(p)[0][n]) for p in STEPS) + " |")
        out.append("")
    out += ["**mixed diet** (magenta:amber)", "",
            "| part | full 75:25 | full 50:50 | full 25:75 | half 75:25 | half 50:50 | half 25:75 |",
            "|---|---|---|---|---|---|---|"]
    pals = [mixed(t, s)[0] for t in (1.0, 0.5) for s in (0.25, 0.5, 0.75)]
    for n in parts:
        out.append(f"| {P.USE[n]} | " + " | ".join(BL.hx(b[n]) for b in pals) + " |")
    return "\n".join(out)


def check():
    """Flag every listed part at every step from its shown hex."""
    parts = [n for n in P.USE if END0["body"][n] != AMB["body"][n]]
    rows = []
    for title, fn, args in ([("pale", pale, (p,)) for p in STEPS] + [("over", over, (p,)) for p in STEPS]
                            + [("old", old, (p,)) for p in STEPS]
                            + [("mix", mixed, (t, s)) for t in (1.0, 0.5) for s in (0.25, 0.5, 0.75)]):
        body = fn(*args)[0]
        bad = []
        for n in parts:
            f = flags(*hex_lch(BL.hx(body[n])))
            if f:
                bad.append(f"{n}:{'/'.join(f)}")
        rows.append(f"{title} {args}: " + (", ".join(bad) if bad else "clean"))
    return "\n".join(rows)


def main():
    if "--table" in sys.argv:
        print(table())
        print()
        print(check())
        return
    xyz, mats, _pieces, rim_y = B.build("hovering")
    vc = R.vane_coords(xyz, mats, rim_y)
    centre = (xyz.min(axis=0) + xyz.max(axis=0) + 1) / 2
    memo = {}

    def hexes_of(kind, args):
        key = (kind.__name__, args)
        if key not in memo:
            memo[key] = A.colour(xyz, mats, vc, *kind(*args))
        return memo[key]

    def rgb_of(kind, args):
        return R.rgb_of(hexes_of(kind, args))

    for name, args in (("bellwing-amber-pale-050-hovering", (0.5,)), ("bellwing-amber-pale-100-hovering", (1.0,))):
        mm, pal = R.as_materials(hexes_of(pale, args))
        quads, size = A.K.write_glb(os.path.join(HERE, name + ".glb"), xyz, mm, pal, B.VOXEL_MM / 1000, name)
        print(name, len(pal), "colours", quads, "rectangles", size, "bytes", flush=True)
    cells, games = [], []
    for name, cols in ROWS:
        row_c, row_g = [], []
        for lab_, _, k, a in cols:
            rgb = rgb_of(k, a)
            row_c.append(A.model_view(xyz, rgb, centre))
            big, small = P.game_render(xyz, rgb, A.CAM_AZ, A.CAM_EL, centre)
            row_g.append(big)
            pf = pixel_flags(small)
            print(f"  {name.splitlines()[0]:<18} {lab_:<14} game-size pixels flagged: {pf}", flush=True)
        cells.append(row_c)
        games.append(row_g)
    mead = meadow(xyz, rgb_of, centre, 190, 100)
    print("sheet", sheet(cells, games, mead, os.path.join(HERE, "bellwing-amber-pale-sheet.png")))


if __name__ == "__main__":
    main()
