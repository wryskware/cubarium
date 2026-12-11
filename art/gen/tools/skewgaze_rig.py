#!/usr/bin/env python3
"""Install the accepted jay-size skewgaze as FRIG1. Run with Python and numpy.

The original builders in skewgaze/ supply the cells, sRGB materials, part labels,
and feather landmarks of both postures. Their flying anchor is the underside of the
bird. Their perched anchor is the top of the branch between its grasping toes.

FRIG1 clips move a fixed mesh. Flight has seven primaries per side and tucked feet,
whereas the folded sculpt has six and individual toes. The root folder therefore
uses the exact flying bind, and perched/ the exact folded bind. Both are ordinary
standalone rigs with the same named bones and motion keys. The perched bind's idle
and the last frame of its landing reproduce the authored folded surface. The feed
and settle clip names repeat the beat and fold for the flyer's existing clip slots.

The tongue (Wrysk, 2026-12-10: "rig the tongue ... flick in and out and also be floppy") is
its own mesh on three bones hung from the head, a slim stalk and the look card's ball
(`bird.tongue`), resting out past the bill's tip where the look card's nub was (Wrysk 2026-12-10:
"its not supposed to be tucked at rest"). A flick slides it further out along the bill's middle line
past the tip and back, the outer bones lagging, whipping over and wobbling on the way. It is
baked into the clips: once in each `idle` loop (the landed loop, `landed_s` long) and once in
each `feed` loop. The sculpt's painted tongue tip is left off: the rigged tongue replaces it.

The glide (Wrysk, 2026-12-11: "yes, add a glide when it coasts or comes down") is the `glide` loop:
the wings held out a little above level, rising and settling slightly once a loop, the primaries
lifted at the wrist. The app plays it in the air in place of the beat while the bird comes down or
cruises level at speed (the registry's skewgaze entry says when).

    skewgaze_rig.py                     # install (today's motion)
    skewgaze_rig.py --out DIR --beat-s 0.14 --beat-deg 38 --land-s 0.28   # a trial build
"""
from __future__ import annotations

import argparse
import copy
from dataclasses import dataclass
import math
from pathlib import Path
import sys
from unittest.mock import patch

import numpy as np

sys.dont_write_bytecode = True
import org_rig as frig
from skewgaze import build as bird

OUT = Path(__file__).resolve().parents[3] / "assets/fine-rigs/skewgaze"
# Wrysk 2026-12-11 (card 20261210-3tdmy) picked B, the quicker motion, over today's (0.20 s,
# 32 degrees, 0.40 s): a beat of 8 frames at 60 fps (0.14 s asked), a 17-frame landing.
BEAT_S = 8 / 60                 # one wing beat, 0.133 s
BEAT_DEG = 38.0                 # shoulder excursion either side of level
WRIST_DEG = 10.0                # interim outer wing flex relative to the shoulder
LAND_S = 17 / 60                # first to last landing key, 0.283 s (the registry's land_s)
# The tongue: its bones' joints along the bill's middle line at rest (design units from the
# bill's base, as `bird.TONGUE_ROOT_S`), how far a flick slides it out, and the flick's timing.
TONGUE_HINGES = (12.0, 19.0)    # root bone | middle bone | tip bone, at rest (a bend applies only once past the bill)
TONGUE_OUT = 14.0               # slide: the ball's middle goes from 24 to 38 units along the bill's axis
FLICK_OUT_S, FLICK_HOLD_S, FLICK_S = 0.07, 0.21, 0.34   # out by, starts back in at, home at
WOBBLE_HZ, WOBBLE_DECAY_S = 10.0, 0.09
BEND_DEG = (28.0, 38.0)         # the overshoot's swing at each joint (the tip's the larger)
DROOP_DEG = (-8.0, -14.0)       # the sag once out
LAG_DEG = (-6.0, -16.0)         # trailing on the way out
SWAY_DEG = 14.0                 # the tip's side to side
IDLE_S, IDLE_FLICK_AT = 4.0, 2.0   # the landed loop (the entry's landed_s) and its flick
FEED_BEATS, FEED_FLICK_AT = 3, 0.04
GLIDE_S = 2.0                   # the glide's loop
GLIDE_DEG = 5.0                 # the shoulders held this far above level (a slight dihedral)
GLIDE_SWAY_DEG = 2.0            # their slow rise and settle about it, once a loop
GLIDE_TIP_DEG = 4.0             # the primaries lifted at the wrist (half again at the loop's top)
TONGUE_BONES = ("tongue_0", "tongue_1", "tongue_2")
FLYING_HEAD, PERCHED_HEAD = (26.0, 4.0, 0.0), (9.0, 76.0, 0.0)   # each builder's head centre
RGB = np.array([[0, 0, 0], *[list(bytes.fromhex(h[1:])) for _, h, _ in bird.MATERIALS]], np.uint8)
IDENT = np.eye(4)


