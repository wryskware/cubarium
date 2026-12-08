"""Round 2 candidates (BUILD-MODELS-2, 2026-11-26): the colony's buildings as fine voxel models,
each in three makes (ship tech, wood, stone), and the drone-set beacon and designation markers.
None is picked; the look is Wrysk's. Every colour and size here is an option, not a decision.

One function per model. See `finelib.py` for the frame: coordinates are fine voxels (7.8125 mm),
`C` = 16 is one world cell (0.125 m), boxes are half-open, the anchor (0, 0, 0) is the low corner
of the air cell over the origin face, +y up, the front faces -z. A colonist is 128 voxels tall.
"""

import math

import numpy as np

from finelib import C, Fine


def M(name, title, idea, subject, make, letter, parent):
    return Fine(name, title, idea, subject=subject, make=make, letter=letter, parent=parent)


# --- props shared by several models ---------------------------------------------------------

def sack(m, cx, y, cz, r=9, h=13, seed=0):
    m.ball((cx, y + h * 0.5, cz), (r, h * 0.5, r * 0.85), "sack")
    m.tone(cx - r - 1, y, cz - r - 1, cx + r + 1, y + h + 1, cz + r + 1, "sack", ["sack_dark"], cell=(3, 2, 3), seed=seed, share=0.2)
    m.box(cx - 2, y + h - 1, cz - 2, cx + 2, y + h + 2, cz + 2, "rope")


def log_z(m, x, y, z0, z1, r=6):
    """A log lying along z, bark on, its cut ends showing rings."""
    m.cyl("z", x, y, z0, z1, r, "bark_dark")
    m.tone(x - r, y - r, z0, x + r, y + r, z1, "bark_dark", ["bark"], cell=(2, 2, 9), seed=int(x + y), share=0.45)
    for z in (z0, z1 - 1):
        m.cyl("z", x, y, z, z + 1, r - 1.2, "wood_light")
        m.cyl("z", x, y, z, z + 1, r - 2.6, "wood_pale", r_in=r - 3.8)
        m.cyl("z", x, y, z, z + 1, 1.0, "wood")


def log_x(m, y, z, x0, x1, r=6):
    m.cyl("x", y, z, x0, x1, r, "bark_dark")
    m.tone(x0, y - r, z - r, x1, y + r, z + r, "bark_dark", ["bark"], cell=(9, 2, 2), seed=int(y + z), share=0.45)
    for x in (x0, x1 - 1):
        m.cyl("x", y, z, x, x + 1, r - 1.2, "wood_light")
        m.cyl("x", y, z, x, x + 1, r - 2.6, "wood_pale", r_in=r - 3.8)
        m.cyl("x", y, z, x, x + 1, 1.0, "wood")


def pole(m, x, z, y0, y1, r=3.2, seed=0):
    """An upright pole with its bark left on, the top cut pale."""
    m.cyl("y", x, z, y0, y1, r, "bark_dark")
    m.tone(x - r - 1, y0, z - r - 1, x + r + 1, y1, z + r + 1, "bark_dark", ["bark", "bark_b"], cell=(2, 10, 2), seed=seed, share=0.5)
    m.cyl("y", x, z, y1 - 1, y1, r - 1.0, "wood_light")


def lashing(m, x, y, z, r=4.6, h=5):
    m.cyl("y", x, z, y, y + h, r, "rope")
    m.tone(x - r - 1, y, z - r - 1, x + r + 1, y + h, z + r + 1, "rope", ["rope_dark"], cell=(1, 2, 1), seed=int(x + y), share=0.35)


def spear(m, base, tip, head="stone_light", shaft="wood_light"):
    b, t = np.array(base, float), np.array(tip, float)
    d = (t - b) / np.linalg.norm(t - b)
    m.beam(b, t, 1.5, shaft)
    m.beam(t - d * 4, t, 2.3, "rope")
    m.beam(t, t + d * 5, 2.6, head)
    m.beam(t + d * 5, t + d * 9, 1.6, head)
    m.beam(t + d * 9, t + d * 11, 0.9, head)


def stone_block(m, x0, y0, z0, x1, y1, z1, mat="stone", seed=0):
    m.rbox(x0, y0, z0, x1, y1, z1, 2, mat)
    m.tone(x0, y0, z0, x1, y1, z1, mat, ["stone_b", "stone_c"], cell=(3, 2, 3), seed=seed, share=0.3)


def soil_heap(m, cx, cz, r, h, seed=0):
    m.where(cx - r, 0, cz - r, cx + r, h + 1, cz + r,
            lambda X, Y, Z: Y < h * (1.0 - (np.hypot(X - cx, (Z - cz) * 1.15) / r) ** 1.6), "soil")
    m.tone(cx - r, 0, cz - r, cx + r, h + 1, cz + r, "soil", ["soil_dark"], cell=(2, 2, 2), seed=seed, share=0.35)


def pod(m, x0, y0, z0, x1, y1, z1, strip="glow_cyan", seed=0):
    """A fabricated container: pale moulded panels in a dark frame, ribbed sides, corner
    castings, a hatch on the front (-z) with a handle, a latch light and a status strip."""
    e = 5
    m.rbox(x0, y0, z0, x1, y1, z1, 3, "frame")
    m.box(x0 + e, y0 + e, z0, x1 - e, y1 - e, z1, "hull", only="frame")
    m.box(x0, y0 + e, z0 + e, x1, y1 - e, z1 - e, "hull", only="frame")
    m.box(x0 + e, y0, z0 + e, x1 - e, y1, z1 - e, "hull", only="frame")
    # ribs: the side and back panels pressed in every 8 voxels, the top along z
    for z in range(z0 + e + 3, z1 - e - 4, 8):
        for x in (x0, x1 - 1):
            m.clear(x, y0 + e + 2, z, x + 1, y1 - e - 2, z + 3)
        for x in (x0 + 1, x1 - 2):
            m.paint(x, y0 + e + 2, z, x + 1, y1 - e - 2, z + 3, "hull_shade")
    for x in range(x0 + e + 3, x1 - e - 4, 8):
        m.clear(x, y0 + e + 2, z1 - 1, x + 3, y1 - e - 2, z1)
        m.paint(x, y0 + e + 2, z1 - 2, x + 3, y1 - e - 2, z1 - 1, "hull_shade")
        m.clear(x, y1 - 1, z0 + e + 2, x + 3, y1, z1 - e - 2)
        m.paint(x, y1 - 2, z0 + e + 2, x + 3, y1 - 1, z1 - e - 2, "hull_shade")
    # corner castings
    for x in (x0, x1 - 6):
        for y in (y0, y1 - 6):
            for z in (z0, z1 - 6):
                m.paint(x, y, z, x + 6, y + 6, z + 6, "frame_dark")
    # the hatch: an outline pressed into the front panel, hinges, a handle, lights
    hx0, hx1, hy0, hy1 = x0 + e + 3, x1 - e - 3, y0 + e + 3, y1 - e - 3
    for (a0, b0, a1, b1) in ((hx0, hy0, hx1, hy0 + 1), (hx0, hy1 - 1, hx1, hy1), (hx0, hy0, hx0 + 1, hy1), (hx1 - 1, hy0, hx1, hy1)):
        m.paint(a0, b0, z0, a1, b1, z0 + 1, "hull_shade")
    for y in (hy0 + 4, hy1 - 8):
        m.box(hx0 - 2, y, z0 - 1, hx0 + 2, y + 4, z0, "metal_dark")
    m.box(hx1 - 8, hy0 + 6, z0 - 2, hx1 - 5, hy1 - 6, z0, "metal")
    m.box(hx1 - 8, hy0 + 6, z0 - 1, hx1 - 5, hy0 + 8, z0, "metal_dark")
    m.box(hx1 - 8, hy1 - 8, z0 - 1, hx1 - 5, hy1 - 6, z0, "metal_dark")
    if strip:
        m.paint(hx0 + 5, hy0 + 5, z0, hx1 - 14, hy0 + 9, z0 + 1, strip)
    m.paint(hx1 - 13, hy1 - 9, z0, hx1 - 10, hy1 - 6, z0 + 1, "glow_warm")
    m.paint(hx0 + 5, hy1 - 8, z0, hx0 + 17, hy1 - 5, z0 + 1, "decal")
    for k in range(3):
        m.paint(hx0 + 5 + 4 * k, hy1 - 13, z0, hx0 + 7 + 4 * k, hy1 - 11, z0 + 1, "frame_b")


# --- 1. store -------------------------------------------------------------------------------

def store_tech():
    m = M("store-tech-a", "Cargo pods",
          "the landing's own fabricated supply containers, stacked and reused as the store, a small tote of fruit "
          "open beside; assumes the ship brought them and that a store is opened at a hatch",
          "store", "tech", "a", "round 1 store A (cargo pods)")
    # feet under the lower pod
    for x in (4, 6 * C - 12):
        for z in (4, 4 * C - 12):
            m.box(x, 0, z, x + 8, 3, z + 8, "rubber")
    pod(m, 0, 3, 0, 6 * C, 3 + 3 * C, 4 * C, seed=1)
    pod(m, C, 3 + 3 * C, 2, 5 * C, 3 + 6 * C - 2, 4 * C - 2, strip="glow_cyan", seed=2)
    # lifting lugs on the top pod
    top = 3 + 6 * C - 2
    for x in (C + 10, 5 * C - 16):
        m.box(x, top, 26, x + 6, top + 4, 30, "metal")
        m.box(x + 1, top, 26, x + 5, top + 2, 30, "air")
    # a strap over the lower pod's free end
    m.box(5 * C + 4, 3, -1, 5 * C + 8, 3 + 3 * C + 1, 4 * C + 1, "decal_warm", only="air")
    # the open tote: a low tub with fruit, its lid leant on the pods
    tx0, tz0 = 6 * C + 8, 6
    m.rbox(tx0, 0, tz0, tx0 + 28, 20, tz0 + 28, 2, "hull_b", axes="y")
    m.box(tx0, 16, tz0, tx0 + 28, 20, tz0 + 28, "frame", only="hull_b")
    m.clear(tx0 + 3, 6, tz0 + 3, tx0 + 25, 20, tz0 + 25)
    for (dx, dz, dy) in ((8, 8, 0), (17, 9, 1), (9, 18, 1), (19, 19, 0), (13, 13, 4)):
        m.ball((tx0 + dx, 13 + dy, tz0 + dz), 5.2, "fruit")
    m.box(tx0 + 4, 0, tz0 + 34, tx0 + 26, 3, tz0 + 56, "hull_b")
    m.box(tx0 + 4, 3, tz0 + 34, tx0 + 26, 5, tz0 + 56, "frame")
    return m


