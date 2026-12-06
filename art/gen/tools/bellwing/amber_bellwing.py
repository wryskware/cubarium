#!/usr/bin/env python3
"""BELLWING-AMBER: a second diet pigment, AMBER (lanternberry), beside MAGENTA (bloomcrown), on the
chosen blush-lip way, as one sheet to judge. Options only; no look is chosen here.

    python3 amber_bellwing.py            # sheet + four .glb files (--glb: files only; --sheet: sheet only)
    python3 amber_bellwing.py --table    # print the amber colour tables (markdown) and exit

Same parts as blush-lip: lip, underside, flare above the lip, pale spots, wing roots, leading
edges and vane film move with pigment; the bell body stays cobalt. Same OKLCH blend as
blush_bellwing.blend (L linear, hue the short way, chroma as a share of the sRGB limit).

The amber end is built from the magenta end part by part: every part keeps its place in a ramp
anchored on the lip (the lip is the shade's amber; darker parts get a little lower lightness and a
redder hue), with a lightness floor so no amber part sinks to brown. Two shades are offered:
  clear  lip near (255, 181, 71), a clear orange-amber
  deep   lip a deeper, redder amber
The bell near the mouth stays at the cobalt end for amber (magenta's end only nudged it to
blue-violet; an amber nudge would put orange on the bell). The vane film at full amber is the same
as at full magenta, so the vanes never depend on which pigment the animal ate.
Mixed diet = full total pigment, blended magenta end -> amber end at the amber share (no dip).
Plain Python; no window, no GPU.
"""
from __future__ import annotations

import os
import random
import sys

import numpy as np
from PIL import Image, ImageDraw

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import blush_bellwing as BL  # noqa: E402
import build_bellwing as B  # noqa: E402
import palette_bellwing as P  # noqa: E402
import recolour_bellwing as R  # noqa: E402
import voxkit as K  # noqa: E402

GROUND = P.GROUND
END0 = BL.END0                 # cobalt-cyan: no pigment
MAG = BL.END1                  # mix-cobalt-magenta-lip: full magenta
CAM_EL = 45.0                  # the game's camera: 45 degrees down
CAM_AZ = 40.0

# lip anchor (L, hue) per shade; chroma is always the most sRGB allows (share 1)
SHADES = {
    "clear": dict(L=0.82, h=73.0, text="clear orange-amber, lip near (255, 181, 71)"),
    "deep": dict(L=0.72, h=50.0, text="deeper, redder amber"),
}
# part: (lightness offset from the lip, hue offset from the lip, chroma share)
AMBER_RAMP = {
    "bell-blush": (-0.12, -12.0, 1.0),
    "bell-dot": (+0.07, +12.0, 0.80),
    "rim-lip": (0.00, 0.0, 1.0),
    "underside-near-rim": (-0.03, -3.0, 1.0),
    "underside-deep": (-0.08, -8.0, 1.0),
    "underside-rib": (-0.16, -18.0, 1.0),
    "wing-root": (-0.12, -14.0, 1.0),
    "leading-edge-inner": (-0.02, -4.0, 1.0),
    "leading-edge-outer": (+0.08, +12.0, 0.80),
}
L_FLOOR = 0.62                 # below this, orange hues read brown
L_CEIL = 0.92


def amber_end(shade):
    s = SHADES[shade]
    body = dict(END0["body"])
    for n, (dl, dh, share) in AMBER_RAMP.items():
        L = min(max(s["L"] + dl, L_FLOOR), L_CEIL)
        h = (s["h"] + dh) % 360
        body[n] = (L, share * BL.cmax(L, h), h)
    return dict(body=body, film=list(MAG["film"]))


ENDS = {"magenta": MAG, "clear": amber_end("clear"), "deep": amber_end("deep")}