def unit(vector):
    return vector / np.linalg.norm(vector)


def axes(along, normal):
    """Right-handed frame with its first axis along the part and its second out of its face."""
    along = unit(along)
    across = unit(np.cross(along, normal))
    return np.column_stack((along, np.cross(across, along), across))


def around(linear, start, end):
    matrix = np.eye(4)
    matrix[:3, :3] = linear
    matrix[:3, 3] = end - linear @ start
    return matrix


@dataclass
class Joint:
    name: str
    parent: int
    head: np.ndarray
    tip: np.ndarray
    landed_head: np.ndarray
    turn: np.ndarray
    stretch: np.ndarray


def build_pose(flying):
    """Record the feather segments while the unchanged sculpt paints its grid."""
    segments = {}
    paint = bird.feather

    def record(v, a, b, n, w0, w1, tip, k, feature):
        segments[feature, int(np.sign(a[2])), k] = np.array([a, b])
        paint(v, a, b, n, w0, w1, tip, k, feature)

    with patch.object(bird, "feather", record), patch.object(bird, "TONGUE_NUB", False):
        grid = bird.flying() if flying else bird.perched(with_perch=False)
    # flying() translates the finished grid to its anchor after painting.
    design_low = np.rint([ax.flat[0] * bird.SCALE - 0.5 for ax in (grid.X, grid.Y, grid.Z)])
    shift = grid.lo - design_low
    # The tongue's channel: the bill and head cells where the tongue lies at rest are left
    # empty, so every tongue cell is the tongue's own (the drawn model keeps one voxel a place: a
    # tongue cell inside the bill would be the bill's, and missing once the tongue slid out).
    # Seen from outside the bill is whole; with the tongue out, its tip shows a small mouth.
    a, d = bird.tongue_axis(FLYING_HEAD if flying else PERCHED_HEAD)
    channel = grid.cap(a + (bird.TONGUE_ROOT_S - 1.0) * d, a + (bird.TONGUE_TIP_S - bird.TONGUE_TIP_R) * d, bird.TONGUE_R + 0.4)
    grid.g[channel] = 0
    grid.f[channel] = 0
    # The tongue on a grid of its own (the same cells), its whole surface kept.
    tongue = copy.copy(grid)
    tongue.g, tongue.f, tongue.features = np.zeros_like(grid.g), np.zeros_like(grid.f), []
    bird.tongue(tongue, FLYING_HEAD if flying else PERCHED_HEAD)
    return grid, segments, shift, tongue


