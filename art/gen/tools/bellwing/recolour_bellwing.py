#!/usr/bin/env python3
"""BELLWING-RECOLOUR: the hovering bellwing with lighter body colours and iridescent-looking
vanes, as options for the owner to judge. Geometry is build_bellwing.py's, untouched: only the
colour of each voxel changes.

    python3 recolour_bellwing.py

Writes bellwing-<light>-<sheen>-hovering.glb (six), bellwing-recolour-sheet.png and
bellwing-recolour-game-size.png, and prints every colour used. Plain Python; no window, no GPU.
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
import voxkit as K  # noqa: E402

GROUND = (20, 12, 48)

# ---------------------------------------------------------------- OKLab / OKLCH


def _lin(c):
    c = c / 255.0
    return np.where(c <= 0.04045, c / 12.92, ((c + 0.055) / 1.055) ** 2.4)


def _srgb(c):
    return np.where(c <= 0.0031308, 12.92 * c, 1.055 * np.clip(c, 0, None) ** (1 / 2.4) - 0.055) * 255.0


def rgb_to_oklch(rgb):
    r, g, b = _lin(np.asarray(rgb, float))
    l = 0.4122214708 * r + 0.5363325363 * g + 0.0514459929 * b
    m = 0.2119034982 * r + 0.6806995451 * g + 0.1073969566 * b
    s = 0.0883024619 * r + 0.2817188376 * g + 0.6299787005 * b
    l, m, s = np.cbrt(l), np.cbrt(m), np.cbrt(s)
    L = 0.2104542553 * l + 0.7936177850 * m - 0.0040720468 * s
    a = 1.9779984951 * l - 2.4285922050 * m + 0.4505937099 * s
    bb = 0.0259040371 * l + 0.7827717662 * m - 0.8086757660 * s
    return L, math.hypot(a, bb), math.degrees(math.atan2(bb, a)) % 360


def _oklch_lin(L, C, h):
    a, b = C * math.cos(math.radians(h)), C * math.sin(math.radians(h))
    l, m, s = (L + 0.3963377774 * a + 0.2158037573 * b) ** 3, (L - 0.1055613458 * a - 0.0638541728 * b) ** 3, \
        (L - 0.0894841775 * a - 1.2914855480 * b) ** 3
    return np.array([4.0767416621 * l - 3.3077115913 * m + 0.2309699292 * s,
                     -1.2684380046 * l + 2.6097574011 * m - 0.3413193965 * s,
                     -0.0041960863 * l - 0.7034186147 * m + 1.7076147010 * s])


def oklch_to_hex(L, C, h):
    """In gamut by lowering chroma only (hue and lightness kept)."""
    lo, hi = 0.0, C
    if np.all((_oklch_lin(L, C, h) >= -1e-4) & (_oklch_lin(L, C, h) <= 1 + 1e-4)):
        lo = C
    else:
        for _ in range(30):
            mid = (lo + hi) / 2
            c = _oklch_lin(L, mid, h)
            if np.all((c >= -1e-4) & (c <= 1 + 1e-4)):
                lo = mid
            else:
                hi = mid
    v = np.clip(np.round(_srgb(np.clip(_oklch_lin(L, lo, h), 0, 1))), 0, 255).astype(int)
    return "#%02X%02X%02X" % tuple(v)


def hexrgb(h):
    return K.srgb_u8(h)


# ---------------------------------------------------------------- the options

# Body lift: OKLab lightness L -> L ** gamma (dark colours rise most, the order and the ratios
# between neighbours are kept, so fold lines stay darker than the bell and spots paler), and
# chroma x chroma_gain (then lowered only if the colour leaves sRGB). Hue never changes.
LIGHT = {
    "dark": dict(gamma=1.0, chroma=1.0, text="today's colours"),
    "light-a": dict(gamma=0.80, chroma=1.10, text="modest lift  (L^0.80, chroma x1.10)"),
    "light-b": dict(gamma=0.64, chroma=1.20, text="clearly lighter  (L^0.64, chroma x1.20)"),
    "light-c": dict(gamma=0.50, chroma=1.28, text="lightest  (L^0.50, chroma x1.28)"),
}
BODY = [n for n in B.M if n.startswith(("bell-", "rim-lip", "underside-", "wing-root", "siphon-"))]
VANE_FILL = [B.M["vane-inner"], B.M["vane-outer"]]
VANE_VEIN = B.M["vane-vein"]
EDGE = [B.M["leading-edge-inner"], B.M["leading-edge-outer"]]


def lift(hexs, gamma, gain):
    """Colours already bright (the magenta lip and underside, the peach siphon) take only part of
    the lift, w = (0.85 - L) / 0.40 clipped to 0.4..1, so they stay saturated and do not wash to pink."""
    L, C, h = rgb_to_oklch(hexrgb(hexs))
    w = min(max((0.85 - L) / 0.40, 0.4), 1.0)
    return oklch_to_hex(L + (L ** gamma - L) * w, C * gain, h)


def body_colours(light):
    p = LIGHT[light]
    return {n: lift(dict((a, c) for a, c, _ in B.PALETTE)[n], p["gamma"], p["chroma"]) for n in BODY}


# sheen-1: one smooth sweep root -> tip, OKLCH stops (tau along the vane, L, C, hue)
SWEEP = [(0.00, 0.74, 0.140, 305.0),   # violet at the root
         (0.30, 0.77, 0.130, 278.0),   # blue-violet
         (0.55, 0.81, 0.120, 250.0),   # blue
         (0.78, 0.85, 0.110, 220.0),   # cyan-blue
         (0.92, 0.88, 0.105, 195.0),   # cyan
         (1.00, 0.90, 0.100, 170.0)]   # a touch of mint at the tip
SWEEP_STEPS = 20

# sheen-2: interference colours, a cycle the bands walk through (L, C, hue): soap-film order
# kept to the palette family (no green-yellow or gold: the warm accent belongs to the siphon)
FILM = [(0.82, 0.150, 340.0),   # pink-magenta
        (0.78, 0.140, 300.0),   # violet
        (0.80, 0.120, 265.0),   # blue
        (0.86, 0.110, 215.0),   # cyan
        (0.90, 0.100, 175.0),   # mint
        (0.92, 0.060, 290.0)]   # pale lilac, nearly white (the film's thin, bright band)
FILM_STEPS = 18
VEIN_DROP = 0.08   # veins: the local colour, this much darker in OKLab L


def interp_stops(t, stops):
    ts = [s[0] for s in stops]
    i = min(max(int(np.searchsorted(ts, t, side="right")) - 1, 0), len(stops) - 2)
    u = (t - ts[i]) / (ts[i + 1] - ts[i])
    a, b = stops[i], stops[i + 1]
    dh = ((b[3] - a[3] + 180) % 360) - 180
    return a[1] + (b[1] - a[1]) * u, a[2] + (b[2] - a[2]) * u, a[3] + dh * u


def film(phase):
    n = len(FILM)
    x = (phase % 1.0) * n
    i = int(x) % n
    u = x - int(x)
    a, b = FILM[i], FILM[(i + 1) % n]
    dh = ((b[2] - a[2] + 180) % 360) - 180
    return a[0] + (b[0] - a[0]) * u, a[1] + (b[1] - a[1]) * u, a[2] + dh * u


# ---------------------------------------------------------------- vane coordinates


def vane_coords(xyz, mats, rim_y):
    """For each vane cell (fill, vein, leading edge): which vane (0..3), tau root->tip, the
    position along the vane `s` in voxels, the chord share 0 trailing .. 1 leading, and the
    signed distance from the midrib in voxels. Recomputed from build_bellwing's own frames."""
    pose = B.POSES["hovering"]
    sel = np.isin(mats, VANE_FILL + [VANE_VEIN] + EDGE)
    P = (xyz[sel] - np.array([0, rim_y, 0]) + 0.5).astype(np.float32)
    best = np.full(len(P), np.inf)
    out = np.zeros((len(P), 5))
    k = 0
    for side in (1, -1):
        for upper in (True, False):
            A, u, c, n = B.vane_frame(pose, side, upper)
            L = B.VANE["upper_len"] if upper else B.VANE["lower_len"]
            w = B.VANE["width"] * L
            q = K.local(P, A, np.stack([u, c, n]))
            s, qc, qn = q[:, 0], q[:, 1], q[:, 2]
            tau = s / L
            bulge = np.clip(np.sin(math.pi * np.clip(tau, 0, 1) ** 1.15), 0, 1)
            lead, trail = w * bulge ** 0.8, -B.VANE["trail"] * w * bulge
            score = np.abs(qn) + 10 * (np.clip(-tau, 0, None) + np.clip(tau - 1, 0, None))
            f = np.clip((qc - trail) / np.maximum(lead - trail, 1e-3), 0, 1)
            take = score < best
            best[take] = score[take]
            out[take] = np.stack([np.full(len(P), k if upper else k + 1), np.clip(tau, 0, 1), s, f, qc - 0.15 * lead], 1)[take]
        k += 2
    return sel, out