def blend_down(a, b, p, dip=0.0):
    """blush_bellwing.blend, but the hue always turns downward (cyan 200 -> green -> amber 50-75).
    Cyan to amber is close to half the wheel, so 'the short way' would send some parts through
    green and others through violet; one direction for every part keeps the animal one colour."""
    La, Ca, ha = a
    Lb, Cb, hb = b
    L = La + (Lb - La) * p
    L -= dip * max(0.0, L - 0.55) * 4 * p * (1 - p)
    dh = -((ha - hb) % 360)
    h = (ha + dh * p) % 360
    ra = min(Ca / max(BL.cmax(La, ha), 1e-6), 1.0)
    rb = min(Cb / max(BL.cmax(Lb, hb), 1e-6), 1.0)
    return L, (ra + (rb - ra) * p) * BL.cmax(L, h), h


def palette_between(a, b, p, dip, fn=BL.blend):
    """Blend palette a -> b at p, part by part, as blush-lip does (equal parts stay)."""
    body = {}
    for n in a["body"]:
        ca, cb = a["body"][n], b["body"][n]
        body[n] = ca if ca == cb else fn(ca, cb, p, dip)
    film = [fa if fa == fb else fn(fa, fb, p) for fa, fb in zip(a["film"], b["film"])]
    return body, film


def pigment(end, p):
    """No pigment -> one pigment end at p (magenta: blush-lip's blend; amber: hue turning down)."""
    return palette_between(END0, ENDS[end], p, BL.DIP, BL.blend if end == "magenta" else blend_down)


def mix(shade, amber_share):
    """Full total pigment, magenta:amber = (1 - share):share."""
    return palette_between(MAG, ENDS[shade], amber_share, 0.0)


def colour(xyz, mats, vc, body, film):
    pal = dict((a, c) for a, c, _ in B.PALETTE)
    names = {i: nm for nm, i in B.M.items()}
    bh = {nm: BL.hx(v) for nm, v in body.items()}
    hexes = np.array([bh.get(names[m], pal[names[m]]) for m in mats], dtype=object)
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


# ---------------------------------------------------------------- rows

ROWS = [
    ("magenta\n(bloomcrown)", "pigment", [("0", pigment, ("magenta", 0.0)), ("0.5", pigment, ("magenta", 0.5)),
                                         ("1", pigment, ("magenta", 1.0))]),
    ("amber\n(lanternberry)\n2a clear", "pigment", [("0", pigment, ("clear", 0.0)), ("0.5", pigment, ("clear", 0.5)),
                                                   ("1", pigment, ("clear", 1.0))]),
    ("amber\n(lanternberry)\n2b deep", "pigment", [("0", pigment, ("deep", 0.0)), ("0.5", pigment, ("deep", 0.5)),
                                                  ("1", pigment, ("deep", 1.0))]),
    ("mixed diet\nwith 2a clear", "mag:amb", [("75:25", mix, ("clear", 0.25)), ("50:50", mix, ("clear", 0.5)),
                                              ("25:75", mix, ("clear", 0.75))]),
    ("mixed diet\nwith 2b deep", "mag:amb", [("75:25", mix, ("deep", 0.25)), ("50:50", mix, ("deep", 0.5)),
                                             ("25:75", mix, ("deep", 0.75))]),
]

MPX, MT = 2, 360        # large: 2 px a model voxel, 360 px tiles (room for the 45-degree view)
GT = 240                # game size: 3 game voxels x 10 px, x8


def model_view(xyz, rgb, centre):
    img, cov = K.render(xyz, rgb, K.camera(CAM_AZ, CAM_EL), MPX * 2, (MT * 2, MT * 2), centre)
    return Image.fromarray(K.over(*K.reduce(img, cov, 2), GROUND))


def game_view(xyz, rgb, centre):
    return P.game_render(xyz, rgb, CAM_AZ, CAM_EL, centre)[0]


def tile45(xyz, rgb, az, centre, off):
    """Game-size picture at the game camera (45 degrees down), heading by az: float rgb, cover."""
    hi_px, k, tile_vox = 2.5, 16, 3
    hi = int(tile_vox * B.PER_WORLD * hi_px)
    cam = K.camera(az, CAM_EL)
    c = centre + cam[0] * off[0] + cam[1] * off[1]
    img, cov = K.render(xyz, rgb, cam, hi_px, (hi, hi), c)
    return K.reduce(img, cov, k)