def skeleton(air, perch):
    """Fit the landing to the two builders' ellipsoids, feather axes and leg attachments.
    Dimensions here are their design units. Skinning matrices act in anchored fine voxels.
    """
    joints = []
    _, open_feathers, shift, _ = air
    _, folded_feathers, land_shift, _ = perch

    def add(name, parent, start, end, landed, linear):
        u, s, vh = np.linalg.svd(linear)
        joint = Joint(name, parent, np.array(start) * bird.SCALE + shift,
                      np.array(end) * bird.SCALE + shift, np.array(landed) * bird.SCALE + land_shift,
                      u @ vh, vh.T @ np.diag(s) @ vh)
        joints.append(joint)
        return len(joints) - 1

    body = frig.rot("z", 68) @ np.diag(np.divide([33, 24, 25], [32, 19, 22]))
    add("body", -1, (-6, 0, 0), (26, 0, 0), (-3, 36, 0), body)
    add("head", 0, (26, 4, 0), (53, -1.5, 0), (9, 76, 0), np.eye(3))

    def segment(name, parent, src, dst, normal, landed_normal, widths):
        a, b = np.asarray(src)
        c, d = np.asarray(dst)
        F = axes(b - a, normal)
        G = axes(d - c, landed_normal)
        lengths = [np.linalg.norm(d - c) / np.linalg.norm(b - a), *widths]
        return add(name, parent, a, b, c, G @ np.diag(lengths) @ F.T)

    segment("throat", 0, [(17, -8.5, 0), (-13, -18.4, 0)], [(23, 52.5, 0), (15.5, 21.5, 0)],
            (0, -1, 0), (1, 0, 0), [15.5 / 9, 14 / 25])
    segment("tail", 0, open_feathers["tail", 0, 2], folded_feathers["tail", 0, 2],
            (0, 1, 0), (-1, 0, 0), [1, 10 / 11])
    for side, suffix in [(-1, "l"), (1, "r")]:
        segment("leg_" + suffix, 0, [(-8, -14, side * 8), (-21, -18, side * 8)],
                [(-2, 16, side * 10), (2, 1.5, side * 10)], (0, 0, 1), (0, 0, 1), [1, 1])
        spread = [v for (part, sz, _), v in open_feathers.items() if part == "wings" and sz == side]
        folded = [folded_feathers["wings", side, i] for i in range(6)]
        # Seven spread primaries fan onto the six axes of the separately sculpted fold.
        def target(i):
            t = i * (len(folded) - 1) / (len(spread) - 1)
            low = int(t)
            return folded[low] + (t - low) * (folded[min(low + 1, len(folded) - 1)] - folded[low])

        normal = (0, 0, side)
        mid = len(spread) // 2
        def inner(segment):
            a, b = segment
            return np.array([a, a + 0.28 * (b - a)])  # end of the short covert row
        shoulder = segment("wing_" + suffix, 0, inner(spread[mid]), inner(target(mid)),
                           (0, 1, 0), normal, [1, 7.5 / 15.5])
        for i, ray in enumerate(spread):
            folded_ray = target(i)
            segment(f"primary_{suffix}_{i}", shoulder, [inner(ray)[1], ray[1]],
                    [inner(folded_ray)[1], folded_ray[1]], (0, 1, 0), normal, [1, 7.5 / 15.5])
    # The tongue's chain rides the head unchanged through the landing (no turn or stretch of
    # its own, the same place in both builders' heads).
    base, d = bird.tongue_axis((0.0, 0.0, 0.0))
    stops = [bird.TONGUE_ROOT_S, *TONGUE_HINGES, bird.TONGUE_TIP_S + bird.TONGUE_TIP_R]
    parent = 1
    for name, s0, s1 in zip(TONGUE_BONES, stops, stops[1:]):
        a, b = base + s0 * d, base + s1 * d
        parent = add(name, parent, np.add(FLYING_HEAD, a), np.add(FLYING_HEAD, b), np.add(PERCHED_HEAD, a), np.eye(3))
    return joints