# ---------------------------------------------------------------- colouring


def colour(xyz, mats, rim_y, vc, light, sheen):
    """Per-voxel sRGB hex for one option. Returns (hex list per voxel)."""
    sel, V = vc
    pal = dict((a, c) for a, c, _ in B.PALETTE)
    body = body_colours(light)
    names = {i: n for n, i in B.M.items()}
    hexes = np.array([body.get(names[m], pal[names[m]]) for m in mats], dtype=object)
    if sheen == "original":
        return hexes
    idx = np.nonzero(sel)[0]
    vm = mats[sel]
    for j, (gi, m) in enumerate(zip(idx, vm)):
        if m in EDGE:
            continue  # the cyan leading edge is kept as it is
        vane, tau, s, f, dmid = V[j]
        if sheen == "sheen-1":
            t = round(tau * SWEEP_STEPS) / SWEEP_STEPS
            L, C, h = interp_stops(t, SWEEP)
        else:
            # bands between the chevron veins (build_bellwing's vein law), shifted across the chord
            # either side of the midrib, plus a slow wobble: soap-film patches that follow the veins
            band = math.floor((s - 1.1 * abs(dmid)) / B.VANE["vein_step"])
            wob = 0.5 * math.sin(0.23 * s + 0.9 * f * math.pi) + 0.3 * math.sin(0.11 * s * (1 + vane * 0.13) + 1.7)
            phase = 0.30 * band + (0.17 if dmid > 0 else 0.0) + 0.22 * f + 0.12 * wob + 0.05 * vane
            phase = round(phase * FILM_STEPS) / FILM_STEPS
            L, C, h = film(phase)
        if m == VANE_VEIN:
            L -= VEIN_DROP
        hexes[gi] = oklch_to_hex(L, C, h)
    return hexes


