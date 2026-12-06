#!/usr/bin/env python3
"""BELLWING-PALETTE: five new palettes for the hovering bellwing, as options for the owner to
judge. Geometry is build_bellwing.py's, untouched: only the colour of each voxel changes.

    python3 palette_bellwing.py

Writes bellwing-pal-<label>-hovering.glb (five), bellwing-palette-sheet.png and
bellwing-palette-game-size.png, and prints every colour used. Plain Python; no window, no GPU.

Every colour is written as OKLCH (lightness 0..1, chroma, hue degrees); a chroma above what
sRGB can show at that lightness and hue means "as saturated as the screen allows" (the
converter lowers chroma only, never lightness or hue).
"""
from __future__ import annotations

import math
import os
import sys

import numpy as np
from PIL import Image, ImageDraw

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import build_bellwing as B  # noqa: E402
import recolour_bellwing as R  # noqa: E402
import voxkit as K  # noqa: E402

GROUND = (20, 12, 48)

# ---------------------------------------------------------------- the palettes
# Body keys are build_bellwing's material names. `film` is the vanes' interference cycle
# (L, C, hue), walked by each vane cell's phase; `split` (two-tone only) recolours grooves
# and spots above the bell's colour break.

PALETTES = {
    "vivid-plum": dict(
        scheme="complement: violet bell / gold siphon",
        why=("Keeps the plum-to-magenta bell but at full chroma, so every step is a clean jewel violet and the "
             "lip a hot magenta instead of near-black plum. The siphon is amber-gold, violet's complement on the "
             "painter's wheel, and the lightest warm value on the animal, so it pulls the eye down the bell to the mouth."),
        body={
            "bell-1-crown": (0.36, 0.17, 310), "bell-2": (0.42, 0.20, 316), "bell-3": (0.48, 0.23, 323),
            "bell-4-mouth": (0.54, 0.26, 330), "bell-blush": (0.62, 0.29, 338),
            "bell-groove": (0.27, 0.14, 302), "bell-dot": (0.76, 0.19, 330),
            "rim-lip": (0.68, 0.33, 340), "underside-near-rim": (0.66, 0.33, 337),
            "underside-deep": (0.58, 0.29, 334), "underside-rib": (0.44, 0.22, 328),
            "wing-root": (0.60, 0.17, 345),
            "siphon-stalk": (0.80, 0.18, 70), "siphon-corkscrew": (0.85, 0.18, 80),
            "leading-edge-inner": (0.78, 0.16, 225), "leading-edge-outer": (0.89, 0.14, 210),
        },
        film=[(0.87, 0.13, 205), (0.80, 0.15, 255), (0.77, 0.17, 295), (0.81, 0.17, 335), (0.93, 0.05, 285)],
    ),
    "orchid-pink": dict(
        scheme="analogous run + complement: orchid / pink / scarlet, mint vanes",
        why=("The bell moves warmer and lighter, orchid at the crown to hot pink at the lip, so it reads as a "
             "bright flower-coloured animal rather than a dark one. The siphon is a deep scarlet-vermilion that "
             "carries the pink run one step further into warmth and weight, and mint-aqua vanes (pink's complement) "
             "hold the hot run in balance."),
        body={
            "bell-1-crown": (0.48, 0.19, 320), "bell-2": (0.53, 0.21, 327), "bell-3": (0.57, 0.22, 334),
            "bell-4-mouth": (0.61, 0.23, 342), "bell-blush": (0.65, 0.25, 350),
            "bell-groove": (0.37, 0.16, 316), "bell-dot": (0.87, 0.09, 345),
            "rim-lip": (0.70, 0.30, 348), "underside-near-rim": (0.68, 0.30, 346),
            "underside-deep": (0.61, 0.28, 343), "underside-rib": (0.52, 0.21, 335),
            "wing-root": (0.60, 0.18, 300),
            "siphon-stalk": (0.62, 0.23, 32), "siphon-corkscrew": (0.68, 0.22, 40),
            "leading-edge-inner": (0.64, 0.21, 270), "leading-edge-outer": (0.74, 0.18, 262),
        },
        film=[(0.91, 0.13, 168), (0.88, 0.13, 192), (0.85, 0.13, 215), (0.82, 0.12, 255), (0.93, 0.06, 300)],
    ),
    "cobalt-cyan": dict(
        scheme="complement: blue bell / orange siphon",
        why=("The bell turns to deep ultramarine and cobalt with an electric-cyan mouth and underside, the cool "
             "half of the game's family, and the vanes take the pink and violet that the bell gives up. The siphon "
             "is tangerine, blue's direct complement on every wheel, the strongest warm-cool pair available."),
        body={
            "bell-1-crown": (0.36, 0.17, 276), "bell-2": (0.42, 0.20, 272), "bell-3": (0.48, 0.21, 267),
            "bell-4-mouth": (0.55, 0.21, 260), "bell-blush": (0.65, 0.17, 240),
            "bell-groove": (0.27, 0.15, 282), "bell-dot": (0.82, 0.13, 218),
            "rim-lip": (0.89, 0.16, 200), "underside-near-rim": (0.85, 0.16, 205),
            "underside-deep": (0.75, 0.16, 215), "underside-rib": (0.55, 0.15, 240),
            "wing-root": (0.56, 0.21, 300),
            "siphon-stalk": (0.76, 0.20, 52), "siphon-corkscrew": (0.80, 0.19, 62),
            "leading-edge-inner": (0.80, 0.15, 212), "leading-edge-outer": (0.91, 0.13, 200),
        },
        film=[(0.79, 0.21, 345), (0.75, 0.19, 305), (0.81, 0.17, 325), (0.91, 0.08, 300), (0.82, 0.13, 275)],
    ),
    "two-tone": dict(
        scheme="triad: cyan-blue cap / magenta skirt / saffron siphon (C-M-Y)",
        why=("A two-colour bell: an azure cap over a hot magenta skirt with a hard break at mid height, so the "
             "body itself is two masses that survive at game size. The siphon is saffron yellow, completing the "
             "printer's cyan-magenta-yellow triad, the most evenly balanced of the three-colour schemes."),
        body={
            "bell-1-crown": (0.52, 0.17, 252), "bell-2": (0.58, 0.17, 243),
            "bell-3": (0.55, 0.27, 340), "bell-4-mouth": (0.60, 0.28, 345), "bell-blush": (0.62, 0.29, 346),
            "bell-groove": (0.33, 0.17, 315), "bell-dot": (0.86, 0.11, 350),
            "rim-lip": (0.68, 0.32, 342), "underside-near-rim": (0.66, 0.32, 340),
            "underside-deep": (0.59, 0.29, 338), "underside-rib": (0.48, 0.22, 333),
            "wing-root": (0.74, 0.13, 215),
            "siphon-stalk": (0.86, 0.17, 88), "siphon-corkscrew": (0.90, 0.17, 96),
            "leading-edge-inner": (0.88, 0.13, 200), "leading-edge-outer": (0.95, 0.07, 195),
        },
        split=dict(at=0.43, groove=(0.33, 0.15, 268), dot=(0.85, 0.10, 220)),
        film=[(0.86, 0.13, 200), (0.80, 0.15, 252), (0.77, 0.17, 295), (0.79, 0.20, 340), (0.93, 0.05, 260)],
    ),
    "lagoon-teal": dict(
        scheme="complement: teal bell / coral siphon, magenta lip",
        why=("The bell becomes deep teal climbing to lagoon cyan, flaring through violet into a hot magenta lip "
             "and underside, so it keeps the bellwing's magenta mouth on a new body. The siphon is coral, teal's "
             "complement, softer in value than the lip so the magenta mouth stays the brightest mass."),
        body={
            "bell-1-crown": (0.47, 0.14, 226), "bell-2": (0.54, 0.15, 218), "bell-3": (0.61, 0.15, 210),
            "bell-4-mouth": (0.64, 0.15, 202), "bell-blush": (0.60, 0.24, 325),
            "bell-groove": (0.32, 0.12, 245), "bell-dot": (0.88, 0.10, 190),
            "rim-lip": (0.68, 0.32, 340), "underside-near-rim": (0.66, 0.32, 337),
            "underside-deep": (0.58, 0.29, 334), "underside-rib": (0.42, 0.20, 328),
            "wing-root": (0.60, 0.19, 318),
            "siphon-stalk": (0.72, 0.22, 32), "siphon-corkscrew": (0.78, 0.19, 40),
            "leading-edge-inner": (0.72, 0.25, 350), "leading-edge-outer": (0.82, 0.18, 356),
        },
        film=[(0.77, 0.17, 295), (0.84, 0.12, 305), (0.82, 0.12, 268), (0.84, 0.14, 338), (0.93, 0.05, 285)],
    ),
}
LABELS = list(PALETTES)
# the colour masses still visible at game size (read off bellwing-palette-game-size.png)
MASSES = {
    "dark": "near-black plum bell, magenta lip,\nlilac vanes; siphon a dim thread",
    "vivid-plum": "1 violet crown  2 magenta skirt and lip\n3 pale cyan-pink vanes\n4 amber siphon: a thin warm thread",
    "orchid-pink": "1 orchid crown  2 hot pink skirt and lip\n3 pale aqua vanes\n4 scarlet siphon: a thin dark-red thread",
    "cobalt-cyan": "1 indigo crown  2 electric cyan mouth\n3 pale pink-lilac vanes\n4 orange siphon: a thin warm thread",
    "two-tone": "1 azure cap  2 magenta skirt and lip\n3 pale cyan vanes\n4 saffron siphon: a thin olive-gold thread",
    "lagoon-teal": "1 teal bell  2 magenta lip ring\n3 pale pink-lilac vanes\n4 coral siphon: a thin warm thread",
}
FILM_STEPS = 15
VEIN_DROP = 0.08