def cell_weights(grid, joints, perched=False):
    occupied = grid.g != 0
    xyz = np.argwhere(occupied) + grid.lo + 0.5
    labels = grid.f[occupied]
    ids = {j.name: i for i, j in enumerate(joints)}
    weights = np.zeros((len(xyz), len(joints)), np.float32)
    for tag, name in enumerate(grid.features, 1):
        mask = labels == tag
        if name in ("wings", "wings cyan tips", "wing coverts", "legs and feet"):
            for side, suffix in [(-1, "l"), (1, "r")]:
                sel = np.flatnonzero(mask & (xyz[:, 2] * side > 0))
                if name == "legs and feet":
                    weights[sel, ids["leg_" + suffix]] = 1
                    continue
                shoulder = ids["wing_" + suffix]
                delta = xyz[sel] - joints[shoulder].head
                primaries = [i for i, j in enumerate(joints) if j.parent == shoulder]
                rays = np.array([joints[i].tip - joints[i].head for i in primaries])
                # The source fans its feathers in XZ in flight and down the XY flank at rest.
                span_axis, sign = (1, -1) if perched else (2, side)
                angle = np.arctan2(-delta[:, 0], sign * delta[:, span_axis])
                angles = np.arctan2(-rays[:, 0], sign * rays[:, span_axis])
                index = np.interp(angle, angles, np.arange(len(rays)))
                a = index.astype(int)
                b = np.minimum(a + 1, len(rays) - 1)
                mix = index - a
                radius = np.hypot(delta[:, 0], delta[:, span_axis])
                wrists = np.array([np.linalg.norm(joints[i].head - joints[shoulder].head) for i in primaries])
                reach = (1 - mix) * wrists[a] + mix * wrists[b]
                outer = np.clip(radius / reach - 0.5, 0, 1)
                weights[sel, shoulder] = 1 - outer
                weights[sel, np.array(primaries)[a]] += outer * (1 - mix)
                weights[sel, np.array(primaries)[b]] += outer * mix
        else:
            part = {"body": "body", "head": "head", "bill": "head", "eyes": "head", "tongue": "head",
                    "throat pouch": "throat", "throat edge plumage": "throat",
                    "tail": "tail", "tail cyan tips": "tail"}[name]
            weights[mask, ids[part]] = 1
    assert np.allclose(weights.sum(1), 1)
    return weights


def mesh(grid, weights):
    """Preserve every exposed unit face and its source material. Adjacent cells share
    corner weights so the surface is continuous across a hinge."""
    full = grid.g != 0
    quads, normals, colours = frig.faces(full, grid.g, -grid.lo)
    # Pack corner, axis and colour into shared vertices (as for the bellwing).
    directions = np.array([[1, 0, 0], [-1, 0, 0], [0, 1, 0], [0, -1, 0], [0, 0, 1], [0, 0, -1]])
    direction = np.abs(normals) @ [0, 2, 4] + (normals.sum(1) < 0)
    keys = np.column_stack((quads.reshape(-1, 3), np.repeat(direction, 4), np.repeat(colours, 4))).astype(int)
    vertices, inverse = np.unique(keys, axis=0, return_inverse=True)
    corners, which = np.unique(vertices[:, :3], axis=0, return_inverse=True)
    # Spread joint loads through the covered seam. An exposed vertex belongs to
    # every nearby painted part in proportion to its local solid volume. Box sums
    # keep this independent of grid resolution in the number of samples per corner.
    radius = 4
    lo = np.maximum(0, corners - grid.lo - radius)
    hi = np.minimum(grid.g.shape, corners - grid.lo + radius)
    totals = np.zeros((len(corners), weights.shape[1]), np.float32)
    integral = np.zeros(np.array(full.shape) + 1, np.float64)
    interior = integral[1:, 1:, 1:]
    for k in range(weights.shape[1]):
        interior.fill(0)
        interior[full] = weights[:, k]
        for axis in range(3):
            np.cumsum(interior, axis=axis, out=interior)
        for bits in np.ndindex(2, 2, 2):
            point = np.where(bits, hi, lo)
            totals[:, k] += (-1) ** (3 - sum(bits)) * integral[tuple(point.T)]
    np.maximum(totals, 0, out=totals)
    joints, blend = frig.top4(totals)
    q = inverse.reshape(-1, 4)
    return dict(p=vertices[:, :3], n=directions[vertices[:, 3]], c=vertices[:, 4],
                j=joints[which.ravel()], w=blend[which.ravel()],
                t=np.vstack((q[:, [0, 1, 2]], q[:, [0, 2, 3]])))