def store_wood():
    m = M("store-wood-a", "Lean-to shed",
          "an open-fronted plank shed on corner posts under a sloping board roof, sacks, logs and stone inside and a "
          "shelf of food; assumes local timber and that the store is a place stock is set down in",
          "store", "wood", "a", "round 1 store B (timber lean-to shed)")
    W, D, P = 8 * C, 6 * C, 8
    FH, BH = 134, 102
    for z in (6, D - 14):
        m.box(-3, 0, z, W + 3, 4, z + 8, "wood_dark")
    m.planks(0, 4, 0, W, 7, D, run="z", across="x", w=8, seed=1)
    for (x, z, h) in ((0, 0, FH), (W - P, 0, FH), (0, D - P, BH), (W - P, D - P, BH)):
        m.box(x, 7, z, x + P, h, z + P, "wood_dark")
        m.tone(x, 7, z, x + P, h, z + P, "wood_dark", ["wood_c"], cell=(2, 13, 2), seed=x + z, share=0.3)
    slope = (FH - BH) / (D - P)
    ry = lambda Z: FH + 2 - Z * slope
    for x in (2, W - 5):
        m.planks(x, 7, P, x + 3, FH + 4, D - P, run="y", across="z", w=8, seed=3 + x)
        m.where(x, 7, P, x + 3, FH + 4, D - P, lambda X, Y, Z: Y > ry(Z) - 1, "air")
    m.planks(P, 7, D - 5, W - P, BH, D - 2, run="x", across="y", w=9, seed=5, joint=61)
    # plates on the posts, rafters, then the roof boards down the slope
    m.box(-4, FH, 1, W + 4, FH + 5, 7, "wood_dark")
    m.box(-4, BH, D - 7, W + 4, BH + 5, D - 1, "wood_dark")
    for x in (3, W // 2, W - 3):
        m.where(x - 3, 60, -12, x + 3, 170, D + 12, lambda X, Y, Z: (Y >= ry(Z) + 3) & (Y < ry(Z) + 7), "wood_dark")
    m.where(-C, 60, -C, W + C, 170, D + C, lambda X, Y, Z: (Y >= ry(Z) + 7) & (Y < ry(Z) + 10), "wood")
    m.planks(-C, 60, -C, W + C, 170, D + C, run="z", across="x", w=10, seed=7, only="wood")
    m.box(-C, int(ry(-C)) + 4, -C - 2, W + C, int(ry(-C)) + 11, -C, "wood_dark")
    # braces and pegs at the front
    m.beam((P + 1, FH - 26, 4), (P + 25, FH - 1, 4), 2.2, "wood_dark", square=True)
    m.beam((W - P - 1, FH - 26, 4), (W - P - 25, FH - 1, 4), 2.2, "wood_dark", square=True)
    for x in (3, W - 5):
        for y in (FH - 5, FH - 22, 14):
            m.box(x, y, -1, x + 2, y + 2, 0, "wood_pale")
    # the shelf along the back, on brackets
    m.planks(P, 62, D - 36, W - P, 65, D - 5, run="x", across="z", w=10, seed=9)
    for x in (P + 4, W // 2 - 2, W - P - 8):
        m.box(x, 52, D - 30, x + 4, 62, D - 5, "wood_dark")
        m.where(x, 52, D - 30, x + 4, 62, D - 5, lambda X, Y, Z: (Y - 52) < (D - 5 - Z) * 0.45 - 1, "air")
    # stock on the deck: a log stack left, sacks front right, stone blocks back right
    for x in (28, 41, 54):
        log_z(m, x, 13.5, 18, 76, r=6.5)
    for x in (34.5, 47.5):
        log_z(m, x, 25, 20, 78, r=6.5)
    log_z(m, 41, 36.5, 22, 74, r=6.5)
    sack(m, 76, 7, 26, r=10, h=15, seed=1)
    sack(m, 100, 7, 28, r=10, h=14, seed=2)
    sack(m, 89, 7, 50, r=10, h=14, seed=3)
    sack(m, 88, 19, 32, r=9, h=13, seed=4)
    stone_block(m, 68, 7, 64, 88, 19, 82, "stone", seed=4)
    stone_block(m, 92, 7, 66, 114, 18, 84, "stone_d", seed=5)
    stone_block(m, 78, 19, 68, 98, 29, 82, "stone_c", seed=6)
    # on the shelf: a basket of fruit, two jars, folded hides
    bx, bz = 28, D - 20
    m.cyl("y", bx, bz, 65, 74, 9, "wattle")
    m.weave(bx - 9, 65, bz - 9, bx + 9, 74, bz + 9, run="x", stake=4, withy=3)
    m.cyl("y", bx, bz, 67, 75, 7, "air")
    for (dx, dz, dy) in ((-3, -2, 0), (3, 1, 0), (0, 3, 1), (-1, -1, 4), (3, -4, 1)):
        m.ball((bx + dx, 72 + dy, bz + dz), 3.6, "fruit")
    for x in (56, 72):
        m.cyl("y", x, bz, 65, 78, 6, "earth")
        m.cyl("y", x, bz, 78, 81, 4.5, "earth_dark")
        m.cyl("y", x, bz, 81, 83, 5.5, "earth")
        m.tone(x - 7, 65, bz - 7, x + 7, 78, bz + 7, "earth", ["earth_b"], cell=(2, 1, 2), seed=x, share=0.3)
    m.box(88, 65, bz - 9, 112, 68, bz + 8, "hide")
    m.box(89, 68, bz - 8, 111, 71, bz + 7, "hide_b")
    m.box(90, 71, bz - 8, 110, 73, bz + 6, "hide")
    return m


def store_stone():
    m = M("store-stone-a", "Dry-stone granary",
          "a round dry-stone bin on a wider footing under a thatch cap, with a small plank hatch behind a stone step "
          "and lintel; assumes stock is sealed against weather and animals, and thatch from dried fronds",
          "store", "stone", "a", "round 1 store C (earth granary)")
    cx = cz = 3 * C
    R = 46
    m.cyl("y", cx, cz, 0, 12, R + 6, "stone")
    m.cyl("y", cx, cz, 12, 90, R, "stone")
    m.cyl("y", cx, cz, 90, 96, R + 2, "stone")
    # the hatch opening and its lintel and step are cut and set before the stones are laid
    hx0, hx1 = cx - 13, cx + 13
    m.box(hx0 - 5, 60, cz - R - 3, hx1 + 5, 68, cz - R + 8, "stone_light")
    m.box(hx0 - 4, 0, cz - R - 16, hx1 + 4, 8, cz - R - 4, "stone_light")
    m.drystone(cx - R - 8, 0, cz - R - 8, cx + R + 8, 12, cz + R + 8, seed=1, course=6, length=17, depth=13, polar=(cx, cz, R + 4))
    m.drystone(cx - R - 8, 12, cz - R - 8, cx + R + 8, 90, cz + R + 8, seed=2, course=7, length=13, depth=12, polar=(cx, cz, R))
    m.drystone(cx - R - 8, 90, cz - R - 8, cx + R + 8, 96, cz + R + 8, seed=3, course=6, length=19, depth=30, polar=(cx, cz, R), relief=False)
    m.box(hx0, 12, cz - R - 2, hx1, 60, cz - R + 6, "air")
    m.planks(hx0, 12, cz - R + 3, hx1, 60, cz - R + 6, run="y", across="x", w=7, seed=4)
    for y in (20, 48):
        m.box(hx0, y, cz - R + 2, hx1, y + 4, cz - R + 3, "wood_dark")
    m.box(hx1 - 7, 32, cz - R + 1, hx1 - 4, 40, cz - R + 3, "rope")
    m.tone(hx0 - 5, 60, cz - R - 3, hx1 + 5, 68, cz - R + 8, "stone_light", ["stone_c"], cell=(11, 6, 9), seed=5, share=0.3)
    m.tone(hx0 - 4, 0, cz - R - 16, hx1 + 4, 8, cz - R - 4, "stone_light", ["stone_c"], cell=(11, 6, 9), seed=6, share=0.3)
    # the cap: a thatch cone in three overlapping skirts, a timber finial
    for (y0, y1, r0, r1) in ((92, 112, R + 9, R - 6), (108, 130, R - 3, 22), (126, 150, 25, 5)):
        m.where(cx - r0 - 1, y0, cz - r0 - 1, cx + r0 + 1, y1, cz + r0 + 1,
                lambda X, Y, Z: np.hypot(X - cx, Z - cz) <= r0 + (r1 - r0) * (Y - y0) / (y1 - y0), "thatch")
    m.where(cx - R - 12, 92, cz - R - 12, cx + R + 12, 152, cz + R + 12,
            lambda X, Y, Z: (np.floor((np.arctan2(Z - cz, X - cx) + math.pi) * 20).astype(int) % 3 == 0), "thatch_b", only="thatch")
    m.where(cx - R - 12, 92, cz - R - 12, cx + R + 12, 152, cz + R + 12,
            lambda X, Y, Z: (np.floor((np.arctan2(Z - cz, X - cx) + math.pi) * 20).astype(int) % 7 == 3), "thatch_dark", only="thatch")
    for y in (92, 108, 126):
        m.paint(cx - R - 12, y, cz - R - 12, cx + R + 12, y + 2, cz + R + 12, "thatch_dark", only=["thatch", "thatch_b"])
    m.cyl("y", cx, cz, 146, 160, 3.2, "wood_dark")
    m.cyl("y", cx, cz, 148, 152, 6, "rope")
    return m


# --- 2. workbench ---------------------------------------------------------------------------

def bench_tech():
    m = M("bench-tech-a", "Fabricator bench",
          "the ship's fabricator as a console with a lit print bed under a gantry and a part half made, an ore hopper "
          "feeding it; assumes making is printed, not hand-worked",
          "bench", "tech", "a", "round 1 bench B (fabricator bench)")
    W, D, H = 5 * C, 4 * C, 56
    m.rbox(-2, 0, -2, W + 2, 6, D + 2, 2, "frame_dark", axes="y")
    m.rbox(0, 6, 0, W, H, D, 3, "hull")
    m.paint(0, 6, 0, W, 12, D, "frame")
    m.paint(0, H - 4, 0, W, H, D, "frame")
    # the front: a sloped-in control panel with a screen and keys, a drawer below
    m.box(8, 28, -1, W - 8, 44, 1, "frame_dark")
    m.box(11, 31, -1, 43, 41, 0, "glow_cyan")
    m.paint(13, 33, -1, 41, 34, 0, "frame_b")
    m.paint(13, 37, -1, 33, 38, 0, "frame_b")
    for k in range(4):
        m.box(48 + 6 * k, 37, -2, 52 + 6 * k, 41, 0, "hull_b")
    m.box(48, 31, -2, 52, 35, 0, "glow_magenta")
    m.box(54, 31, -2, 58, 35, 0, "glow_warm")
    m.box(60, 31, -2, 70, 35, 0, "metal")
    for (a0, b0, a1, b1) in ((10, 15, W - 10, 16), (10, 24, W - 10, 25), (10, 15, 11, 25), (W - 11, 15, W - 10, 25)):
        m.paint(a0, b0, 0, a1, b1, 1, "hull_shade")
    m.box(W // 2 - 8, 19, -2, W // 2 + 8, 21, 0, "metal")
    # side vents
    for y in range(18, 40, 5):
        for x in (0, W - 1):
            m.clear(x, y, 12, x + 1, y + 2, D - 12)
        for x in (1, W - 2):
            m.paint(x, y, 12, x + 1, y + 2, D - 12, "frame_dark")
    # the bed: a metal tray with a lit plate, a part half printed on it
    m.box(6, H, 6, W - 6, H + 3, D - 14, "metal_dark")
    m.box(9, H + 2, 9, W - 9, H + 4, D - 17, "frame_dark")
    for (a0, b0, a1, b1) in ((9, 9, W - 9, 11), (9, D - 19, W - 9, D - 17), (9, 9, 11, D - 17), (W - 11, 9, W - 9, D - 17)):
        m.paint(a0, H + 3, b0, a1, H + 4, b1, "glow_cyan")
    for x in range(21, W - 12, 12):
        m.paint(x, H + 3, 11, x + 1, H + 4, D - 19, "frame_b")
    for z in range(21, D - 20, 12):
        m.paint(11, H + 3, z, W - 11, H + 4, z + 1, "frame_b")
    m.cyl("y", W // 2 - 6, 26, H + 4, H + 12, 9, "hull_b", r_in=4.5)
    for a in range(8):
        ang = a * math.pi / 4
        m.box(W // 2 - 6 + 10.5 * math.cos(ang) - 1.5, H + 4, 26 + 10.5 * math.sin(ang) - 1.5,
              W // 2 - 6 + 10.5 * math.cos(ang) + 1.5, H + 12, 26 + 10.5 * math.sin(ang) + 1.5, "hull_b")
    m.where(W // 2 - 20, H + 9, 10, W // 2 + 10, H + 12, 42, lambda X, Y, Z: X > W // 2 - 4, "air", only="hull_b")
    # the gantry: two posts at the back, a beam, a carriage and its head over the part
    for x in (4, W - 9):
        m.box(x, H, D - 10, x + 5, 122, D - 5, "metal")
        m.paint(x, H, D - 10, x + 5, H + 6, D - 5, "frame")
        m.paint(x + 1, H + 10, D - 10, x + 4, 118, D - 9, "metal_dark")
    m.box(2, 118, D - 12, W - 2, 126, D - 3, "metal")
    m.paint(2, 121, D - 12, W - 2, 123, D - 11, "frame_dark")
    m.box(W // 2 - 14, 112, 14, W // 2 + 2, 126, D - 12, "frame")
    m.box(W // 2 - 12, 100, 20, W // 2, 112, 32, "hull")
    m.paint(W // 2 - 12, 104, 20, W // 2, 106, 32, "decal")
    m.box(W // 2 - 8, 92, 24, W // 2 - 4, 100, 28, "metal_light")
    m.box(W // 2 - 7, 89, 25, W // 2 - 5, 92, 27, "glow_warm")
    for z in range(34, D - 12, 4):
        m.box(W // 2 - 10, 110, z, W // 2 - 2, 112, z + 2, "rubber")
    # the hopper beside it: a dark bin on legs with ore, a feed pipe into the console
    hx = W + 6
    for x in (hx, hx + 22):
        for z in (6, 28):
            m.box(x, 0, z, x + 4, 18, z + 4, "metal")
    m.rbox(hx - 2, 18, 4, hx + 28, 40, 34, 2, "frame", axes="y")
    m.where(hx - 2, 18, 4, hx + 28, 30, 34, lambda X, Y, Z: (np.abs(X - hx - 13) + np.abs(Z - 19)) > 14 + (Y - 18) * 1.4, "air")
    m.clear(hx + 1, 26, 7, hx + 25, 40, 31)
    m.paint(hx - 2, 37, 4, hx + 28, 40, 34, "metal")
    for (dx, dz, dy, r, mat) in ((7, 12, 0, 5, "rock"), (17, 14, 1, 5.5, "stone_d"), (11, 23, 1, 5, "stone"), (20, 24, 0, 4.5, "rock"), (13, 17, 4, 4.5, "stone_b")):
        m.ball((hx + dx, 33 + dy, 4 + dz), r, mat)
    m.beam((hx + 2, 24, 19), (W - 1, 24, 19), 2.5, "rubber")
    m.paint(hx - 2, 22, 4, hx + 28, 24, 5, "decal_warm")
    return m


def bench_wood():
    m = M("bench-wood-a", "Trestle bench",
          "a thick plank top on two A-frame trestles with a vise, a saw, a mallet and a log half hewn, tools hung on a "
          "board behind; assumes hand tools and local timber",
          "bench", "wood", "a", "round 1 bench A (trestle bench)")
    W, D, TY = 7 * C, 3 * C, 52
    m.planks(0, TY, 0, W, TY + 6, D, run="x", across="z", w=12, seed=1, joint=0)
    m.box(0, TY, 0, 2, TY + 6, D, "wood_light")
    m.box(W - 2, TY, 0, W, TY + 6, D, "wood_light")
    for x in (16, W - 16):
        for (z0, z1) in ((2, 16), (D - 2, D - 16)):
            m.beam((x, 0, z0), (x, TY, z1), 2.8, "wood_dark", square=True)
        m.box(x - 3, 16, 8, x + 3, 21, D - 8, "wood_dark")
        m.box(x - 4, TY - 5, 10, x + 4, TY, D - 10, "wood_dark")
        for z in (11, D - 13):
            m.box(x - 4, 17, z, x - 3, 19, z + 2, "wood_pale")
    m.box(16, 16, D // 2 - 3, W - 16, 21, D // 2 + 3, "wood")
    m.tone(16, 16, D // 2 - 3, W - 16, 21, D // 2 + 3, "wood", ["wood_b", "wood_c"], cell=(9, 1, 2), seed=2, share=0.5)
    for x in (10, W - 12):
        m.box(x, 18, D // 2 - 1, x + 2, 20, D // 2 + 1, "wood_pale")
    # the vise on the left front corner
    m.box(4, TY - 8, -6, 22, TY + 6, -2, "wood_dark")
    m.box(4, TY - 8, -2, 22, TY + 6, 0, "metal_dark")
    m.cyl("z", 13, TY - 3, -12, -6, 2.2, "metal")
    m.beam((13, TY - 12, -10), (13, TY + 6, -10), 1.2, "metal_light")
    # on the top: a log half hewn square, a saw, a mallet, shavings
    log_x(m, TY + 13, 30, 40, 84, r=7)
    m.box(62, TY + 6, 22, 84, TY + 21, 38, "air")
    m.planks(62, TY + 7, 24, 84, TY + 19, 36, run="x", across="z", w=12, seed=3, mats=("wood_light", "wood_pale"))
    m.box(83, TY + 7, 24, 84, TY + 19, 36, "wood_pale")
    m.box(24, TY + 6, 5, 60, TY + 7, 13, "metal_light")
    m.where(24, TY + 6, 4, 60, TY + 7, 6, lambda X, Y, Z: (np.floor(X) % 3 == 0), "metal_light")
    m.box(60, TY + 6, 5, 72, TY + 10, 13, "wood_dark")
    m.clear(63, TY + 6, 7, 69, TY + 10, 11)
    m.cyl("z", 96, TY + 11, 6, 20, 4.5, "wood_dark")
    m.cyl("z", 96, TY + 11, 6, 7, 3.4, "wood_light")
    m.beam((96, TY + 11, 13), (96, TY + 7.5, 34), 1.6, "wood_light")
    for k in range(26):
        h = (k * 2654435761) & 0xFFFF
        x, z = 26 + h % 70, 14 + (h >> 7) % 30
        if not m.g[x + 96, TY + 6, z + 96]:
            m.box(x, TY + 6, z, x + 2 + (h >> 3) % 2, TY + 7, z + 1 + (h >> 5) % 2, "wood_pale")
    for k in range(18):
        h = (k * 40503 + 977) & 0xFFFF
        m.box(30 + h % 60, 0, -14 + (h >> 6) % 12, 32 + h % 60, 1, -13 + (h >> 6) % 12, "wood_pale")
    # the tool board behind: two posts, three boards, tools on pegs
    BZ = D + 4
    for x in (6, W - 12):
        m.box(x, 0, BZ, x + 6, 118, BZ + 6, "wood_dark")
    m.planks(0, 66, BZ - 3, W, 112, BZ, run="x", across="y", w=15, seed=5, joint=0)
    m.box(-2, 112, BZ - 5, W + 2, 116, BZ + 7, "wood_dark")
    # hammer, chisel, axe, a coil of rope, a small saw
    m.box(20, 82, BZ - 6, 23, 104, BZ - 4, "wood_light")
    m.box(15, 100, BZ - 7, 28, 107, BZ - 3, "metal")
    m.box(38, 80, BZ - 5, 41, 92, BZ - 4, "wood_light")
    m.box(38, 92, BZ - 5, 41, 104, BZ - 4, "metal_light")
    m.box(54, 74, BZ - 6, 57, 106, BZ - 4, "wood_light")
    m.where(48, 94, BZ - 6, 60, 108, BZ - 4, lambda X, Y, Z: (X < 57) & ((57 - X) * 0.9 > np.abs(Y - 101) - 3), "metal")
    m.cyl("z", 78, 92, BZ - 6, BZ - 3, 8.5, "rope", r_in=4.5)
    m.tone(68, 82, BZ - 6, 88, 102, BZ - 3, "rope", ["rope_dark"], cell=(2, 2, 3), seed=6, share=0.4)
    m.box(77, 100, BZ - 5, 79, 104, BZ - 3, "wood_pale")
    m.box(94, 96, BZ - 5, 106, 102, BZ - 4, "wood_dark")
    m.where(92, 74, BZ - 5, 108, 96, BZ - 4, lambda X, Y, Z: np.abs(X - 100) < 2 + (Y - 74) * 0.2, "metal_light")
    return m


def bench_stone():
    m = M("bench-stone-a", "Stone workstand",
          "a dressed stone slab on two dry-stone piers with a quern hollow and knapping flakes, a chopping stump with "
          "an axe in it and split wood beside; assumes heavy craft (knapping, grinding, splitting) outdoors",
          "bench", "stone", "a", "round 1 bench C (stone workstand)")
    W, D, TY = 6 * C, 3 * C, 50
    for (x0, x1, s) in ((4, 30, 1), (W - 30, W - 4, 2)):
        m.box(x0, 0, 5, x1, TY, D - 5, "stone")
        m.drystone(x0, 0, 5, x1, TY, D - 5, seed=s, course=7, length=12, depth=11)
    m.rbox(0, TY, 0, W, TY + 8, D, 2, "stone_light")
    m.tone(0, TY, 0, W, TY + 8, D, "stone_light", ["stone_c"], cell=(11, 6, 9), seed=3, share=0.3)
    # chipped edge
    for k in range(9):
        h = (k * 2654435761) & 0xFFFF
        m.clear(h % (W - 4), TY + 6, -0, h % (W - 4) + 3, TY + 8, 2)
    # the quern: a hollow with a rubbing stone in it
    m.ball((70, TY + 9, 26), (13, 4.5, 10), "air")
    m.ball((70, TY + 8, 26), (5.5, 4, 4.5), "stone_d")
    # a core being knapped, flakes, a hammerstone, an antler-like billet
    m.ball((24, TY + 12, 22), (6, 5, 5.5), "rock")
    m.clear(18, TY + 12, 16, 24, TY + 18, 22)
    m.ball((40, TY + 11, 34), 3.6, "stone_b")
    m.beam((30, TY + 9.5, 38), (46, TY + 9.5, 42), 1.6, "wood_pale")
    for k in range(12):
        h = (k * 2246822519 + 13) & 0xFFFF
        x, z = 8 + h % 30, 10 + (h >> 6) % 26
        if not m.g[x + 96, TY + 8, z + 96]:
            m.box(x, TY + 8, z, x + 1 + (h >> 3) % 2, TY + 9, z + 1 + (h >> 4) % 2, "rock" if k % 3 else "stone_d")
    for k in range(16):
        h = (k * 3266489917 + 5) & 0xFFFF
        m.box(6 + h % 44, 0, -10 + (h >> 6) % 8, 8 + h % 44, 1, -9 + (h >> 6) % 8, "rock")
    # the stump with the axe, and split wood
    sx, sz = W + 20, 22
    m.cyl("y", sx, sz, 0, 34, 12, "bark_dark")
    m.tone(sx - 13, 0, sz - 13, sx + 13, 34, sz + 13, "bark_dark", ["bark", "bark_b"], cell=(2, 9, 2), seed=4, share=0.5)
    m.cyl("y", sx, sz, 33, 34, 10.6, "wood_light")
    m.cyl("y", sx, sz, 33, 34, 7.5, "wood_pale", r_in=6)
    m.cyl("y", sx, sz, 33, 34, 3.5, "wood_pale", r_in=2.2)
    m.beam((sx - 2, 36, sz), (sx + 14, 62, sz - 3), 1.7, "wood_light")
    m.where(sx - 10, 32, sz - 2, sx + 2, 44, sz + 1, lambda X, Y, Z: (Y - 33) + (X - sx) * 0.5 < 7, "metal")
    m.paint(sx - 10, 32, sz - 2, sx - 6, 44, sz + 1, "metal_light")
    for k, (x, z, a) in enumerate(((sx - 6, sz + 22, 0.2), (sx + 6, sz + 26, -0.3), (sx + 2, sz + 34, 0.1))):
        p0 = (x - 12 * math.cos(a), 3.5 + (3 if k == 2 else 0), z - 12 * math.sin(a))
        p1 = (x + 12 * math.cos(a), 3.5 + (3 if k == 2 else 0), z + 12 * math.sin(a))
        m.beam(p0, p1, 3.4, "wood_light", square=True)
        m.tone(sx - 24, 0, sz + 12, sx + 24, 12, sz + 44, "wood_light", ["wood_pale", "wood_b"], cell=(5, 1, 1), seed=5 + k, share=0.4)
    return m


# --- 3. hunter's rack -----------------------------------------------------------------------
# The colonist stands on the origin face (x 0..C, z 0..C); the sim stacks the rack's cells one cell
# behind it (z from C).

def rack_tech():
    m = M("rack-tech-a", "Gear locker",
          "a fabricated gear wall: a clip board holding the ship's spears and a bow case over a charging rail, an "
          "equipment locker at its side and a muster light on a mast; assumes the first hunting kit came off the ship",
          "rack", "tech", "a", "round 1 rack C's locker and rack B's lamp, on rack A's layout")
    x0, x1, z0 = -2 * C, 3 * C, C + 4
    m.rbox(x0 - 2, 0, z0 - 4, x1 + 2, 7, z0 + 16, 2, "frame_dark", axes="y")
    for x in (x0, x1 - 6):
        m.box(x, 7, z0 + 4, x + 6, 132, z0 + 10, "frame")
        m.paint(x + 2, 12, z0 + 4, x + 4, 128, z0 + 5, "frame_b")
    m.box(x0 + 6, 30, z0 + 6, x1 - 6, 126, z0 + 9, "hull")
    for (a0, b0, a1, b1) in ((x0 + 6, 30, x1 - 6, 34), (x0 + 6, 122, x1 - 6, 126)):
        m.paint(a0, b0, z0 + 6, a1, b1, z0 + 9, "frame")
    for x in range(x0 + 14, x1 - 10, 12):
        m.paint(x, 36, z0 + 6, x + 1, 120, z0 + 7, "hull_shade")
    # two clip rails and the charging rail at the foot
    for y in (58, 104):
        m.box(x0 + 4, y, z0 + 2, x1 - 4, y + 5, z0 + 6, "metal")
        m.paint(x0 + 4, y + 2, z0 + 2, x1 - 4, y + 3, z0 + 3, "metal_dark")
    m.box(x0 + 4, 7, z0, x1 - 4, 16, z0 + 8, "frame")
    m.paint(x0 + 8, 11, z0, x1 - 8, 13, z0 + 1, "glow_cyan")
    # three spears in the clips: metal shafts with pale grips and bright heads
    for k, x in enumerate((x0 + 18, x0 + 34, x0 + 50)):
        m.box(x - 1, 16, z0 + 1, x + 2, 138, z0 + 4, "metal_light")
        m.box(x - 2, 62, z0, x + 3, 84, z0 + 5, "hull_b")
        m.paint(x - 2, 70, z0, x + 3, 72, z0 + 5, "decal")
        m.where(x - 4, 138, z0 + 1, x + 5, 154, z0 + 4, lambda X, Y, Z: np.abs(X - x - 0.5) < (154 - Y) * 0.28, "metal_light")
        m.paint(x - 1, 138, z0 + 1, x + 2, 141, z0 + 4, "glow_cyan")
        for y in (58, 104):
            m.box(x - 3, y, z0 - 1, x + 4, y + 5, z0 + 2, "frame_dark")
            m.clear(x - 1, y, z0 - 1, x + 2, y + 5, z0 + 1)
    # a bow case hung at the right
    m.rbox(x1 - 22, 40, z0 - 1, x1 - 9, 118, z0 + 5, 2, "frame_b")
    m.paint(x1 - 22, 76, z0 - 1, x1 - 9, 82, z0 + 5, "decal_warm")
    m.box(x1 - 18, 118, z0 + 1, x1 - 13, 122, z0 + 4, "metal")
    # the locker beside it
    lx = x1 + 4
    m.rbox(lx, 0, z0 - 2, lx + 2 * C, 92, z0 + 20, 3, "hull")
    m.paint(lx, 0, z0 - 2, lx + 2 * C, 6, z0 + 20, "frame")
    m.paint(lx, 86, z0 - 2, lx + 2 * C, 92, z0 + 20, "frame")
    for (a0, b0, a1, b1) in ((lx + 4, 10, lx + 28, 11), (lx + 4, 81, lx + 28, 82), (lx + 4, 10, lx + 5, 82), (lx + 27, 10, lx + 28, 82)):
        m.paint(a0, b0, z0 - 2, a1, b1, z0 - 1, "hull_shade")
    m.box(lx + 22, 40, z0 - 4, lx + 25, 56, z0 - 2, "metal")
    m.paint(lx + 8, 70, z0 - 2, lx + 20, 74, z0 - 1, "glow_cyan")
    m.paint(lx + 8, 62, z0 - 2, lx + 16, 65, z0 - 1, "decal")
    for y in range(16, 34, 4):
        m.clear(lx + 8, y, z0 - 2, lx + 20, y + 2, z0 - 1)
        m.paint(lx + 8, y, z0 - 1, lx + 20, y + 2, z0, "frame_dark")
    # the muster light on its mast, above the locker
    m.box(lx + 13, 92, z0 + 6, lx + 19, 150, z0 + 12, "metal")
    m.paint(lx + 13, 92, z0 + 6, lx + 19, 98, z0 + 12, "frame")
    m.rbox(lx + 9, 150, z0 + 2, lx + 23, 154, z0 + 16, 2, "frame", axes="y")
    m.rbox(lx + 10, 154, z0 + 3, lx + 22, 170, z0 + 15, 2, "glow_cyan", axes="y")
    m.rbox(lx + 9, 170, z0 + 2, lx + 23, 174, z0 + 16, 2, "frame", axes="y")
    m.box(lx + 15, 174, z0 + 8, lx + 17, 186, z0 + 10, "metal_light")
    return m


def rack_wood():
    m = M("rack-wood-a", "Weapon rack",
          "two bark-on posts and two lashed rails with spears leant on it, a bow, a quiver and a hide bag hung; "
          "assumes the equipment is what the rack shows, made by hand",
          "rack", "wood", "a", "round 1 rack A (weapon rack)")
    x0, x1, zc = -2 * C + 4, 3 * C - 4, C + 10
    for x in (x0, x1):
        m.rbox(x - 9, 0, zc - 8, x + 9, 5, zc + 9, 2, "stone_d", axes="y")
        pole(m, x, zc, 0, 140, r=3.6, seed=int(x))
    for y in (52, 112):
        m.box(x0 - 8, y, zc - 6, x1 + 8, y + 5, zc - 3, "wood")
        m.tone(x0 - 8, y, zc - 6, x1 + 8, y + 5, zc - 3, "wood", ["wood_b", "wood_c"], cell=(11, 1, 1), seed=y, share=0.5)
        m.box(x0 - 8, y, zc - 6, x0 - 7, y + 5, zc - 3, "wood_pale")
        m.box(x1 + 7, y, zc - 6, x1 + 8, y + 5, zc - 3, "wood_pale")
        for x in (x0, x1):
            lashing(m, x, y - 1, zc - 1, r=5.6, h=7)
    # three spears leant from behind against the top rail
    for k, x in enumerate((x0 + 16, x0 + 30, x1 - 14)):
        spear(m, (x + (k - 1) * 2, 0, zc + 22), (x, 150 + 5 * (k % 2), zc - 1))
    # the bow, hung on a peg on the front of the top rail, and its string
    bx = x0 + 38
    m.where(bx - 14, 56, zc - 10, bx + 6, 118, zc - 7,
            lambda X, Y, Z: np.abs(np.hypot((X - bx + 46), (Y - 87) * 1.0) - 50) < 1.6, "wood_dark")
    m.box(bx - 10, 57, zc - 9, bx - 9, 117, zc - 8, "rope")
    m.box(bx + 2, 84, zc - 10, bx + 5, 91, zc - 7, "hide_dark")
    m.box(bx - 1, 113, zc - 9, bx + 2, 116, zc - 6, "wood_pale")
    # a quiver on the left with fletched arrows
    qx = x0 + 12
    m.cyl("y", qx, zc - 11, 62, 106, 5, "hide")
    m.tone(qx - 6, 62, zc - 17, qx + 6, 106, zc - 5, "hide", ["hide_b"], cell=(2, 5, 2), seed=1, share=0.4)
    m.cyl("y", qx, zc - 11, 100, 104, 5.6, "hide_dark")
    m.cyl("y", qx, zc - 11, 62, 65, 5.6, "hide_dark")
    for (dx, dz, c) in ((-2, -1, "cloth_light"), (2, 0, "cloth"), (0, 2, "cloth_light")):
        m.box(qx + dx, 106, zc - 11 + dz, qx + dx + 1, 118, zc - 10 + dz, "wood_light")
        m.box(qx + dx - 1, 112, zc - 11 + dz, qx + dx + 2, 118, zc - 10 + dz, c)
    m.beam((qx, 104, zc - 8), (qx + 3, 114, zc - 5), 0.9, "rope")
    # a hide bag on the right post and a coil of rope on the lower rail
    m.ball((x1 - 2, 84, zc - 9), (8, 10, 5), "hide_b")
    m.box(x1 - 9, 88, zc - 14, x1 + 5, 92, zc - 12, "hide_dark")
    m.beam((x1 - 2, 94, zc - 9), (x1, 112, zc - 4), 1.0, "rope")
    m.cyl("z", x0 + 30, 46, zc - 9, zc - 6, 8, "rope", r_in=4.2)
    m.tone(x0 + 20, 36, zc - 9, x0 + 40, 56, zc - 6, "rope", ["rope_dark"], cell=(2, 2, 3), seed=2, share=0.4)
    m.clear(0, 0, 0, C, 6, C)
    return m


def rack_stone():
    m = M("rack-stone-a", "Cairn rack",
          "two dry-stone piers with timber rails socketed between them, spears leant on the top rail, a hide hung to "
          "dry and stone points laid on a slab; assumes stone uprights and that only the rails need timber",
          "rack", "stone", "a", "new (round 1 rack A's layout in stone)")
    x0, x1, zc = -2 * C + 2, 3 * C - 2, C + 12
    for k, x in enumerate((x0, x1)):
        m.where(x - 13, 0, zc - 12, x + 13, 96, zc + 12,
                lambda X, Y, Z: np.maximum(np.abs(X - x), np.abs(Z - zc)) <= 12.5 - Y * 0.035, "stone")
        m.drystone(x - 13, 0, zc - 12, x + 13, 96, zc + 12, seed=10 + k, course=7, length=11, depth=11)
        m.rbox(x - 12, 96, zc - 11, x + 12, 102, zc + 11, 2, "stone_light")
        m.tone(x - 12, 96, zc - 11, x + 12, 102, zc + 11, "stone_light", ["stone_c"], cell=(11, 6, 9), seed=k, share=0.3)
    for y in (46, 86):
        m.cyl("x", y + 3, zc - 4, x0 + 4, x1 - 4, 3.2, "bark_dark")
        m.tone(x0, y - 1, zc - 8, x1, y + 8, zc, "bark_dark", ["bark", "bark_b"], cell=(9, 2, 2), seed=y, share=0.5)
    for k, x in enumerate((x0 + 22, x0 + 36, x1 - 24)):
        spear(m, (x - (k - 1) * 2, 0, zc + 24), (x, 148 + 6 * (k % 2), zc - 3))
    # a hide hung over the lower rail, front side
    hx = x0 + 44
    m.where(hx - 12, 22, zc - 9, hx + 12, 54, zc - 7,
            lambda X, Y, Z: np.abs(X - hx) < 11.5 - np.maximum(0, 30 - Y) * 0.25 + 1.2 * np.sin(Y * 0.7), "hide")
    m.box(hx - 11, 50, zc - 9, hx + 11, 54, zc - 1, "hide")
    m.tone(hx - 13, 22, zc - 9, hx + 13, 54, zc - 1, "hide", ["hide_b", "hide_dark"], cell=(3, 4, 1), seed=3, share=0.35)
    # a slab on the ground with knapped points
    m.rbox(x0 + 16, 0, zc - 22, x0 + 40, 5, zc - 8, 2, "stone_light", axes="y")
    for k, (dx, dz) in enumerate(((4, 3), (11, 6), (18, 2), (15, 9))):
        m.where(x0 + 16 + dx - 3, 5, zc - 22 + dz - 1, x0 + 16 + dx + 4, 6, zc - 22 + dz + 3,
                lambda X, Y, Z: np.abs(Z - (zc - 22 + dz + 1)) < 1.8 - np.abs(X - (x0 + 16 + dx + 0.5)) * 0.5, "rock")
    m.clear(0, 0, 0, C, 6, C)
    return m


# --- 4. latrine -----------------------------------------------------------------------------
# The pit is the origin face; the colonist stands over it at (0, 0, 0).

def pit_rim(m, mats=("wood", "wood_b", "wood_c")):
    """Boards round the pit with the hole dark in the middle."""
    m.planks(-C + 2, 0, -C + 4, 2 * C - 2, 3, 2 * C - 4, run="x", across="z", w=8, seed=11, mats=mats)
    m.cyl("y", C / 2, C / 2, 0, 3, 7.5, "air")
    m.cyl("y", C / 2, C / 2, 0, 1, 7.5, "pit")


def latrine_tech():
    m = M("latrine-tech-a", "Cloth screen",
          "a curved screen of ship's fabric on light poles round a fabricated seat unit with its lid up, an occupied "
          "light on the back pole; assumes fabric from the ship and a latrine that packs down",
          "latrine", "tech", "a", "round 1 latrine C (cloth screen)")
    cx, cz, R = C / 2, C / 2 + 2, 43
    ang = lambda X, Z: np.arctan2(Z - cz, X - cx)
    openf = lambda X, Z: (ang(X, Z) > -math.pi / 2 - 0.62) & (ang(X, Z) < -math.pi / 2 + 0.62)
    m.where(cx - R - 3, 10, cz - R - 3, cx + R + 3, 122, cz + R + 3,
            lambda X, Y, Z: (np.abs(np.hypot(X - cx, Z - cz) - R - 1.3 * np.sin(ang(X, Z) * 14)) < 1.3) & ~openf(X, Z), "cloth")
    m.where(cx - R - 3, 10, cz - R - 3, cx + R + 3, 122, cz + R + 3,
            lambda X, Y, Z: np.sin(ang(X, Z) * 14) < -0.35, "cloth_b", only="cloth")
    m.paint(cx - R - 3, 10, cz - R - 3, cx + R + 3, 26, cz + R + 3, "cloth_light")
    m.paint(cx - R - 3, 10, cz - R - 3, cx + R + 3, 13, cz + R + 3, "cloth_pale")
    m.paint(cx - R - 3, 116, cz - R - 3, cx + R + 3, 122, cz + R + 3, "cloth_light")
    # poles with foot discs and caps, eyelet ties
    poles = [-math.pi / 2 - 0.68, -math.pi / 2 + 0.68, math.pi * 0.08, math.pi * 0.92, math.pi / 2]
    for k, a in enumerate(poles):
        px, pz = cx + (R + 0.5) * math.cos(a), cz + (R + 0.5) * math.sin(a)
        m.cyl("y", px, pz, 0, 2, 5, "metal_dark")
        m.cyl("y", px, pz, 0, 130, 1.9, "metal_light")
        m.cyl("y", px, pz, 126, 130, 2.8, "frame")
        for y in (20, 66, 112):
            m.cyl("y", px, pz, y, y + 3, 3.0, "frame_b")
    bx, bz = cx, cz + R + 0.5
    m.cyl("y", bx, bz, 130, 136, 3.4, "frame")
    m.ball((bx, 141, bz), 5, "glow_magenta")
    # the seat unit: a moulded drum over the pit with a ring seat, its lid hinged up behind
    m.cyl("y", cx, C / 2, 0, 3, 13, "frame_dark")
    m.cyl("y", cx, C / 2, 3, 22, 12, "hull")
    m.cyl("y", cx, C / 2, 22, 25, 12.5, "hull_b")
    m.cyl("y", cx, C / 2, 4, 26, 7, "air")
    m.cyl("y", cx, C / 2, 0, 1, 7, "pit")
    m.paint(cx - 14, 10, C / 2 - 14, cx + 14, 12, C / 2 + 14, "frame", only="hull")
    m.paint(cx - 3, 14, C / 2 - 13, cx + 3, 17, C / 2 - 11, "glow_cyan")
    m.cyl("z", cx, 38, C / 2 + 12, C / 2 + 15, 12.5, "hull_b")
    m.cyl("z", cx, 38, C / 2 + 12, C / 2 + 13, 9, "hull_shade")
    m.box(cx - 5, 22, C / 2 + 11, cx + 5, 27, C / 2 + 15, "frame")
    # a paper spool on the right front pole
    a = poles[1]
    px, pz = cx + (R - 6) * math.cos(a), cz + (R - 6) * math.sin(a)
    m.cyl("y", px, pz, 60, 72, 4.5, "hull")
    m.cyl("y", px, pz, 59, 60, 5.5, "frame")
    return m


def latrine_wood():
    m = M("latrine-wood-a", "Wattle screen",
          "a woven-withy screen on bark stakes round three sides of the pit, open in front, boards round the pit, a "
          "heap of cover soil with a wooden scoop and a bundle of leaves on a peg; assumes privacy, not shelter",
          "latrine", "wood", "a", "round 1 latrine A (wattle screen)")
    x0, x1, z0, z1, H, T = -2 * C, 3 * C, -C, 2 * C + 8, 106, 6
    walls = (("x", x0, z1 - T, x1, z1), ("z", x0, z0, x0 + T, z1), ("z", x1 - T, z0, x1, z1))
    for (run, a0, b0, a1, b1) in walls:
        m.box(a0, 3, b0, a1, H, b1, "wattle")
        m.weave(a0, 3, b0, a1, H, b1, run=run, stake=10, relief=True)
    # bark stakes at the corners, the wall ends and the middle of each wall, a little over the weave
    for (x, z) in ((x0 + 3, z1 - 3), (x1 - 3, z1 - 3), (x0 + 3, z0 + 3), (x1 - 3, z0 + 3), ((x0 + x1) / 2, z1 - 3),
                   (x0 + 3, (z0 + z1) / 2), (x1 - 3, (z0 + z1) / 2)):
        pole(m, x, z, 0, H + 4, r=2.6, seed=int(x + z))
    # a ragged top: a few withy ends poking out
    for k in range(10):
        h = (k * 2654435761) & 0xFFFF
        x = x0 + 4 + h % (x1 - x0 - 8)
        m.box(x, H, z1 - 4, x + 2, H + 1 + (h >> 5) % 3, z1 - 2, "wattle_b")
    pit_rim(m)
    # the cover soil and its scoop, outside the right wall
    soil_heap(m, x1 + 20, 10, 17, 20, seed=1)
    m.beam((x1 + 14, 12, 8), (x1 + 6, 56, 14), 1.6, "wood_light")
    m.where(x1 + 9, 2, 2, x1 + 22, 18, 12, lambda X, Y, Z: (np.abs(X - x1 - 15.5) < 5.5) & (np.abs(Z - 7 - (Y - 2) * 0.12) < 1.2), "wood")
    # leaves on a peg inside the left wall
    m.box(x0 + T, 78, 6, x0 + T + 6, 80, 8, "wood_pale")
    m.ball((x0 + T + 6, 68, 7), (4, 10, 6), "leaf")
    m.tone(x0, 56, -6, x0 + 16, 80, 16, "leaf", ["leaf_dark"], cell=(1, 3, 2), seed=2, share=0.4)
    m.box(x0 + T + 4, 74, 4, x0 + T + 9, 77, 10, "rope")
    return m


def latrine_stone():
    m = M("latrine-stone-a", "Stone screen",
          "a horseshoe of dry-stone wall round the pit under flat capstones, two foot slabs at the pit, a heap of "
          "cover soil with a scoop; assumes a latrine built to last where stone is at hand",
          "latrine", "stone", "a", "new (round 1 latrine A's layout in stone)")
    cx, cz, R, T, H = C / 2, C / 2 + 4, 44, 13, 92
    ang = lambda X, Z: np.arctan2(Z - cz, X - cx)
    shoe = lambda X, Z: (np.hypot(X - cx, Z - cz) <= R) & (np.hypot(X - cx, Z - cz) >= R - T) & \
        ~((ang(X, Z) > -math.pi / 2 - 0.75) & (ang(X, Z) < -math.pi / 2 + 0.75))
    m.where(cx - R - 1, 0, cz - R - 1, cx + R + 1, H, cz + R + 1, lambda X, Y, Z: shoe(X, Z), "stone")
    m.drystone(cx - R - 1, 0, cz - R - 1, cx + R + 1, H, cz + R + 1, seed=21, course=7, length=14, depth=7, polar=(cx, cz, R - 2))
    cap = lambda X, Z: (np.hypot(X - cx, Z - cz) <= R + 2) & (np.hypot(X - cx, Z - cz) >= R - T - 2) & \
        ~((ang(X, Z) > -math.pi / 2 - 0.72) & (ang(X, Z) < -math.pi / 2 + 0.72))
    m.where(cx - R - 3, H, cz - R - 3, cx + R + 3, H + 6, cz + R + 3, lambda X, Y, Z: cap(X, Z), "stone_light")
    m.where(cx - R - 3, H, cz - R - 3, cx + R + 3, H + 6, cz + R + 3,
            lambda X, Y, Z: (np.floor((ang(X, Z) + math.pi) * 3.2).astype(int) % 2 == 0), "stone_c", only="stone_light")
    m.where(cx - R - 3, H, cz - R - 3, cx + R + 3, H + 6, cz + R + 3,
            lambda X, Y, Z: (np.floor((ang(X, Z) + math.pi) * 3.2 * 8).astype(int) % 8 == 0), "air")
    # the foot slabs and the pit between them
    for x in (-13, C + 1):
        m.rbox(x, 0, -8, x + 12, 5, C + 10, 2, "stone_light", axes="y")
        m.tone(x, 0, -8, x + 12, 5, C + 10, "stone_light", ["stone_c"], cell=(11, 6, 9), seed=x, share=0.3)
    m.box(-1, 0, 0, C + 1, 1, C, "pit")
    m.rbox(-12, 0, C + 10, C + 12, 7, C + 20, 2, "stone", axes="y")
    # cover soil and a scoop outside the right wall
    soil_heap(m, cx + R + 22, 6, 17, 20, seed=2)
    m.beam((cx + R + 16, 12, 6), (cx + R + 7, 56, 12), 1.6, "wood_light")
    m.where(cx + R + 11, 2, 0, cx + R + 24, 18, 10, lambda X, Y, Z: (np.abs(X - cx - R - 17.5) < 5.5) & (np.abs(Z - 5 - (Y - 2) * 0.12) < 1.2), "wood")
    return m


def latrine_wood_b():
    m = M("latrine-wood-b", "Plank booth",
          "a closed board booth over the pit under a sloping board roof, its door ajar with a moon cut in it, a stone "
          "step and a small tallow lamp by the door; assumes shelter from rain and a door",
          "latrine", "wood", "b", "round 1 latrine B (plank booth)")
    x0, x1, z0, z1, P = -2 * C, 3 * C, -2 * C + 8, 3 * C, 6
    FH, BH = 146, 134
    ry = lambda Z: FH + 2 - (Z - z0) * (FH - BH) / (z1 - z0)
    m.planks(x0, 4, z1 - 3, x1, FH + 6, z1, run="y", across="x", w=8, seed=1)
    m.planks(x0, 4, z0, x0 + 3, FH + 6, z1, run="y", across="z", w=8, seed=2)
    m.planks(x1 - 3, 4, z0, x1, FH + 6, z1, run="y", across="z", w=8, seed=3)
    m.planks(x0, 4, z0, x1, FH + 6, z0 + 3, run="y", across="x", w=8, seed=4)
    for x in (x0 - 1, x1 - P + 1):
        for z in (z0 - 1, z1 - P + 1):
            m.box(x, 0, z, x + P, FH + 6, z + P, "wood_dark")
    m.box(x0 - 2, 0, z0 - 2, x1 + 2, 5, z0 + 4, "wood_dark")
    m.box(x0 - 2, 0, z1 - 4, x1 + 2, 5, z1 + 2, "wood_dark")
    m.box(x0 - 2, 0, z0, x0 + 4, 5, z1, "wood_dark")
    m.box(x1 - 4, 0, z0, x1 + 2, 5, z1, "wood_dark")
    m.where(x0 - 2, BH - 4, z0 - 2, x1 + 2, FH + 8, z1 + 2, lambda X, Y, Z: Y > ry(Z), "air")
    # a vent gap under the roof on each side
    for x in (x0, x1 - 3):
        m.where(x, BH - 12, z0 + 10, x + 3, FH + 4, z1 - 10, lambda X, Y, Z: (Y > ry(Z) - 9) & (Y < ry(Z) - 3), "air")
    # the roof boards down the slope, a fascia at the front
    m.where(x0 - 10, BH - 10, z0 - 12, x1 + 10, FH + 12, z1 + 10, lambda X, Y, Z: (Y >= ry(Z)) & (Y < ry(Z) + 3), "wood")
    m.planks(x0 - 10, BH - 10, z0 - 12, x1 + 10, FH + 12, z1 + 10, run="z", across="x", w=10, seed=5, only="wood")
    m.box(x0 - 10, int(ry(z0 - 12)) - 3, z0 - 14, x1 + 10, int(ry(z0 - 12)) + 4, z0 - 12, "wood_dark")
    # the doorway, and the door swung out on its left hinge
    dx0, dx1, DH = x0 + 18, x1 - 18, 122
    m.clear(dx0, 5, z0, dx1, DH, z0 + 3)
    m.box(dx0 - 3, 5, z0 - 1, dx0, DH + 3, z0 + 3, "wood_dark")
    m.box(dx1, 5, z0 - 1, dx1 + 3, DH + 3, z0 + 3, "wood_dark")
    m.box(dx0 - 3, DH, z0 - 1, dx1 + 3, DH + 3, z0 + 3, "wood_dark")
    a = math.radians(62)
    ux, uz = math.cos(a), -math.sin(a)
    L = dx1 - dx0
    along = lambda X, Z: (X - dx0) * ux + (Z - z0) * uz
    off = lambda X, Z: -(X - dx0) * uz + (Z - z0) * ux
    for k, mat in enumerate(("wood", "wood_b", "wood_c", "wood_b", "wood", "wood_c")):
        m.where(dx0 - 4, 7, z0 - L - 4, dx0 + L, DH - 2, z0 + 2,
                lambda X, Y, Z: (np.abs(off(X, Z)) < 1.6) & (along(X, Z) >= k * L / 6) & (along(X, Z) < (k + 1) * L / 6 - 0.8), mat, only="air")
    for y in (22, 98):
        m.where(dx0 - 4, y, z0 - L - 4, dx0 + L, y + 5, z0 + 2,
                lambda X, Y, Z: (off(X, Z) <= -1.6) & (off(X, Z) > -3.4) & (along(X, Z) >= 1) & (along(X, Z) < L - 2), "wood_dark", only="air")
    m.where(dx0 - 4, 84, z0 - L - 4, dx0 + L, 118, z0 + 2,
            lambda X, Y, Z: (np.abs(off(X, Z)) < 4) & (np.hypot(along(X, Z) - L * 0.5, Y - 108) < 6.5) & (np.hypot(along(X, Z) - L * 0.5 - 3.5, Y - 109.5) > 5.5), "air")
    m.where(dx0 - 4, 58, z0 - L - 4, dx0 + L, 66, z0 + 2,
            lambda X, Y, Z: (off(X, Z) <= -1.6) & (off(X, Z) > -4.5) & (np.abs(along(X, Z) - L + 7) < 2), "rope", only="air")
    # the step, the lamp on its bracket, the seat box inside over the pit
    stone_block(m, dx0 - 2, 0, z0 - 14, dx1 + 2, 4, z0 - 2, "stone_d", seed=7)
    lx = dx1 + 9
    m.box(lx - 1, 96, z0 - 6, lx + 2, 99, z0, "wood_dark")
    m.cyl("y", lx + 0.5, z0 - 4.5, 99, 103, 3.2, "earth")
    m.box(lx - 1, 103, z0 - 6, lx + 2, 108, z0 - 3, "glow_warm")
    m.planks(x0 + 3, 5, C + 6, x1 - 3, 40, z1 - 3, run="x", across="y", w=9, seed=8)
    m.planks(x0 + 3, 40, C - 6, x1 - 3, 43, z1 - 3, run="x", across="z", w=9, seed=9)
    m.cyl("y", C / 2, C + 18, 38, 43, 7, "pit")
    m.planks(x0 + 3, 0, z0 + 3, x1 - 3, 2, C + 6, run="z", across="x", w=8, seed=10)
    return m


def rack_wood_b():
    m = M("rack-wood-b", "Muster pole",
          "one tall bark-on pole with a lashed crossarm, cloth pennants, a caged tallow lantern on top, spears leant "
          "in a lashed bundle at its foot and a signal horn, on a ring of stones; assumes the rack is chiefly a "
          "gathering place seen from far off",
          "rack", "wood", "b", "round 1 rack B (muster pole)")
    px, pz = C / 2, C + 12
    for k in range(9):
        a = k * 2 * math.pi / 9 + 0.3
        r = 6.5 + (k * 5) % 3
        m.ball((px + 21 * math.cos(a), r * 0.7, pz + 21 * math.sin(a)), (r, r * 0.75, r), ("stone", "stone_d", "stone_b")[k % 3])
    m.tone(px - 32, 0, pz - 32, px + 32, 16, pz + 32, ["stone", "stone_d", "stone_b"], ["stone_c"], cell=(3, 2, 3), seed=1, share=0.2)
    pole(m, px, pz, 0, 222, r=4.2, seed=5)
    # the crossarm, lashed, with two pennants
    AY = 178
    m.cyl("x", AY + 3, pz - 5, px - 46, px + 46, 2.8, "bark_dark")
    m.tone(px - 46, AY, pz - 9, px + 46, AY + 7, pz - 1, "bark_dark", ["bark", "bark_b"], cell=(9, 2, 2), seed=6, share=0.5)
    for x in (px - 46, px + 45):
        m.cyl("x", AY + 3, pz - 5, x, x + 1, 1.8, "wood_light")
    lashing(m, px, AY - 2, pz - 2, r=6.4, h=10)
    for k, x in enumerate((px - 38, px + 38)):
        m.where(x - 8, AY - 58, pz - 6, x + 8, AY + 1, pz - 4,
                lambda X, Y, Z: np.abs(X - x) < np.minimum(7.5, (Y - (AY - 58)) * 0.45 + 0.5), "cloth")
        m.where(x - 8, AY - 58, pz - 6, x + 8, AY + 1, pz - 4, lambda X, Y, Z: np.sin((X - x) * 0.9 + k) < -0.4, "cloth_b", only="cloth")
        m.paint(x - 8, AY - 58, pz - 6, x + 8, AY - 44, pz - 4, "cloth_light")
        m.paint(x - 8, AY - 20, pz - 6, x + 8, AY - 16, pz - 4, "cloth_pale")
        m.box(x - 7, AY, pz - 8, x + 7, AY + 6, pz - 2, "rope", only="air")
    # the lantern: a tallow light in a wooden cage under a cap
    m.rbox(px - 9, 222, pz - 9, px + 9, 225, pz + 9, 2, "wood_dark", axes="y")
    for dx in (-7, 5):
        for dz in (-7, 5):
            m.box(px + dx, 225, pz + dz, px + dx + 2, 241, pz + dz + 2, "wood_dark")
    m.box(px - 4, 225, pz - 4, px + 4, 228, pz + 4, "earth")
    m.rbox(px - 4, 228, pz - 4, px + 4, 239, pz + 4, 2, "glow_warm", axes="y")
    m.where(px - 11, 241, pz - 11, px + 11, 249, pz + 11, lambda X, Y, Z: np.maximum(np.abs(X - px), np.abs(Z - pz)) < 11 - (Y - 241) * 1.2, "wood")
    m.planks(px - 11, 241, pz - 11, px + 11, 249, pz + 11, run="x", across="z", w=5, seed=7, only="wood")
    # spears leant in a bundle against the pole, lashed, and a horn on a cord
    for k, (bx, bz) in enumerate(((px - 22, pz - 12), (px + 24, pz - 10), (px + 2, pz + 26))):
        spear(m, (bx, 0, bz), (px + (bx - px) * 0.12, 118 + 5 * k, pz + (bz - pz) * 0.12))
    lashing(m, px, 96, pz, r=7.5, h=8)
    m.where(px + 4, 120, pz - 9, px + 22, 142, pz - 5,
            lambda X, Y, Z: np.abs(np.hypot(X - px - 4, Y - 142) - 13) < 1.2 + (X - px - 4) * 0.16, "hide_dark")
    m.paint(px + 17, 120, pz - 9, px + 23, 142, pz - 5, "hide")
    m.beam((px + 3, 150, pz - 5), (px + 6, 141, pz - 7), 0.9, "rope")
    m.clear(0, 0, 0, C, 6, C)
    return m


# --- 5. beacon (ship tech; the drone sets it down) -------------------------------------------
# (0, 0, 0) is the low corner of the cell it stands in; it stands on the cell's middle. Its job
# light (cyan here) is the slot a job colour would take.

def beacon_a():
    m = M("beacon-a", "Survey stake",
          "a slim fabricated stake with ground fins, a lit collar and a lit head under a cap; assumes a beacon is "
          "driven into the ground and reads as a point",
          "beacon", "tech", "a", "round 1 beacon A (survey stake)")
    c = C / 2
    for (dx, dz) in ((1, 0), (-1, 0), (0, 1), (0, -1)):
        m.where(c - 22, 0, c - 22, c + 22, 22, c + 22,
                lambda X, Y, Z: (np.abs((X - c) * dz - (Z - c) * dx) < 1.5) & (((X - c) * dx + (Z - c) * dz) > 0)
                & (((X - c) * dx + (Z - c) * dz) < 20 - Y * 0.9), "frame")
    m.cyl("y", c, c, 0, 4, 6, "frame_dark")
    m.cyl("y", c, c, 0, 96, 3.6, "hull")
    for y in range(26, 44, 4):
        m.cyl("y", c, c, y, y + 2, 3.6, "hull_shade")
    m.cyl("y", c, c, 48, 56, 4.6, "glow_magenta")
    m.cyl("y", c, c, 46, 48, 5.2, "frame")
    m.cyl("y", c, c, 56, 58, 5.2, "frame")
    m.cyl("y", c, c, 70, 74, 4.2, "decal")
    m.cyl("y", c, c, 94, 98, 6, "frame")
    m.cyl("y", c, c, 98, 126, 5, "glow_cyan")
    for a in range(4):
        x, z = c + 5.2 * math.cos(a * math.pi / 2 + 0.785), c + 5.2 * math.sin(a * math.pi / 2 + 0.785)
        m.box(x - 1, 98, z - 1, x + 1, 126, z + 1, "frame")
    m.cyl("y", c, c, 126, 130, 6.5, "frame")
    m.cyl("y", c, c, 130, 133, 4, "frame_dark")
    m.cyl("y", c, c, 133, 146, 0.9, "metal_light")
    return m


def beacon_b():
    m = M("beacon-b", "Tripod pod",
          "a small pod on three splayed legs with a lit ring, a sensor eye and an aerial with a lit tip; assumes a "
          "beacon is a device that stands on any ground",
          "beacon", "tech", "b", "round 1 beacon B (tripod pod)")
    c = C / 2
    for k in range(3):
        a = -math.pi / 2 + k * 2 * math.pi / 3
        fx, fz = c + 34 * math.cos(a), c + 34 * math.sin(a)
        kx, kz = c + 15 * math.cos(a), c + 15 * math.sin(a)
        m.beam((fx, 1, fz), (kx, 46, kz), 2.0, "metal")
        m.beam((kx, 46, kz), (c + 8 * math.cos(a), 54, c + 8 * math.sin(a)), 2.6, "frame")
        m.cyl("y", fx, fz, 0, 3, 5, "rubber")
        m.beam((fx, 2, fz), (c + 24 * math.cos(a), 26, c + 24 * math.sin(a)), 2.8, "metal_dark")
    m.cyl("y", c, c, 46, 50, 13, "frame")
    m.cyl("y", c, c, 50, 72, 15, "hull")
    m.where(c - 16, 50, c - 16, c + 16, 72, c + 16,
            lambda X, Y, Z: np.hypot(X - c, Z - c) > 15.5 - np.maximum(0, np.abs(Y - 61) - 7) * 0.9, "air", only="hull")
    m.cyl("y", c, c, 72, 76, 13, "frame")
    m.cyl("y", c, c, 76, 84, 12, "glow_cyan")
    m.cyl("y", c, c, 84, 88, 13, "frame")
    m.cyl("y", c, c, 88, 92, 9, "hull_b")
    for k in range(6):
        a = k * math.pi / 3
        m.box(c + 12.5 * math.cos(a) - 1, 76, c + 12.5 * math.sin(a) - 1, c + 12.5 * math.cos(a) + 1, 84, c + 12.5 * math.sin(a) + 1, "frame")
    # the eye on the front, a decal band, vents
    m.cyl("z", c, 61, c - 16, c - 13, 5, "frame_dark")
    m.cyl("z", c, 61, c - 16, c - 15, 3, "glow_magenta")
    m.paint(c - 16, 54, c - 16, c + 16, 56, c + 16, "decal", only="hull")
    m.cyl("y", c + 3, c + 2, 92, 134, 1.0, "metal_light")
    m.ball((c + 3, 137, c + 2), 2.8, "glow_magenta")
    m.cyl("y", c - 5, c - 2, 92, 104, 1.6, "metal")
    m.cyl("y", c - 5, c - 2, 104, 106, 4, "metal_light")
    return m


def beacon_c():
    m = M("beacon-c", "Ground disc and beam",
          "a flat disc laid on the ground with a lit rim in segments and a short emitter raising a column of light; "
          "assumes a beacon marks an area more than a point",
          "beacon", "tech", "c", "round 1 beacon C (ground disc and beam)")
    c = C / 2
    R = 38
    m.cyl("y", c, c, 0, 4, R, "frame")
    m.cyl("y", c, c, 4, 6, R - 3, "frame_dark")
    m.cyl("y", c, c, 3, 7, R - 2, "glow_cyan", r_in=R - 8)
    m.where(c - R, 3, c - R, c + R, 7, c + R,
            lambda X, Y, Z: (np.floor((np.arctan2(Z - c, X - c) + math.pi) * 12 / math.pi).astype(int) % 3 == 0), "frame", only="glow_cyan")
    for k in range(4):
        a = k * math.pi / 2 + 0.785
        m.beam((c + 12 * math.cos(a), 5, c + 12 * math.sin(a)), (c + (R - 9) * math.cos(a), 5, c + (R - 9) * math.sin(a)), 1.6, "hull_b")
        m.cyl("y", c + (R - 14) * math.cos(a), c + (R - 14) * math.sin(a), 5, 8, 2.5, "decal")
    m.cyl("y", c, c, 4, 10, 13, "hull")
    m.cyl("y", c, c, 10, 22, 9, "hull")
    m.cyl("y", c, c, 14, 17, 9.6, "frame")
    m.cyl("y", c, c, 22, 26, 7, "frame")
    m.cyl("y", c, c, 26, 30, 5, "metal_light")
    # the light column: a core and a faint shell in rings
    m.cyl("y", c, c, 30, 112, 3.2, "glow_violet")
    for y in range(40, 112, 12):
        m.cyl("y", c, c, y, y + 2, 6.5, "glow_violet", r_in=5)
    m.cyl("y", c, c, 112, 116, 2, "glow_violet")
    return m


# --- 6. designation markers -----------------------------------------------------------------
# Each family: dig here, fell this, gather here. (0, 0, 0) is the low corner of the marked face's
# air cell; a mark stands on the cell's middle.

def marks_a():
    idea = ("slim fabricated stakes with a stiff lit flag whose shape and colour name the job (square amber: dig; "
            "pennant magenta: fell; swallowtail cyan: gather); assumes a drone plants a physical flag")
    out = []
    c = C / 2
    for job, glow in (("dig", "glow_warm"), ("fell", "glow_magenta"), ("gather", "glow_cyan")):
        m = M(f"marks-a-{job}", "Flag stakes", idea, "marks", "tech", "a", "round 1 markers A (flag stakes)")
        m.where(c - 5, 0, c - 5, c + 5, 6, c + 5, lambda X, Y, Z: np.hypot(X - c, Z - c) < 5 - Y * 0.6, "frame_dark")
        m.cyl("y", c, c, 0, 78, 1.8, "hull")
        m.cyl("y", c, c, 18, 21, 2.6, "frame")
        m.cyl("y", c, c, 76, 80, 2.8, "frame")
        fx0, fy0, fy1 = c + 2, 50, 76
        if job == "dig":
            m.box(fx0, fy0, c - 1, fx0 + 28, fy1, c + 1, glow)
            m.paint(fx0 + 8, fy0 + 6, c - 1, fx0 + 20, fy0 + 20, c + 1, "frame")
            m.paint(fx0 + 11, fy0 + 9, c - 1, fx0 + 17, fy0 + 17, c + 1, glow)
        elif job == "fell":
            m.where(fx0, fy0, c - 1, fx0 + 34, fy1, c + 1, lambda X, Y, Z: np.abs(Y - 63) < 13 - (X - fx0) * 0.38, glow)
            m.where(fx0 + 3, fy0, c - 1, fx0 + 12, fy1, c + 1, lambda X, Y, Z: np.abs(Y - 63) < 3, "frame", only=glow)
        else:
            m.where(fx0, fy0, c - 1, fx0 + 32, fy1, c + 1, lambda X, Y, Z: np.abs(Y - 63) > (X - fx0 - 14) * 0.72, glow)
            m.cyl("z", fx0 + 9, 63, c - 1, c + 1, 3.5, "frame", only=glow)
        m.box(fx0, fy0, c - 1, fx0 + 2, fy1, c + 1, "frame")
        out.append(m)
    return out


def marks_b():
    idea = ("flat lit brackets and rings laid on the ground round the target, the AI's own marks (amber corner "
            "brackets: dig; a magenta ring with ticks: fell; a dotted cyan ring: gather); assumes marks are light, not objects")
    out = []
    c = C / 2
    dig = M("marks-b-dig", "Light brackets", idea, "marks", "tech", "b", "round 1 markers B (light brackets)")
    for sx in (-1, 1):
        for sz in (-1, 1):
            x, z = c + sx * 36, c + sz * 36
            dig.box(min(x, x - sx * 18), 0, min(z, z - sz * 4), max(x, x - sx * 18), 3, max(z, z - sz * 4), "glow_warm")
            dig.box(min(x, x - sx * 4), 0, min(z, z - sz * 18), max(x, x - sx * 4), 3, max(z, z - sz * 18), "glow_warm")
            dig.box(min(x, x - sx * 5), 0, min(z, z - sz * 5), max(x, x - sx * 5), 4, max(z, z - sz * 5), "frame")
    dig.box(c - 2, 0, c - 8, c + 2, 2, c + 8, "glow_warm")
    dig.box(c - 8, 0, c - 2, c + 8, 2, c + 2, "glow_warm")
    out.append(dig)
    fell = M("marks-b-fell", "Light brackets", idea, "marks", "tech", "b", "round 1 markers B (light brackets)")
    fell.cyl("y", c, c, 0, 3, 34, "glow_magenta", r_in=30)
    for k in range(4):
        a = k * math.pi / 2
        fell.beam((c + 36 * math.cos(a), 1.5, c + 36 * math.sin(a)), (c + 50 * math.cos(a), 1.5, c + 50 * math.sin(a)), 2.0, "glow_magenta", square=True)
        b = a + math.pi / 4
        fell.cyl("y", c + 32 * math.cos(b), c + 32 * math.sin(b), 0, 4, 3.5, "frame")
    out.append(fell)
    gather = M("marks-b-gather", "Light brackets", idea, "marks", "tech", "b", "round 1 markers B (light brackets)")
    gather.cyl("y", c, c, 0, 3, 34, "glow_cyan", r_in=30)
    gather.where(c - 36, 0, c - 36, c + 36, 3, c + 36,
                 lambda X, Y, Z: (np.floor((np.arctan2(Z - c, X - c) + math.pi) * 8 / math.pi).astype(int) % 2 == 0), "air")
    gather.cyl("y", c, c, 0, 3, 5, "glow_cyan")
    gather.cyl("y", c, c, 0, 2, 12, "glow_cyan", r_in=10)
    out.append(gather)
    return out


def marks_c():
    idea = ("small physical things left on the spot: a stone cairn with an ochre cap stone (dig), a cloth band tied "
            "round a short post (fell), an empty woven basket (gather); assumes marks are objects in the world, no light")
    out = []
    c = C / 2
    dig = M("marks-c-dig", "Tokens", idea, "marks", "tech", "c", "round 1 markers C (tokens)")
    for (dx, dz, y, rx, ry, rz, mat) in ((-9, -5, 0, 10, 7, 9, "stone"), (9, -3, 0, 9, 6, 9, "stone_d"), (0, 9, 0, 10, 6, 8, "stone_b"),
                                         (-3, -1, 9, 9, 6, 8, "stone_c"), (6, 4, 8, 7, 5, 7, "stone"), (1, 1, 18, 7, 5, 6, "stone_d")):
        dig.ball((c + dx, y + ry, c + dz), (rx, ry, rz), mat)
        dig.tone(c + dx - rx, y, c + dz - rz, c + dx + rx, y + 2 * ry, c + dz + rz, mat, ["stone_light"], cell=(2, 2, 2), seed=dx + dz, share=0.15)
    dig.ball((c + 1, 31, c + 1), (5.5, 4.5, 5), "earth")
    dig.tone(c - 6, 26, c - 6, c + 8, 36, c + 8, "earth", ["earth_c"], cell=(2, 2, 2), seed=1, share=0.3)
    out.append(dig)
    fell = M("marks-c-fell", "Tokens", idea, "marks", "tech", "c", "round 1 markers C (tokens)")
    pole(fell, c, c, 0, 58, r=3.6, seed=3)
    fell.cyl("y", c, c, 34, 42, 4.8, "cloth")
    fell.tone(c - 6, 34, c - 6, c + 6, 42, c + 6, "cloth", ["cloth_b"], cell=(2, 1, 2), seed=4, share=0.4)
    fell.ball((c + 6, 38, c - 1), 3.2, "cloth")
    fell.where(c + 5, 12, c - 2, c + 22, 40, c + 1, lambda X, Y, Z: np.abs(X - c - 9 - (38 - Y) * 0.32) < 3.2, "cloth")
    fell.where(c + 5, 18, c + 0, c + 22, 40, c + 2, lambda X, Y, Z: np.abs(X - c - 7 - (38 - Y) * 0.12) < 2.6, "cloth_b")
    fell.paint(c, 12, c - 3, c + 24, 15, c + 3, "cloth_light")
    out.append(fell)
    gather = M("marks-c-gather", "Tokens", idea, "marks", "tech", "c", "round 1 markers C (tokens)")
    gather.where(c - 17, 0, c - 17, c + 17, 30, c + 17, lambda X, Y, Z: np.hypot(X - c, Z - c) < 11 + Y * 0.16, "wattle")
    gather.weave(c - 17, 0, c - 17, c + 17, 30, c + 17, run="x", stake=5, withy=4)
    gather.where(c - 17, 3, c - 17, c + 17, 31, c + 17, lambda X, Y, Z: np.hypot(X - c, Z - c) < 8.5 + Y * 0.16, "air")
    gather.cyl("y", c, c, 28, 31, 16.6, "rope", r_in=13)
    gather.tone(c - 18, 28, c - 18, c + 18, 31, c + 18, "rope", ["rope_dark"], cell=(2, 1, 2), seed=5, share=0.4)
    gather.where(c - 15, 28, c - 2, c + 15, 52, c + 2, lambda X, Y, Z: np.abs(np.hypot(X - c, (Y - 29) * 0.72) - 14.5) < 1.5, "wattle_b")
    out.append(gather)
    return out


def ember_bed(m, center, base, radius):
    """Coals over a solid hearth with three charred billets split open along their length."""
    m.cyl("y", center, center, 0, base, radius, "stone_d")
    m.cyl("y", center, center, base, base + 4, radius, "ember")
    m.tone(center - radius, base, center - radius, center + radius, base + 4, center + radius,
           "ember", ["char", "ember_hot", "ember_bright"], cell=(3, 2, 3), seed=5, share=0.53)
    for offset, slope in ((-0.42, -0.18), (0, 0.09), (0.45, -0.10)):
        z = center + radius * offset
        ends = [(center + s * radius * 0.74, base + 5, z + s * radius * slope) for s in (-1, 1)]
        m.beam(*ends, 4.0, "ember_hot")
        m.beam(*[(x, y + 1, pz - 1.7) for x, y, pz in ends], 2.4, "char")
        m.beam(*[(x, y + 1, pz + 1.7) for x, y, pz in ends], 2.4, "char")
    m.tone(center - radius, base + 4, center - radius, center + radius, base + 10, center + radius,
           "char", ["ember", "ember_bright"], cell=(3, 3, 2), seed=8, share=0.18)


def grill_a():
    m = M("grill-stone-a", "Fieldstone grill",
          "ten squat fieldstones carry a rectangular grate over split coals; assumes two straight "
          "ship-metal runners can rest on opposite stones", "grill", "stone", "a", "new")
    c = 40
    for k in range(10):
        angle = k * math.tau / 10
        cs, sn = math.cos(angle), math.sin(angle)
        x, z = c + 32 * cs, c + 32 * sn
        h = (19, 18, 20, 17, 19)[k % 5]
        # Faceted hand-sized stones, with long faces tangential to the fire.
        def stone(X, Y, Z):
            radial = np.abs((X - x) * cs + (Z - z) * sn)
            along = np.abs((Z - z) * cs - (X - x) * sn)
            bevel = np.maximum(0, Y - (h - 5)) * 0.65 + np.maximum(0, 3 - Y) * 0.4
            return (radial + bevel < 8) & (along + bevel < 11) & (radial + along + bevel < 16)
        mat = ("stone", "stone_b", "stone_c", "stone_d")[k % 4]
        m.where(x - 14, 0, z - 14, x + 14, h, z + 14, stone, mat)
        m.tone(x - 14, 0, z - 14, x + 14, h, z + 14, mat, ["stone", "stone_b"],
               cell=(4, 3, 4), seed=k, share=0.18)
    ember_bed(m, c, 3, 26)
    for z in (21, 56):
        m.rbox(10, 16, z, 70, 21, z + 4, 1, "metal_dark")
    for x in range(15, 67, 10):
        m.rbox(x, 21, 19, x + 3, 24, 62, 1, "metal")
        m.paint(x, 23, 19, x + 3, 24, 62, "metal_light")
    return m


# subject key, title, the sim's footprint in world cells (x, z), [candidate rows: {make: maker}]
BUILDINGS = [
    ("store", "Store", "2 x 2 cells (a placed footprint)", [
        {"tech": store_tech, "wood": store_wood, "stone": store_stone},
    ]),
    ("bench", "Workbench", "2 x 1 cells (a placed footprint)", [
        {"tech": bench_tech, "wood": bench_wood, "stone": bench_stone},
    ]),
    ("rack", "Hunter's rack", "the stand face and 1 timber cell behind it", [
        {"tech": rack_tech, "wood": rack_wood, "stone": rack_stone},
        {"wood": rack_wood_b},
    ]),
    ("latrine", "Latrine", "the pit face and 2 timber cells behind it", [
        {"tech": latrine_tech, "wood": latrine_wood, "stone": latrine_stone},
        {"wood": latrine_wood_b},
    ]),
    ("grill", "Grill", "5 x 5 cells (a stone ring)", [{"stone": grill_a}]),
]
MAKES = [("tech", "SHIP TECH"), ("wood", "WOOD"), ("stone", "STONE")]
BEACONS = [beacon_a, beacon_b, beacon_c]
MARKS = [marks_a, marks_b, marks_c]
