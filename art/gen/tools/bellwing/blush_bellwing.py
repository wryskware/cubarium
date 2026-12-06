#!/usr/bin/env python3
"""BELLWING-BLUSH: the bellwing's colour as one number per animal, 0 (no pigment, cobalt-cyan)
to 1 (full pigment, mix-cobalt-magenta-lip), shown three ways as options for the owner to judge.
None is chosen. Existing palettes and outputs are untouched (palette_bellwing / pair_bellwing are
imported only for their colours and helpers).

    python3 blush_bellwing.py            # sheet + nine .glb files (about a minute)
    python3 blush_bellwing.py --table    # print the colour tables (markdown) and exit

Ways:
  blush-lip    only the parts that differ between the two end palettes blend.
  blush-skirt  blush-lip, and the lower half of the bell warms cobalt -> violet -> magenta.
  blush-spots  blush-lip, and the pale spots and the flare band turn cyan -> hot pink, and more
               spots appear as the number rises; the bell itself stays cobalt.

Blending is in OKLCH: lightness linear (body parts lighter than 0.55 sink a little mid-way), hue the short way round (cyan 200 -> 270 blue-violet ->
340 magenta, never through grey), chroma as a share of the most sRGB allows at that lightness and
hue, so a colour at the screen's limit at both ends stays at the limit in between.
Plain Python; no window, no GPU.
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
import build_bellwing as B  # noqa: E402
import palette_bellwing as P  # noqa: E402
import pair_bellwing as PR  # noqa: E402
import recolour_bellwing as R  # noqa: E402
import voxkit as K  # noqa: E402

GROUND = P.GROUND
END0 = P.PALETTES["cobalt-cyan"]
END1 = PR.MIXES["mix-cobalt-magenta-lip"]
STEPS = (0.0, 0.25, 0.5, 0.75, 1.0)
WAYS = ("blush-lip", "blush-skirt", "blush-spots")
WAY_TEXT = {
    "blush-lip": "lip, underside, flare above the lip, wing roots, vane edges and film blend; bell body stays cobalt",
    "blush-skirt": "as blush-lip, and the lower half of the bell warms cobalt -> violet -> magenta",
    "blush-spots": "as blush-lip, and pale spots and the flare band turn cyan -> hot pink, more spots with the number",
}

# full-pigment ends that the two extra ways use instead of mix-cobalt-magenta-lip's colour
SKIRT_END = {"bell-3": (0.48, 0.24, 300), "bell-4-mouth": (0.55, 0.27, 325), "bell-blush": (0.62, 0.29, 338)}
SKIRT_GROOVE_END = (0.30, 0.15, 318)        # fold lines on the lower half
SKIRT_FROM_T = 0.43                         # bell-3 starts here (build_bellwing's colour steps)
SPOT_END = {"bell-dot": (0.70, 0.27, 350), "bell-blush": (0.64, 0.29, 350)}
SPOT_SHARE = 0.9                            # share of the extra spot sites shown at 1


# ---------------------------------------------------------------- colour


def in_gamut(L, C, h):
    c = R._oklch_lin(L, C, h)
    return bool(np.all((c >= -1e-4) & (c <= 1 + 1e-4)))


_CMAX = {}


def cmax(L, h):
    key = (round(L, 4), round(h % 360, 3))
    if key not in _CMAX:
        lo, hi = 0.0, 0.45
        for _ in range(28):
            mid = (lo + hi) / 2
            lo, hi = (mid, hi) if in_gamut(L, mid, h) else (lo, mid)
        _CMAX[key] = lo
    return _CMAX[key]


DIP = 0.5   # body parts: in the middle, lightness above 0.55 sinks by DIP x the excess x 4p(1-p)


def blend(a, b, p, dip=0.0):
    """OKLCH blend: L linear, hue short way, chroma as a share of the gamut limit. With `dip`,
    light colours sink toward the blue-violet cusp in the middle (blue-violet holds little
    chroma at high lightness, so without it the light parts pass through pastel periwinkle)."""
    La, Ca, ha = a
    Lb, Cb, hb = b
    L = La + (Lb - La) * p
    L -= dip * max(0.0, L - 0.55) * 4 * p * (1 - p)
    dh = ((hb - ha + 180) % 360) - 180
    h = (ha + dh * p) % 360
    ra = min(Ca / max(cmax(La, ha), 1e-6), 1.0)
    rb = min(Cb / max(cmax(Lb, hb), 1e-6), 1.0)
    return L, (ra + (rb - ra) * p) * cmax(L, h), h


def hx(lch):
    return R.oklch_to_hex(*lch)


def palette_at(way, p):
    """(body {material: lch}, film stops, skirt groove lch or None) at pigment p."""
    b0, b1 = END0["body"], END1["body"]
    body = {}
    for n in b0:
        end = b1[n]
        if way == "blush-skirt" and n in SKIRT_END:
            end = SKIRT_END[n]
        if way == "blush-spots" and n in SPOT_END:
            end = SPOT_END[n]
        body[n] = b0[n] if end == b0[n] else blend(b0[n], end, p, DIP)
    film = [blend(a, b, p) for a, b in zip(END0["film"], END1["film"])]
    groove = blend(b0["bell-groove"], SKIRT_GROOVE_END, p, DIP) if way == "blush-skirt" else None
    return body, film, groove


def bell_geometry(xyz, rim_y):
    """Bell-frame quantities of every cell (hovering pose, no tip): t crown->rim, theta, radius,
    the outer radius at that height and angle, and y in the bell frame."""
    q = xyz.astype(float) + 0.5 - np.array([0.0, rim_y, 0.0])
    x, y, z = q[:, 0], q[:, 1], q[:, 2]
    b, H, n = B.BELL, B.BELL["height"], B.BELL["folds"]
    rad = np.sqrt(x * x + z * z)
    th = np.arctan2(z, x)
    t = 1.0 - y / H
    wave = np.cos(n * th)
    amp = b["fold_mid"] * np.clip((t - 0.08) / 0.4, 0, 1) + (b["fold_rim"] - b["fold_mid"]) * np.clip((t - 0.6) / 0.4, 0, 1) ** 2
    r_out = B.bell_radius(np.clip(t, 0, 1)) + amp * wave
    return t, th, rad, r_out, y


def spot_sites(xyz, mats, rim_y):
    """Extra pale-spot sites for blush-spots: (cell index array, threshold per cell). A site is
    shown when its threshold < SPOT_SHARE * p. Sites sit on a lattice of four lines a fold
    (ridge, quarter, -, three-quarter; never the groove) in rows offset from today's dots."""
    t, th, rad, r_out, y = bell_geometry(xyz, rim_y)
    n = B.BELL["folds"]
    body = np.isin(mats, [B.M[k] for k in ("bell-1-crown", "bell-2", "bell-3", "bell-4-mouth", "bell-blush")])
    skin = rad > r_out - 1.0
    u = th * n / math.pi * 2
    j = np.round(u).astype(int)
    dist = np.abs(u - j) * rad * math.pi / (2 * n)
    row = np.floor(y).astype(int)
    lane = np.mod(j, 4)
    on_row = ((np.mod(row, 5) == 0) & (lane != 2)) | ((np.mod(row, 5) == 2) & ((lane == 1) | (lane == 3)))
    cand = body & skin & (dist < 0.6) & on_row & (t > 0.15) & (t < 0.92)
    idx = np.nonzero(cand)[0]
    thr = np.empty(len(idx))
    cache = {}
    for k, (jj, rr) in enumerate(zip(np.mod(j[idx], 4 * n), row[idx])):
        key = (int(jj), int(rr))
        if key not in cache:
            cache[key] = random.Random(key[0] * 1000 + key[1] + 7).random()
        thr[k] = cache[key]
    return idx, thr