def tongue_mesh(grid, joints):
    """The tongue's whole surface, each corner on its bones by how far along the chain it lies,
    blended over a couple of voxels at each joint."""
    quads, normals, colours = frig.faces(grid.g != 0, grid.g, -grid.lo)
    directions = np.array([[1, 0, 0], [-1, 0, 0], [0, 1, 0], [0, -1, 0], [0, 0, 1], [0, 0, -1]])
    direction = np.abs(normals) @ [0, 2, 4] + (normals.sum(1) < 0)
    keys = np.column_stack((quads.reshape(-1, 3), np.repeat(direction, 4), np.repeat(colours, 4))).astype(int)
    vertices, inverse = np.unique(keys, axis=0, return_inverse=True)
    ids = [next(i for i, j in enumerate(joints) if j.name == n) for n in TONGUE_BONES]
    root, end = joints[ids[0]].head, joints[ids[-1]].tip
    along = unit(end - root)
    s = (vertices[:, :3] - root) @ along
    dense = np.zeros((len(vertices), len(joints)), np.float32)
    blend = 2.0 * bird.SCALE
    share = [np.clip((s - (joints[k].head - root) @ along) / blend + 0.5, 0, 1) for k in ids[1:]]
    dense[:, ids[0]] = 1 - share[0]
    dense[:, ids[1]] = share[0] - share[1]
    dense[:, ids[2]] = share[1]
    j, w = frig.top4(np.maximum(dense, 0))
    q = inverse.reshape(-1, 4)
    return dict(p=vertices[:, :3], n=directions[vertices[:, 3]], c=vertices[:, 4], j=j, w=w,
                t=np.vstack((q[:, [0, 1, 2]], q[:, [0, 2, 3]])))


def joined(a, b):
    out = {k: np.concatenate((a[k], b[k])) for k in ("p", "n", "c", "j", "w")}
    out["t"] = np.vstack((a["t"], b["t"] + len(a["p"])))
    return out


def turn_fraction(turn, t):
    q = frig.quat(turn)
    if q[3] < 0:
        q = -q
    length = np.linalg.norm(q[:3])
    if length < 1e-10:
        return np.eye(3)
    x, y, z = q[:3] / length
    skew = np.array([[0, -z, y], [z, 0, -x], [-y, x, 0]])
    a = 2 * math.atan2(length, q[3]) * t
    return np.eye(3) + math.sin(a) * skew + (1 - math.cos(a)) * (skew @ skew)


def flight(joints, phase):
    rows = []
    for j in joints:
        side = np.sign(j.head[2])
        if j.name.startswith("wing_"):
            angle = -side * BEAT_DEG * math.sin(2 * math.pi * phase)
            matrix = around(frig.rot("x", angle), j.head, j.head)
        elif j.name.startswith("primary_"):
            # The wrist trails the shoulder, returning to the spread sculpt at phase zero.
            flex = side * WRIST_DEG * math.sin(4 * math.pi * phase)
            matrix = rows[j.parent] @ around(frig.rot("x", flex), j.head, j.head)
        else:
            matrix = IDENT
        rows.append(matrix)
    return np.array(rows)[:, :3]


def glide(joints, phase):
    """The wings held out at `phase` (0..1) of the glide's loop: the shoulders a little above
    level and slowly rising and settling, the wrists a moment behind them."""
    rows = []
    for j in joints:
        side = np.sign(j.head[2])
        if j.name.startswith("wing_"):
            angle = -side * (GLIDE_DEG + GLIDE_SWAY_DEG * math.sin(2 * math.pi * phase))
            matrix = around(frig.rot("x", angle), j.head, j.head)
        elif j.name.startswith("primary_"):
            lift = -side * GLIDE_TIP_DEG * (1 + 0.5 * math.sin(2 * math.pi * (phase - 0.1)))
            matrix = rows[j.parent] @ around(frig.rot("x", lift), j.head, j.head)
        else:
            matrix = IDENT
        rows.append(matrix)
    return np.array(rows)[:, :3]


def about_axis(axis, deg):
    x, y, z = unit(np.asarray(axis, float))
    skew = np.array([[0, -z, y], [z, 0, -x], [-y, x, 0]])
    a = math.radians(deg)
    return np.eye(3) + math.sin(a) * skew + (1 - math.cos(a)) * (skew @ skew)