def as_materials(hexes):
    uniq = sorted(set(hexes.tolist()))
    assert len(uniq) < 255, len(uniq)
    index = {h: i + 1 for i, h in enumerate(uniq)}
    return np.array([index[h] for h in hexes], dtype=np.uint8), [(f"c{i + 1:03d}-{h[1:]}", h, False) for i, h in enumerate(uniq)]


# ---------------------------------------------------------------- pictures

ROWS = ["dark", "light-a", "light-b", "light-c"]
COLS = ["original", "sheen-1", "sheen-2"]
COL_TEXT = {"original": "original vanes", "sheen-1": "sheen-1\nhue sweep root to tip",
            "sheen-2": "sheen-2\ninterference bands"}
VIEWS = (("three-quarter", 40.0, 25.0), ("straight above", 0.0, 90.0))


def rgb_of(hexes):
    return np.array([hexrgb(h) for h in hexes], dtype=float)


def big_render(xyz, rgb, az, el, px, size, centre):
    img, cov = K.render(xyz, rgb, K.camera(az, el), px * 2, (size[0] * 2, size[1] * 2), centre)
    return Image.fromarray(K.over(*K.reduce(img, cov, 2), GROUND))


def game_render(xyz, rgb, az, el, centre, tile_vox=3):
    hi_px, k = 2.5, 16   # 160 px a game voxel, averaged 16 x 16 -> 10 px a game voxel
    hi = int(tile_vox * B.PER_WORLD * hi_px)
    img, cov = K.render(xyz, rgb, K.camera(az, el), hi_px, (hi, hi), centre)
    small = Image.fromarray(K.over(*K.reduce(img, cov, k), GROUND))
    return small.resize((small.width * 8, small.height * 8), Image.NEAREST)