MEADOW = [  # (label, kind, args)
    ("cyan young", pigment, ("magenta", 0.0)), ("cyan young", pigment, ("clear", 0.0)),
    ("magenta 0.5", pigment, ("magenta", 0.5)), ("magenta 1", pigment, ("magenta", 1.0)),
    ("magenta 1", pigment, ("magenta", 1.0)), ("clear 0.5", pigment, ("clear", 0.5)),
    ("clear 1", pigment, ("clear", 1.0)), ("deep 1", pigment, ("deep", 1.0)),
    ("deep 0.5", pigment, ("deep", 0.5)), ("mix 75:25 clear", mix, ("clear", 0.25)),
    ("mix 50:50 clear", mix, ("clear", 0.5)), ("mix 25:75 deep", mix, ("deep", 0.75)),
]


def meadow(xyz, rgb_of, centre, w_px, h_px):
    rng = random.Random(20261205)
    acc = np.zeros((h_px, w_px, 3)) + np.asarray(GROUND, float)
    who = list(range(12))
    rng.shuffle(who)
    spots, gap, tries = [], 32.0, 0
    while len(spots) < 12:
        x, y = rng.randint(4, w_px - 34), rng.randint(2, h_px - 36)
        if all((x - a) ** 2 + (y - b) ** 2 > gap ** 2 for a, b in spots):
            spots.append((x, y))
        tries += 1
        if tries % 2000 == 0:          # crowded: start again a little closer
            spots, gap = [], gap - 1
    placed = []
    for (x, y), wi in sorted(zip(spots, who), key=lambda t: t[0][1]):   # far first, near paints over
        lab, kind, args = MEADOW[wi]
        az = rng.uniform(0, 360)
        off = (rng.uniform(-8, 8), rng.uniform(-8, 8))
        img, cov = tile45(xyz, rgb_of(kind, args), az, centre, off)
        th, tw = cov.shape
        sub = acc[y:y + th, x:x + tw]
        sub[:] = img * cov[..., None] + sub * (1 - cov[..., None])
        placed.append((x, y, tw, th, lab))
    small = Image.fromarray(np.clip(acc + 0.5, 0, 255).astype(np.uint8))
    big = small.resize((w_px * 8, h_px * 8), Image.NEAREST)
    canvas = Image.new("RGB", (big.width, big.height + 40), GROUND)
    canvas.paste(big, (0, 0))
    d = ImageDraw.Draw(canvas)
    for x, y, tw, th, lab in placed:
        d.text(((x + tw / 2) * 8, min((y + th) * 8 - 6, big.height + 4)), lab, font=B.font(26),
               fill=(235, 238, 255), anchor="ma", stroke_width=3, stroke_fill=GROUND)
    return canvas