def colour(xyz, mats, rim_y, vc, geo, sites, way, p):
    pal = dict((a, c) for a, c, _ in B.PALETTE)
    names = {i: nm for nm, i in B.M.items()}
    body, film, groove = palette_at(way, p)
    bh = {nm: hx(v) for nm, v in body.items()}
    hexes = np.array([bh.get(names[m], pal[names[m]]) for m in mats], dtype=object)
    if way == "blush-skirt":
        t = geo[0]
        hexes[(mats == B.M["bell-groove"]) & (t >= SKIRT_FROM_T)] = hx(groove)
    if way == "blush-spots":
        idx, thr = sites
        hexes[idx[thr < SPOT_SHARE * p]] = bh["bell-dot"]
    sel, V = vc
    cache = {}
    for gi, m, (vane, tau, s, f, dmid) in zip(np.nonzero(sel)[0], mats[sel], V):
        if m in R.EDGE:
            continue
        ph = P.vane_phase(vane, tau, s, f, dmid)
        key = (ph, m == R.VANE_VEIN)
        if key not in cache:
            L, C, h = P.film(film, ph)
            if m == R.VANE_VEIN:
                L -= P.VEIN_DROP
            cache[key] = R.oklch_to_hex(L, C, h)
        hexes[gi] = cache[key]
    return hexes