USE = {
    "bell-1-crown": "bell crown", "bell-2": "bell, upper middle", "bell-3": "bell, lower middle",
    "bell-4-mouth": "bell near the mouth", "bell-blush": "flare (blush)", "bell-groove": "fold lines",
    "bell-dot": "pale spots", "rim-lip": "lip", "underside-near-rim": "underside by the rim",
    "underside-deep": "underside, deep", "underside-rib": "underside ribs", "wing-root": "wing roots",
    "siphon-stalk": "siphon stalk", "siphon-corkscrew": "siphon corkscrew",
    "leading-edge-inner": "leading edge, root half", "leading-edge-outer": "leading edge, tip half",
}


def hx(lch):
    return R.oklch_to_hex(*lch)


def film(stops, phase):
    n = len(stops)
    x = (phase % 1.0) * n
    i = int(x) % n
    u = x - int(x)
    a, b = stops[i], stops[(i + 1) % n]
    dh = ((b[2] - a[2] + 180) % 360) - 180
    return a[0] + (b[0] - a[0]) * u, a[1] + (b[1] - a[1]) * u, a[2] + dh * u


# The vane phase: the two pairs sit half a cycle apart (an iridescent wing shows a different
# colour at each angle to the eye, and the upper and lower pairs are held at different angles),
# the colour sweeps across the chord leading -> trailing, steps band by band between the
# chevron veins, and the two sides of the midrib are offset. Left and right are mirror images.
PAIR_OFFSET = {0: 0.0, 1: 0.5, 2: 0.0, 3: 0.5}   # vane_coords: 0/2 upper, 1/3 lower