def flick(joints, t):
    """The tongue bones' motion `t` seconds into a flick, in the bind's frame (4 x 4 each,
    applied before the head's): out along the bill, the outer bones trailing; at full stretch
    they whip over, sag and wobble, then the tongue straightens and slides home. Outside a flick
    every matrix is the identity: the tongue rests as modelled (the perched model is bound in the
    landed pose, so a clip may not hold it anywhere else at rest)."""
    ids = [next(i for i, j in enumerate(joints) if j.name == n) for n in TONGUE_BONES]
    root, end = joints[ids[0]].head, joints[ids[-1]].tip
    along = unit(end - root)
    side = np.array([0.0, 0.0, 1.0])      # bends turn about the bird's side axis (up and down)
    up = np.cross(side, along)            # sways turn about the tongue's own up (left and right)
    # how far the tongue has slid out, voxels
    reach = TONGUE_OUT * bird.SCALE
    if t <= 0 or t >= FLICK_S:
        slide = 0.0
    elif t < FLICK_OUT_S:
        x = t / FLICK_OUT_S
        slide = reach * (0.5 - 0.5 * math.cos(math.pi * x))
    elif t < FLICK_HOLD_S:
        slide = reach
    else:
        x = (t - FLICK_HOLD_S) / (FLICK_S - FLICK_HOLD_S)
        slide = reach * (1 - x * x * x * (x * (6 * x - 15) + 10))
    bends, sway = [], 0.0
    tau = t - FLICK_OUT_S
    for k in range(2):
        if 0 < t < FLICK_OUT_S:
            deg = LAG_DEG[k] * math.sin(math.pi * t / FLICK_OUT_S)
        elif tau >= 0 and t < FLICK_S:
            lag = 0.025 * k            # the tip swings a moment after the middle
            onset = 1 - math.exp(-max(tau - lag, 0) / 0.02)
            wobble = math.exp(-tau / WOBBLE_DECAY_S) * math.sin(2 * math.pi * WOBBLE_HZ * max(tau - lag, 0))
            deg = DROOP_DEG[k] * (1 - math.exp(-tau / 0.03)) + BEND_DEG[k] * onset * wobble
            if k == 1:
                sway = SWAY_DEG * math.exp(-tau / WOBBLE_DECAY_S) * math.sin(2 * math.pi * 0.7 * WOBBLE_HZ * tau)
        else:
            deg = 0.0
        # Straight again before the joint is drawn back in, and never bent inside the bill.
        hinge = joints[ids[k + 1]].head
        # the bill's rounded end on the axis, and the hinge's place along it now (from rest)
        tip_s = (np.linalg.norm(np.subtract(bird.BILL_B, bird.BILL_A)) + bird.BILL_R[1]) * bird.SCALE
        out_s = (hinge - root) @ along + slide - (tip_s - bird.TONGUE_ROOT_S * bird.SCALE)
        gate = np.clip(out_s / (1.5 * bird.SCALE), 0, 1)
        home = 1 - np.clip((t - FLICK_HOLD_S + 0.005) / (0.035 + 0.025 * k), 0, 1) if t > FLICK_HOLD_S - 0.005 else 1.0
        bends.append(deg * gate * home)
        if k == 1:
            sway *= gate * home
    out = []
    move = np.eye(4)
    move[:3, 3] = slide * along
    out.append(move)
    hinge = joints[ids[1]].head
    out.append(out[0] @ around(about_axis(side, bends[0]), hinge, hinge))
    hinge = joints[ids[2]].head
    out.append(out[1] @ around(about_axis(up, sway) @ about_axis(side, bends[1]), hinge, hinge))
    return ids, out


def with_flick(joints, rows, t):
    """One frame's rows (bones, 3, 4) with the tongue `t` seconds into a flick."""
    rows = rows.copy()
    ids, motion = flick(joints, t)
    for k, m in zip(ids, motion):
        base = np.vstack((rows[k], [0, 0, 0, 1]))
        rows[k] = (base @ m)[:3]
    return rows