# ---------------------------------------------------------------- pictures

MPX, MT = 2, 300          # model views: 2 px a model voxel, 300 px tiles
GT = 240                  # game tiles: 3 game voxels x 10 px x 8
MVIEWS = (("three-quarter", 40.0, 25.0), ("straight above", 0.0, 90.0))


def model_view(xyz, rgb, az, el, centre):
    img, cov = K.render(xyz, rgb, K.camera(az, el), MPX * 2, (MT * 2, MT * 2), centre)
    return Image.fromarray(K.over(*K.reduce(img, cov, 2), GROUND))


def meadow(xyz, rgbs, centre, w_px, h_px):
    """Twelve bellwings from above at game size, mixed steps and headings; same placement,
    headings and steps for every way (seeded)."""
    rng = random.Random(20261204)
    acc = np.zeros((h_px, w_px, 3)) + np.asarray(GROUND, float)
    steps = list(STEPS) * 2 + [0.25, 0.75]
    rng.shuffle(steps)
    spots = []
    while len(spots) < 12:
        x, y = rng.randint(4, w_px - 34), rng.randint(2, h_px - 40)
        if all((x - a) ** 2 + (y - b) ** 2 > 26 ** 2 for a, b in spots):
            spots.append((x, y))
    placed = []
    for (x, y), st in zip(spots, steps):
        az = rng.uniform(0, 360)
        off = (rng.uniform(-8, 8), rng.uniform(-8, 8))
        img, cov = PR.flock_tile(xyz, rgbs[st], az, centre, off)
        th, tw = cov.shape
        sub = acc[y:y + th, x:x + tw]
        sub[:] = img * cov[..., None] + sub * (1 - cov[..., None])
        placed.append((x, y, tw, th, st))
    small = Image.fromarray(np.clip(acc + 0.5, 0, 255).astype(np.uint8))
    big = small.resize((w_px * 8, h_px * 8), Image.NEAREST)
    d = ImageDraw.Draw(big)
    for x, y, tw, th, st in placed:
        d.text(((x + tw / 2) * 8, (y + th) * 8 + 2), f"{st:.2f}", font=B.font(24), fill=(150, 200, 255), anchor="ma")
    return big