def vane_phase(vane, tau, s, f, dmid):
    band = math.floor((s - 1.1 * abs(dmid)) / B.VANE["vein_step"])
    wob = 0.5 * math.sin(0.23 * s + 0.9 * f * math.pi)
    ph = PAIR_OFFSET[int(vane)] + 0.55 * (1.0 - f) + 0.16 * band + (0.10 if dmid > 0 else 0.0) + 0.06 * wob
    return round(ph * FILM_STEPS) / FILM_STEPS


def colour(xyz, mats, rim_y, vc, label):
    """Per-voxel sRGB hex for one palette ("dark" = today's colours)."""
    pal = dict((a, c) for a, c, _ in B.PALETTE)
    names = {i: n for n, i in B.M.items()}
    if label == "dark":
        return np.array([pal[names[m]] for m in mats], dtype=object)
    P = PALETTES[label]
    body = {n: hx(v) for n, v in P["body"].items()}
    hexes = np.array([body.get(names[m], pal[names[m]]) for m in mats], dtype=object)
    sp = P.get("split")
    if sp:
        t = 1.0 - (xyz[:, 1] + 0.5 - rim_y) / B.BELL["height"]
        top = t < sp["at"]
        hexes[top & (mats == B.M["bell-groove"])] = hx(sp["groove"])
        hexes[top & (mats == B.M["bell-dot"])] = hx(sp["dot"])
    sel, V = vc
    for gi, m, (vane, tau, s, f, dmid) in zip(np.nonzero(sel)[0], mats[sel], V):
        if m in R.EDGE:
            continue
        L, C, h = film(P["film"], vane_phase(vane, tau, s, f, dmid))
        if m == R.VANE_VEIN:
            L -= VEIN_DROP
        hexes[gi] = R.oklch_to_hex(L, C, h)
    return hexes