def sheet(cells, games, mead, path):
    head, left = 230, 440
    cw = MT + 40
    W = left + 3 * cw + 20
    ch = 50 + MT + 44 + GT * 1 + 30
    W = max(W, mead.width + 60)
    mh = 120
    H = head + 80 + len(ROWS) * ch + mh + mead.height + 30
    im = Image.new("RGB", (W, H), GROUND)
    d = ImageDraw.Draw(im)
    d.rectangle([0, 0, W, head], fill=(30, 24, 92))
    d.text((28, 14), "bellwing  ·  amber beside magenta", font=B.font(84), fill=(235, 238, 255))
    d.multiline_text((28, 118),
                     "blush-lip way (bell stays cobalt)  ·  options, none chosen  ·  game camera, 45 degrees down\n"
                     "each cell: the model large (2 px a model voxel), below it game size (10 px a 125 mm game voxel, averaged, 8x)\n"
                     "ground (20, 12, 48)  ·  OKLCH blend; magenta: hue the short way; amber: hue turns down (cyan -> green -> amber)", font=B.font(28), fill=(150, 200, 255), spacing=8)
    y = head + 80
    for r, (name, unit, cols) in enumerate(ROWS):
        d.line([(16, y), (W - 16, y)], fill=(52, 42, 112), width=3)
        d.multiline_text((24, y + 40), name, font=B.font(46), fill=(235, 238, 255), spacing=10)
        for i, (lab, _, _) in enumerate(cols):
            x0 = left + i * cw
            d.text((x0 + MT // 2, y + 24), f"{unit} {lab}", font=B.font(44), fill=(235, 238, 255), anchor="mm")
            im.paste(cells[r][i], (x0, y + 50))
            gx = x0 + (MT - GT) // 2
            d.text((x0 + MT // 2, y + 50 + MT + 22), "game size", font=B.font(26), fill=(170, 175, 230), anchor="mm")
            im.paste(games[r][i], (gx, y + 50 + MT + 44))
        y += ch
    d.rectangle([0, y, W, y + mh - 16], fill=(30, 24, 92))
    d.text((28, y + 8), "a meadow", font=B.font(60), fill=(235, 238, 255))
    d.text((28, y + 76), "twelve bellwings at game size, game camera 45 degrees down, mixed headings; pigment under each",
           font=B.font(28), fill=(150, 200, 255))
    y += mh
    im.paste(mead, ((W - mead.width) // 2, y))
    im.save(path)
    return im.size


# ---------------------------------------------------------------- notes table


def table():
    parts = [n for n in P.USE if any(ENDS[e]["body"][n] != END0["body"][n] for e in ENDS)]
    out = ["| part | no pigment | magenta 1 | clear amber 1 | deep amber 1 | clear 0.5 | deep 0.5 | 50:50 clear | 50:50 deep |",
           "|---|---|---|---|---|---|---|---|---|"]
    pals = [pigment("magenta", 0.0), pigment("magenta", 1.0), pigment("clear", 1.0), pigment("deep", 1.0),
            pigment("clear", 0.5), pigment("deep", 0.5), mix("clear", 0.5), mix("deep", 0.5)]
    for n in parts:
        out.append(f"| {P.USE[n]} | " + " | ".join(BL.hx(b[n]) for b, _ in pals) + " |")
    return "\n".join(out)


def main():
    if "--table" in sys.argv:
        print(table())
        return
    xyz, mats, _pieces, rim_y = B.build("hovering")
    vc = R.vane_coords(xyz, mats, rim_y)
    centre = (xyz.min(axis=0) + xyz.max(axis=0) + 1) / 2
    memo = {}

    def hexes_of(kind, args):
        key = (kind.__name__, args)
        if key not in memo:
            memo[key] = colour(xyz, mats, vc, *kind(*args))
        return memo[key]

    def rgb_of(kind, args):
        return R.rgb_of(hexes_of(kind, args))

    for name, kind, args in () if "--sheet" in sys.argv else (("bellwing-amber-clear-100-hovering", pigment, ("clear", 1.0)),
                             ("bellwing-amber-deep-100-hovering", pigment, ("deep", 1.0)),
                             ("bellwing-amber-magenta-mix-050-hovering", mix, ("clear", 0.5)),
                             ("bellwing-amber-deep-magenta-mix-050-hovering", mix, ("deep", 0.5))):
        mm, pal = R.as_materials(hexes_of(kind, args))
        quads, size = K.write_glb(os.path.join(HERE, name + ".glb"), xyz, mm, pal, B.VOXEL_MM / 1000, name)
        print(name, len(pal), "colours", quads, "rectangles", size, "bytes", flush=True)
    if "--glb" in sys.argv:
        return
    cells, games = [], []
    for name, _, cols in ROWS:
        cells.append([model_view(xyz, rgb_of(k, a), centre) for _, k, a in cols])
        games.append([game_view(xyz, rgb_of(k, a), centre) for _, k, a in cols])
        print(name.replace("\n", " "), "done", flush=True)
    mead = meadow(xyz, rgb_of, centre, 190, 100)
    print("sheet", sheet(cells, games, mead, os.path.join(HERE, "bellwing-amber-sheet.png")))


if __name__ == "__main__":
    main()