def sheet(cells, games, meadows, path):
    head, left = 200, 330
    cw = 2 * MT + 30
    W = left + 5 * cw
    ch = 40 + MT + 40 + GT + 30
    mh_head = 110
    H = head + 60 + 3 * ch + 3 * (mh_head + meadows[WAYS[0]].height) + 30
    im = Image.new("RGB", (W, H), GROUND)
    d = ImageDraw.Draw(im)
    d.rectangle([0, 0, W, head], fill=(30, 24, 92))
    d.text((28, 12), "bellwing  ·  pigment from cobalt-cyan (0) to cobalt-magenta-lip (1), three ways (options; none chosen)",
           font=B.font(60), fill=(235, 238, 255))
    d.multiline_text((28, 96), "one number per animal, 0..1, blended in OKLCH (hue the short way: cyan -> blue-violet -> magenta)  ·  "
                     "each cell: top, the model at 2 px a model voxel; below, game size (10 px a 125 mm game voxel, averaged, 8x)\n"
                     "three-quarter on the left, straight above on the right  ·  ground (20, 12, 48)  ·  bottom: a meadow per way",
                     font=B.font(28), fill=(150, 200, 255), spacing=10)
    y = head
    for i, st in enumerate(STEPS):
        d.text((left + i * cw + cw // 2, y + 30), f"pigment {st:.2f}", font=B.font(44), fill=(235, 238, 255), anchor="mm")
    y += 60
    for way in WAYS:
        d.line([(16, y), (W - 16, y)], fill=(52, 42, 112), width=3)
        d.text((24, y + 30), way, font=B.font(46), fill=(235, 238, 255))
        words, lines, cur = WAY_TEXT[way].split(), [], ""
        for wd in words:
            if cur and B.font(24).getlength(cur + " " + wd) > left - 40:
                lines.append(cur)
                cur = wd
            else:
                cur = (cur + " " + wd).strip()
        lines.append(cur)
        d.multiline_text((24, y + 96), "\n".join(lines), font=B.font(24), fill=(150, 200, 255), spacing=6)
        for i, st in enumerate(STEPS):
            x0 = left + i * cw
            for v, (name, _, _) in enumerate(MVIEWS):
                d.text((x0 + v * MT + MT // 2, y + 22), name, font=B.font(22), fill=(170, 175, 230), anchor="mm")
                im.paste(cells[way][st][v], (x0 + v * MT, y + 40))
                gx = x0 + v * MT + (MT - GT) // 2
                d.text((gx + GT // 2, y + 40 + MT + 20), "game size", font=B.font(20), fill=(170, 175, 230), anchor="mm")
                im.paste(games[way][st][v], (gx, y + 40 + MT + 40))
        y += ch
    for way in WAYS:
        d.rectangle([0, y, W, y + mh_head - 16], fill=(30, 24, 92))
        d.text((28, y + 8), f"a meadow  ·  {way}", font=B.font(50), fill=(235, 238, 255))
        d.text((28, y + 66), "twelve bellwings at mixed steps (number under each) and headings, straight above at game size, 8x; "
               "same places, headings and steps in all three meadows", font=B.font(24), fill=(150, 200, 255))
        y += mh_head
        im.paste(meadows[way], ((W - meadows[way].width) // 2, y))
        y += meadows[way].height
    im.save(path)
    return im.size


# ---------------------------------------------------------------- notes table


def table():
    parts = list(P.USE)
    out = []
    for way in WAYS:
        rows = []
        pals = [palette_at(way, p) for p in STEPS]
        for nm in parts:
            hs = [hx(b[nm]) for b, _, _ in pals]
            if len(set(hs)) > 1:
                rows.append(f"| {P.USE[nm]} | " + " | ".join(hs) + " |")
        if way == "blush-skirt":
            rows.append("| fold lines, lower half | " + " | ".join(hx(g) for _, _, g in pals) + " |")
        if way == "blush-spots":
            rows.append("| extra spot sites shown | " + " | ".join(f"{SPOT_SHARE * p:.0%}" for p in STEPS) + " |")
        rows.append("| vane film cycle | " + " | ".join(" → ".join(hx(s) for s in f) for _, f, _ in pals) + " |")
        out.append(f"**{way}**\n\n| part | 0 | 0.25 | 0.5 | 0.75 | 1 |\n|---|---|---|---|---|---|\n" + "\n".join(rows) + "\n")
    return "\n".join(out)


def main():
    if "--table" in sys.argv:
        print(table())
        return
    xyz, mats, _pieces, rim_y = B.build("hovering")
    vc = R.vane_coords(xyz, mats, rim_y)
    geo = bell_geometry(xyz, rim_y)
    sites = spot_sites(xyz, mats, rim_y)
    print("extra spot sites", len(sites[0]))
    centre = (xyz.min(axis=0) + xyz.max(axis=0) + 1) / 2
    cells, games, meadows = {}, {}, {}
    W = 330 + 5 * (2 * MT + 30)
    for way in WAYS:
        cells[way], games[way], rgbs = {}, {}, {}
        for st in STEPS:
            hexes = colour(xyz, mats, rim_y, vc, geo, sites, way, st)
            rgb = R.rgb_of(hexes)
            rgbs[st] = rgb
            if st in (0.0, 0.5, 1.0):
                mm, pal = R.as_materials(hexes)
                name = f"bellwing-blush-{way.split('-')[1]}-{int(round(st * 100)):03d}-hovering"
                quads, size = K.write_glb(os.path.join(HERE, name + ".glb"), xyz, mm, pal, B.VOXEL_MM / 1000, name)
                print(name, len(pal), "colours", quads, "rectangles", size, "bytes")
            cells[way][st] = [model_view(xyz, rgb, az, el, centre) for _, az, el in MVIEWS]
            games[way][st] = [P.game_render(xyz, rgb, az, el, centre)[0] for _, az, el in MVIEWS]
        meadows[way] = meadow(xyz, rgbs, centre, (W - 80) // 8, 72)
        print(way, "done")
    print("sheet", sheet(cells, games, meadows, os.path.join(HERE, "bellwing-blush-sheet.png")))


if __name__ == "__main__":
    main()