def swatches(label):
    """(hex, use) list for the sheet."""
    if label == "dark":
        pal = dict((a, c) for a, c, _ in B.PALETTE)
        out = [(pal[n], USE[n]) for n in USE]
        return out + [(B.VANE_LO, "vanes, root"), (B.VANE_HI, "vanes, tip"), (B.VANE_VEIN, "vane veins")]
    P = PALETTES[label]
    out = [(hx(P["body"][n]), USE[n]) for n in USE]
    if "split" in P:
        out.insert(6, (hx(P["split"]["groove"]), "fold lines, cap"))
        out.insert(8, (hx(P["split"]["dot"]), "pale spots, cap"))
    out += [(hx(s), f"vane film {i + 1}/{len(P['film'])}") for i, s in enumerate(P["film"])]
    return out


# ---------------------------------------------------------------- pictures

ROWS = ["dark"] + LABELS
VIEWS = (("three-quarter", 40.0, 25.0), ("front, from 24° below", 0.0, -24.0), ("straight above", 0.0, 90.0))
GVIEWS = (VIEWS[0], VIEWS[2])
PX, TILE = 4, 560


def render(xyz, rgb, az, el, centre):
    img, cov = K.render(xyz, rgb, K.camera(az, el), PX * 2, (TILE * 2, TILE * 2), centre)
    return Image.fromarray(K.over(*K.reduce(img, cov, 2), GROUND))


def row_title(d, label, x, y, w):
    d.text((x, y), label, font=B.font(46), fill=(235, 238, 255))
    sub = "today's colours" if label == "dark" else PALETTES[label]["scheme"]
    words, lines, cur = sub.split(), [], ""
    for wd in words:
        if B.font(24).getlength(cur + " " + wd) > w and cur:
            lines.append(cur)
            cur = wd
        else:
            cur = (cur + " " + wd).strip()
    lines.append(cur)
    d.multiline_text((x, y + 66), "\n".join(lines), font=B.font(24), fill=(150, 200, 255), spacing=6)