def landing(joints, t):
    # The local fold follows the parent's turn before its own rotation and stretch.
    t = t * t * (3 - 2 * t)
    rows = []
    for j in joints:
        relative = j.turn
        head = (1 - t) * j.head + t * j.landed_head
        if j.parent >= 0:
            parent = joints[j.parent]
            relative = parent.turn.T @ j.turn
            parent_turn = rows[j.parent][1]
            head = rows[j.parent][0][:3, 3] + rows[j.parent][0][:3, :3] @ j.head
            parent_end = parent.landed_head + parent.turn @ parent.stretch @ (j.head - parent.head)
            head += t * (parent_turn @ parent.turn.T @ (j.landed_head - parent_end))
            turn = parent_turn @ turn_fraction(relative, t)
        else:
            turn = turn_fraction(relative, t)
        stretch = np.eye(3) + t * (j.stretch - np.eye(3))
        rows.append((around(turn @ stretch, j.head, head), turn))
    return np.array([m[:3] for m, _ in rows])


def export(out, grid, tongue, joints, beat, glided, feed, fold, idle, *, perched=False):
    bones = [(j.name, j.parent, j.head, j.tip) for j in joints]
    surface = joined(mesh(grid, cell_weights(grid, joints, perched=perched)), tongue_mesh(tongue, joints))
    clips = [("hover", True, None, beat, {}), ("glide", True, None, glided, {}), ("feed", True, None, feed, {}),
             ("perch", False, None, fold, {}), ("settle", False, None, fold, {}),
             ("idle", True, None, idle, {})]
    lo, hi = grid.bounds()
    frig.write_frig(out, "skewgaze", bird.VOXEL_M, (hi[0] - lo[0]) * bird.VOXEL_M,
                    bones, [("full", surface, RGB)], clips, {"per_world": bird.PER_WORLD, "levels": 7})
    print(f"{out}: {np.count_nonzero(grid.g)} cells, {len(surface['t']) // 2} exposed faces")


def from_folded_bind(joints, clips):
    """The same motion expressed relative to the perched sculpt, for exact endpoint comparison."""
    folded = np.tile(IDENT, (len(joints), 1, 1))
    folded[:, :3] = landing(joints, 1)
    inverse = np.linalg.inv(folded)
    posed = []
    for j, matrix in zip(joints, folded):
        tip = matrix[:3, :3] @ j.tip + matrix[:3, 3]
        posed.append(Joint(j.name, j.parent, j.landed_head, tip, j.landed_head, np.eye(3), np.eye(3)))
    return posed, [clip @ inverse for clip in clips]


def main():
    global BEAT_S, BEAT_DEG, LAND_S
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--out", type=Path, default=OUT)
    ap.add_argument("--beat-s", type=float, default=BEAT_S, help="one wing beat, seconds")
    ap.add_argument("--beat-deg", type=float, default=BEAT_DEG, help="shoulder swing either side of level")
    ap.add_argument("--land-s", type=float, default=LAND_S, help="the landing, seconds")
    args = ap.parse_args()
    BEAT_S, BEAT_DEG, LAND_S = args.beat_s, args.beat_deg, args.land_s
    air, perch = build_pose(True), build_pose(False)
    joints = skeleton(air, perch)
    frames = round(BEAT_S * frig.FPS)
    # Every clip draws the tongue back to rest (with_flick outside a flick).
    beat = np.array([with_flick(joints, flight(joints, i / frames), -1.0) for i in range(frames)])
    glided = np.array([with_flick(joints, glide(joints, i / round(GLIDE_S * frig.FPS)), -1.0)
                       for i in range(round(GLIDE_S * frig.FPS))])
    feed = np.array([with_flick(joints, flight(joints, (i % frames) / frames), i / frig.FPS - FEED_FLICK_AT)
                     for i in range(FEED_BEATS * frames)])
    unfolded = [landing(joints, t) for t in np.linspace(0, 1, round(LAND_S * frig.FPS) + 1)]
    fold = np.array([with_flick(joints, rows, -1.0) for rows in unfolded])
    idle = np.array([with_flick(joints, unfolded[-1], i / frig.FPS - IDLE_FLICK_AT)
                     for i in range(round(IDLE_S * frig.FPS))])
    export(args.out, air[0], air[3], joints, beat, glided, feed, fold, idle)
    posed, (beat, glided, feed, fold, idle) = from_folded_bind(joints, (beat, glided, feed, fold, idle))
    export(args.out / "perched", perch[0], perch[3], posed, beat, glided, feed, fold, idle, perched=True)


if __name__ == "__main__":
    main()