def grid_sheet(cells, title, sub, path, kind):
    """cells[(row, col)] = list of two PIL images (three-quarter, above)."""
    any_cell = next(iter(cells.values()))
    tw, th = any_cell[0].width, max(i.height for i in any_cell)
    gap = 16
    cw, chh = max(2 * tw + gap + 40, 820), th + 60
    head, lab, left = 170, 110, 360
    W, H = left + len(COLS) * cw + 20, head + lab + len(ROWS) * chh + 20
    im = Image.new("RGB", (W, H), GROUND)
    d = ImageDraw.Draw(im)
    d.rectangle([0, 0, W, head], fill=(30, 24, 92))
    d.text((28, 14), title, font=B.font(60), fill=(235, 238, 255))
    d.text((28, 100), sub, font=B.font(32), fill=(150, 200, 255))
    for i, c in enumerate(COLS):
        d.multiline_text((left + i * cw + cw // 2, head + lab // 2), COL_TEXT[c], font=B.font(40), fill=(235, 238, 255), anchor="mm", align="center")
    for j, r in enumerate(ROWS):
        y0 = head + lab + j * chh
        d.text((24, y0 + chh // 2 - 30), r, font=B.font(58), fill=(235, 238, 255), anchor="lm")
        d.multiline_text((24, y0 + chh // 2 + 30), LIGHT[r]["text"].replace("  (", "\n("), font=B.font(26),
                         fill=(150, 200, 255), anchor="la")
        for i, c in enumerate(COLS):
            x0 = left + i * cw + (cw - 2 * tw - gap) // 2
            if (r, c) not in cells:
                continue
            for v, img in enumerate(cells[(r, c)]):
                im.paste(img, (x0 + v * (tw + gap), y0 + 40 + (th - img.height) // 2))
                d.text((x0 + v * (tw + gap) + tw // 2, y0 + 20), VIEWS[v][0], font=B.font(26), fill=(170, 175, 230), anchor="mm")
        if j:
            d.line([(20, y0), (W - 20, y0)], fill=(45, 36, 100), width=2)
    # the approved picture in the original-vanes column below the dark row
    ref = Image.open(B.PICTURE).convert("RGBA")
    box_w, box_h = cw - 40, (len(ROWS) - 1) * chh - 220
    ref.thumbnail((box_w, box_h), Image.LANCZOS)
    rx = left + cw // 2 - ref.width // 2
    ry = head + lab + chh + 40
    im.paste(ref, (rx, ry), ref)
    d.multiline_text((left + cw // 2, ry + ref.height + 20),
                     "the approved picture, art/gen/artbook/bellwing.png\n(for reference; not to scale)"
                     + ("" if kind == "big" else "\nshown full size here, not at game size"),
                     font=B.font(28), fill=(150, 200, 255), anchor="ma", align="center")
    im.save(path)
    return im.size


def main():
    xyz, mats, _pieces, rim_y = B.build("hovering")
    vc = vane_coords(xyz, mats, rim_y)
    print("vane cells", int(vc[0].sum()))
    centre = (xyz.min(axis=0) + xyz.max(axis=0) + 1) / 2
    big, small = {}, {}
    report = {}
    for r in ROWS:
        report[r] = body_colours(r)
        for c in COLS:
            if c == "original" and r != "dark":
                continue
            hexes = colour(xyz, mats, rim_y, vc, r, c)
            rgb = rgb_of(hexes)
            if r != "dark" and c != "original":
                mm, pal = as_materials(hexes)
                path = os.path.join(HERE, f"bellwing-{r}-{c}-hovering.glb")
                quads, size = K.write_glb(path, xyz, mm, pal, B.VOXEL_MM / 1000, f"bellwing-{r}-{c}-hovering")
                print(os.path.basename(path), len(pal), "colours", quads, "rectangles", size, "bytes")
            big[(r, c)] = [big_render(xyz, rgb, az, el, 5, (660, 660), centre) for _, az, el in VIEWS]
            small[(r, c)] = [game_render(xyz, rgb, az, el, centre) for _, az, el in VIEWS]
            if c == "sheen-1" and r == "dark":
                report["sheen-1 vane colours"] = sorted(set(hexes[vc[0]].tolist()))
            if c == "sheen-2" and r == "dark":
                report["sheen-2 vane colours"] = sorted(set(hexes[vc[0]].tolist()))
    s1 = grid_sheet(big, "bellwing  ·  lighter body and iridescent-looking vanes: options",
                    "hovering pose; geometry unchanged, only voxel colours; rows = body lightness, columns = vanes; "
                    "every view at 5 px a model voxel, on the ground colour (20, 12, 48)",
                    os.path.join(HERE, "bellwing-recolour-sheet.png"), "big")
    s2 = grid_sheet(small, "bellwing recolour options at game size",
                    "10 px a 125 mm game voxel (rendered at 160, averaged 16 x 16), then enlarged 8x nearest neighbour; "
                    "each tile is 3 game voxels across",
                    os.path.join(HERE, "bellwing-recolour-game-size.png"), "small")
    print("sheets", s1, s2)
    for k, v in report.items():
        print(k, v)


if __name__ == "__main__":
    main()