def big_sheet(cells, path):
    head, left, sw_w, sw_cols, sw_h = 190, 330, 290, 4, 88
    W = left + 3 * TILE + sw_cols * sw_w + 30
    H = head + len(ROWS) * TILE + 20
    im = Image.new("RGB", (W, H), GROUND)
    d = ImageDraw.Draw(im)
    d.rectangle([0, 0, W, head], fill=(30, 24, 92))
    d.text((28, 12), "bellwing  ·  five new palettes (options; none chosen)", font=B.font(72), fill=(235, 238, 255))
    d.text((28, 112), "hovering pose, geometry unchanged, only voxel colours  ·  every view at 4 px a model voxel on the "
           "ground colour (20, 12, 48)  ·  first row: today's dark model", font=B.font(30), fill=(150, 200, 255))
    for j, r in enumerate(ROWS):
        y0 = head + j * TILE
        if j:
            d.line([(16, y0), (W - 16, y0)], fill=(52, 42, 112), width=3)
        row_title(d, r, 24, y0 + 30, left - 40)
        for v, img in enumerate(cells[r]):
            im.paste(img, (left + v * TILE, y0))
            d.text((left + v * TILE + TILE // 2, y0 + 22), VIEWS[v][0], font=B.font(24), fill=(170, 175, 230), anchor="mm")
        sw = swatches(r)
        cols = 3 if r == "dark" else sw_cols
        rows_n = math.ceil(len(sw) / cols)
        step = min(sw_h, (TILE - 30) // rows_n)
        x0 = left + 3 * TILE + 20
        for i, (h, use) in enumerate(sw):
            cx, cy = x0 + (i % cols) * sw_w, y0 + 18 + (i // cols) * step
            d.rectangle([cx, cy, cx + step - 14, cy + step - 14], fill=tuple(int(v) for v in R.hexrgb(h)), outline=(90, 80, 150))
            d.text((cx + step - 2, cy + 2), h, font=B.font(26), fill=(235, 238, 255))
            d.text((cx + step - 2, cy + 36), use, font=B.font(19), fill=(170, 175, 230))
    # the approved picture: top-right corner, in the today row's spare swatch columns
    ref = Image.open(B.PICTURE).convert("RGBA")
    ref.thumbnail((sw_w - 10, TILE - 70), Image.LANCZOS)
    rx, ry = left + 3 * TILE + 20 + 3 * sw_w, head + 10
    im.paste(ref, (rx, ry), ref)
    d.multiline_text((rx + ref.width // 2, ry + ref.height + 6), "approved picture\n(art/gen/artbook/bellwing.png)",
                     font=B.font(18), fill=(150, 200, 255), anchor="ma", align="center")
    im.save(path)
    return im.size


def game_sheet(cells, path):
    head, left = 190, 330
    tw = cells["dark"][0][0].width
    tiny = cells["dark"][0][1].width
    gap = 40
    cw = tw + gap
    W = left + 2 * cw + 2 * (tiny + 30) + 900
    rh = max(tw, 260) + 60
    H = head + len(ROWS) * rh + 20
    im = Image.new("RGB", (W, H), GROUND)
    d = ImageDraw.Draw(im)
    d.rectangle([0, 0, W, head], fill=(30, 24, 92))
    d.text((28, 12), "bellwing palettes at game size", font=B.font(72), fill=(235, 238, 255))
    d.multiline_text((28, 104), "10 px a 125 mm game voxel (rendered at 160 px, averaged 16 x 16), enlarged 8x nearest "
                     "neighbour;\neach tile 3 game voxels across; the two small tiles are actual size",
                     font=B.font(30), fill=(150, 200, 255), spacing=8)
    for j, r in enumerate(ROWS):
        y0 = head + j * rh
        if j:
            d.line([(16, y0), (W - 16, y0)], fill=(52, 42, 112), width=3)
        row_title(d, r, 24, y0 + 30, left - 40)
        for v, (big, small) in enumerate(cells[r]):
            x = left + v * cw
            d.text((x + tw // 2, y0 + 24), GVIEWS[v][0], font=B.font(24), fill=(170, 175, 230), anchor="mm")
            im.paste(big, (x, y0 + 48))
            sx = left + 2 * cw + v * (tiny + 30)
            im.paste(small, (sx, y0 + 48 + tw // 2 - tiny // 2))
        if r in MASSES:
            tx = left + 2 * cw + 2 * (tiny + 30) + 10
            d.text((tx, y0 + 60), "what survives:", font=B.font(26), fill=(170, 175, 230))
            d.multiline_text((tx, y0 + 100), MASSES[r], font=B.font(26), fill=(235, 238, 255), spacing=10)
    im.save(path)
    return im.size


def game_render(xyz, rgb, az, el, centre):
    hi_px, k, tile_vox = 2.5, 16, 3
    hi = int(tile_vox * B.PER_WORLD * hi_px)
    img, cov = K.render(xyz, rgb, K.camera(az, el), hi_px, (hi, hi), centre)
    small = Image.fromarray(K.over(*K.reduce(img, cov, k), GROUND))
    return small.resize((small.width * 8, small.height * 8), Image.NEAREST), small


def main():
    xyz, mats, _pieces, rim_y = B.build("hovering")
    vc = R.vane_coords(xyz, mats, rim_y)
    centre = (xyz.min(axis=0) + xyz.max(axis=0) + 1) / 2
    big, small = {}, {}
    for r in ROWS:
        hexes = colour(xyz, mats, rim_y, vc, r)
        rgb = R.rgb_of(hexes)
        if r != "dark":
            mm, pal = R.as_materials(hexes)
            path = os.path.join(HERE, f"bellwing-pal-{r}-hovering.glb")
            quads, size = K.write_glb(path, xyz, mm, pal, B.VOXEL_MM / 1000, f"bellwing-pal-{r}-hovering")
            print(os.path.basename(path), len(pal), "colours", quads, "rectangles", size, "bytes")
            print("  vane colours", len(set(hexes[vc[0]].tolist())))
        big[r] = [render(xyz, rgb, az, el, centre) for _, az, el in VIEWS]
        small[r] = [game_render(xyz, rgb, az, el, centre) for _, az, el in GVIEWS]
        print(r, [f"{h} {u}" for h, u in swatches(r)])
    print("sheet", big_sheet(big, os.path.join(HERE, "bellwing-palette-sheet.png")))
    print("game", game_sheet(small, os.path.join(HERE, "bellwing-palette-game-size.png")))


if __name__ == "__main__":
    main()
