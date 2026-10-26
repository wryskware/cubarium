#!/usr/bin/env python3
"""A Rodin auto-rigged character (glTF, `human` skeleton) into the engine's FRIG1 rig folder
and a cleaned rigged .glb (COLONIST-RODIN, 2026-10-25).

    blender -b -t 4 --python art/gen/tools/rodin_frig.py -- IN-rigged.glb OUTDIR \
        [--height-m 1.0] [--ground Z] [--band F] [--glb OUT.glb] [--lods 100000,20000]

OUTDIR becomes a FRIG1 folder as `crates/cubarium-gpu/src/frig.rs`'s module note specifies
(positions in metres, +x the way the character faces, +y up, feet on y = 0, centred on the
rest hips; sRGB colour per vertex from the base-colour texture; at most four influences summing
to 255; the full mesh first, then decimated ones; clips as column-major skinning matrices at
60 fps, moving in place). The cleaned .glb (default `<IN dir>/<name>-clean.glb`) is the same
cleaned mesh, skeleton and clips, standing on z = 0 at the same height, facing -y as Rodin
delivered it, for viewing in Blender.

The conversion, in order:
1. **The ground tile goes.** Rodin carried the concept art's voxel tile along, skinned to the
   feet. Everything below `--ground` (source units, Blender z; the sole level, picked from the
   rest pose: default the up-facing area peak of the tile's top) is cut. From the cut, a flood
   through vertices coloured like the tile's top (teal through violet, saturated) within
   `--band` (a share of the figure's height) above the cut takes the grass and tufts that touch
   the feet. Pieces left that reach down to the cut but are not the body go too. The holes the
   cut leaves (the soles) are capped with flat faces, so the mesh stays closed for the
   voxeliser's inside flood.
2. **Stray triangles.** The thin line from a hand in the idle clip is bad weights: Rodin's skin
   hangs part of the head on a finger bone. A bone's weight on a vertex far from that bone,
   when another of its bones is near, is dropped and the rest renormalised. What still
   stretches (skin bridging parts the mesh fuses: arms to the sides, a held hand to the belly)
   is measured by linear blend skinning every clip and reported in rig.json (`stretch`).
3. **Root motion out.** A clip whose root travels over the ground has that travel (linear in
   time, first to last frame) taken off the root's location keys, so the body moves in place;
   its ground speed is kept as `speed_mps` (metres a second at the output height). Each clip is
   then lifted or lowered so its lowest point over the whole clip stands on the floor
   (`ground_shift_m`).
4. **Exports**: the clean .glb, then FRIG1.
No window and no GPU; textures are read with numpy.
"""
from __future__ import annotations

import argparse
import json
import math
from pathlib import Path
import sys
import time

import bmesh
import bpy
from mathutils import Matrix, Vector
import numpy as np

T0 = time.monotonic()

# Rodin's stock clip -> the engine's short name. The pose driver plays `walk` while moving and
# `graze` while still (crates/cubarium-gpu/src/fine_pose.rs).
CLIPS = {
    'HumanWalking': 'walk',
    'HumanHappyIdle': 'graze',
    'HumanWalking2': 'walk2',
    'HumanJogging': 'jog',
    'HumanRunning': 'run',
    'HumanCrouchedWalking': 'crouch_walk',
    'HumanThrow': 'throw',
    'HumanSitting': 'sit',
    'HumanArmStretching': 'stretch',
    'HumanPointingForward': 'point',
}
FPS_OUT = 60
VERTEX = np.dtype([('p', '<f4', 3), ('c', 'u1', 4), ('j', 'u1', 4), ('w', 'u1', 4), ('reserved', 'u1', 8)])
COLOUR_ATTR = 'frig_srgb'


def log(msg):
    print(f"RODIN-FRIG {time.monotonic() - T0:6.1f}s: {msg}", flush=True)


# --- Blender helpers -------------------------------------------------------------------------

def fcurves(action):
    """Every F-curve of a (layered, Blender 4.4+) action."""
    out = []
    for layer in action.layers:
        for strip in layer.strips:
            for bag in strip.channelbags:
                out.extend(bag.fcurves)
    return out


def use_action(arm, action):
    ad = arm.animation_data or arm.animation_data_create()
    ad.action = action
    if action is not None and len(action.slots):
        ad.action_slot = action.slots[0]


def positions(me):
    p = np.empty(len(me.vertices) * 3, np.float64)
    me.vertices.foreach_get('co', p)
    return p.reshape(-1, 3)


def edges_of(me):
    e = np.empty(len(me.edges) * 2, np.int64)
    me.edges.foreach_get('vertices', e)
    return e.reshape(-1, 2)


def triangles_of(me):
    me.calc_loop_triangles()
    t = np.empty(len(me.loop_triangles) * 3, np.int64)
    me.loop_triangles.foreach_get('vertices', t)
    return t.reshape(-1, 3)


def components(n, edges):
    """Connected-component label per vertex (min-label hooking with pointer jumping)."""
    lab = np.arange(n)
    a, b = edges[:, 0], edges[:, 1]
    while True:
        old = lab.copy()
        la, lb = lab[a], lab[b]
        m = np.minimum(la, lb)
        np.minimum.at(lab, la, m)
        np.minimum.at(lab, lb, m)
        while True:
            nxt = lab[lab]
            if np.array_equal(nxt, lab):
                break
            lab = nxt
        if np.array_equal(lab, old):
            return lab


def delete_verts(obj, mask):
    bm = bmesh.new()
    bm.from_mesh(obj.data)
    bm.verts.ensure_lookup_table()
    gone = [bm.verts[i] for i in np.flatnonzero(mask)]
    bmesh.ops.delete(bm, geom=gone, context='VERTS')
    bm.to_mesh(obj.data)
    bm.free()
    obj.data.update()


def cap_holes(obj):
    """Fill every boundary loop with flat faces (triangulated); each new corner takes a UV its
    vertex already has. Returns (loops filled, faces added)."""
    bm = bmesh.new()
    bm.from_mesh(obj.data)
    uv = bm.loops.layers.uv.active
    boundary = [e for e in bm.edges if e.is_boundary]
    if not boundary:
        bm.free()
        return 0, 0
    before = set(bm.faces)
    res = bmesh.ops.holes_fill(bm, edges=boundary, sides=0)
    new = [f for f in res['faces']]
    loops = len(new)
    tri = bmesh.ops.triangulate(bm, faces=new, quad_method='BEAUTY', ngon_method='BEAUTY')
    new = [f for f in bm.faces if f not in before]
    if uv is not None:
        for f in new:
            for loop in f.loops:
                for other in loop.vert.link_loops:
                    if other.face not in new and other.face in before:
                        loop[uv].uv = other[uv].uv
                        break
    left = sum(1 for e in bm.edges if e.is_boundary)
    bm.to_mesh(obj.data)
    bm.free()
    obj.data.update()
    log(f"capped {loops} holes with {len(new)} triangles; boundary edges left {left}")
    return loops, len(new)


# --- colour ----------------------------------------------------------------------------------

def base_image(obj):
    for mat in obj.data.materials:
        if not mat or not mat.use_nodes:
            continue
        for link in mat.node_tree.links:
            if link.to_socket.name == 'Base Color' and link.from_node.type == 'TEX_IMAGE':
                return link.from_node.image
    raise ValueError('no base-colour texture')


def texture_array(image):
    w, h = image.size
    px = np.empty(w * h * 4, np.float32)
    image.pixels.foreach_get(px)  # the image's own (sRGB) encoding, 0..1
    return px.reshape(h, w, 4)


def sample(tex, uv):
    """Bilinear sRGB samples (0..1) at UVs (Blender's: v up, row 0 at the bottom)."""
    h, w, _ = tex.shape
    x = np.clip(uv[:, 0] % 1.0 * w - 0.5, 0, w - 1)
    y = np.clip(uv[:, 1] % 1.0 * h - 0.5, 0, h - 1)
    x0, y0 = np.floor(x).astype(int), np.floor(y).astype(int)
    x1, y1 = np.minimum(x0 + 1, w - 1), np.minimum(y0 + 1, h - 1)
    fx, fy = (x - x0)[:, None], (y - y0)[:, None]
    c = (tex[y0, x0] * (1 - fx) + tex[y0, x1] * fx) * (1 - fy) + (tex[y1, x0] * (1 - fx) + tex[y1, x1] * fx) * fy
    return c[:, :3]


def vertex_colours(obj, tex):
    """Each vertex's sRGB colour: the mean of the texture at its corners' UVs."""
    me = obj.data
    nl = len(me.loops)
    uv = np.empty(nl * 2, np.float32)
    me.uv_layers.active.data.foreach_get('uv', uv)
    vi = np.empty(nl, np.int64)
    me.loops.foreach_get('vertex_index', vi)
    c = sample(tex, uv.reshape(-1, 2))
    acc = np.zeros((len(me.vertices), 3))
    cnt = np.zeros(len(me.vertices))
    np.add.at(acc, vi, c)
    np.add.at(cnt, vi, 1)
    return acc / np.maximum(cnt, 1)[:, None]


def store_colours(obj, rgb):
    me = obj.data
    if COLOUR_ATTR in me.color_attributes:
        me.color_attributes.remove(me.color_attributes[COLOUR_ATTR])
    attr = me.color_attributes.new(COLOUR_ATTR, 'FLOAT_COLOR', 'POINT')
    rgba = np.ones((len(me.vertices), 4), np.float32)
    rgba[:, :3] = rgb
    attr.data.foreach_set('color', rgba.ravel())  # FLOAT_COLOR stores the floats as given


def read_colours(me):
    attr = me.color_attributes[COLOUR_ATTR]
    c = np.empty(len(attr.data) * 4, np.float32)
    attr.data.foreach_get('color', c)
    return c.reshape(-1, 4)[:, :3]


def tile_coloured(rgb):
    """The tile top's grass and crystals: teal through violet, saturated."""
    mx, mn = rgb.max(1), rgb.min(1)
    s = (mx - mn) / np.maximum(mx, 1e-6)
    r, g, b = rgb[:, 0], rgb[:, 1], rgb[:, 2]
    d = np.maximum(mx - mn, 1e-6)
    h = np.where(mx == r, ((g - b) / d) % 6, np.where(mx == g, (b - r) / d + 2, (r - g) / d + 4)) * 60
    return (h >= 150) & (h <= 320) & (s >= 0.25) & (mx >= 0.12)


# --- skinning --------------------------------------------------------------------------------

def bone_order(arm):
    """Bones parents-first (FRIG1 wants each parent earlier)."""
    bones = list(arm.data.bones)
    order, seen = [], set()
    while len(order) < len(bones):
        for b in bones:
            if b.name not in seen and (b.parent is None or b.parent.name in seen):
                order.append(b)
                seen.add(b.name)
    return order


def influences(obj, order):
    """Per vertex: four joints (FRIG bone indices) and float weights summing to 1."""
    index = {b.name: i for i, b in enumerate(order)}
    group_bone = {g.index: index[g.name] for g in obj.vertex_groups if g.name in index}
    n = len(obj.data.vertices)
    J = np.zeros((n, 4), np.int64)
    W = np.zeros((n, 4), np.float64)
    for v in obj.data.vertices:
        gs = sorted(((group_bone[g.group], g.weight) for g in v.groups if g.group in group_bone and g.weight > 1e-6), key=lambda x: -x[1])[:4]
        for k, (j, w) in enumerate(gs):
            J[v.index, k] = j
            W[v.index, k] = w
    s = W.sum(1)
    if (s <= 0).any():
        raise ValueError(f"{int((s <= 0).sum())} vertices have no bone weight")
    return J, W / s[:, None]


def pose_matrices(arm, order):
    """Armature-space skinning matrices (pose times inverse rest) of the current frame."""
    pb = arm.pose.bones
    return np.array([np.asarray(pb[b.name].matrix @ b.matrix_local.inverted()) for b in order])


def skin(P, J, W, M):
    out = np.zeros_like(P)
    for k in range(4):
        m = M[J[:, k]]
        out += W[:, k, None] * (np.einsum('nij,nj->ni', m[:, :3, :3], P) + m[:, :3, 3])
    return out


def clip_span(action, fps):
    f0, f1 = action.frame_range
    return f0, f1, (f1 - f0) / fps


def set_time(scene, frame):
    f = math.floor(frame)
    scene.frame_set(int(f), subframe=float(frame - f))


# --- the steps -------------------------------------------------------------------------------

def remove_tile(obj, ground, band_frac, tex, dark_frac=0.0):
    me = obj.data
    P = positions(me)
    top = P[:, 2].max()
    if ground is None:
        T = triangles_of(me)
        a, b, c = P[T[:, 0]], P[T[:, 1]], P[T[:, 2]]
        nrm = np.cross(b - a, c - a)
        area = np.linalg.norm(nrm, axis=1) * 0.5
        up = nrm[:, 2] / np.maximum(2 * area, 1e-12) > 0.8
        cz = (a[:, 2] + b[:, 2] + c[:, 2]) / 3
        low = up & (cz < P[:, 2].min() + 0.25 * (top - P[:, 2].min()))
        hist, edges = np.histogram(cz[low], bins=100, weights=area[low])
        k = int(np.argmax(hist))
        ground = float(edges[k + 1])
        log(f"ground estimated at {ground:.3f} (the tile top's up-facing area peak)")
    height = top - ground
    band = band_frac * height
    rgb = vertex_colours(obj, tex)
    store_colours(obj, rgb)
    E = edges_of(me)
    below = P[:, 2] < ground
    eligible = (P[:, 2] < ground + band) & tile_coloured(rgb)
    if dark_frac > 0:
        # A dark tile top (the botanist's) at the soles' level: dark, unsaturated, just above the cut.
        mx, mn = rgb.max(1), rgb.min(1)
        eligible |= (P[:, 2] < ground + dark_frac * height) & (mx < 0.3) & ((mx - mn) / np.maximum(mx, 1e-6) < 0.5)
    reached = below.copy()
    while True:
        a, b = E[:, 0], E[:, 1]
        grow = np.zeros_like(reached)
        grow[b[reached[a] & ~reached[b]]] = True
        grow[a[reached[b] & ~reached[a]]] = True
        grow &= eligible
        if not grow.any():
            break
        reached |= grow
    flooded = int((reached & ~below).sum())
    log(f"tile: {int(below.sum())} vertices below ground {ground:.3f}, {flooded} tile-coloured above it within {band:.3f}")
    delete_verts(obj, reached)
    # Pieces left that reach down to the cut and are not the body (the largest piece).
    me = obj.data
    P = positions(me)
    lab = components(len(P), edges_of(me))
    ids, inv, cnt = np.unique(lab, return_inverse=True, return_counts=True)
    body = int(np.argmax(cnt))
    lowest = np.full(len(ids), np.inf)
    np.minimum.at(lowest, inv, P[:, 2])
    drop = (np.arange(len(ids)) != body) & (lowest < ground + band)
    log(f"pieces: {len(ids)}; body {cnt[body]} vertices; dropped {int(drop.sum())} pieces near the ground ({int(cnt[drop].sum())} vertices); kept {int((~drop).sum()) - 1} other pieces")
    delete_verts(obj, drop[inv])
    cap_holes(obj)
    return ground


def segment_distance(P, a, b):
    d = b - a
    t = np.clip(((P - a) * d).sum(-1) / np.maximum((d * d).sum(-1), 1e-12), 0, 1)
    return np.linalg.norm(P - (a + t[..., None] * d), axis=-1)


def repair_weights(obj, order, height, far=0.1):
    """Rodin's skin hangs parts of the body on a far bone (the otter's snout on a finger of the
    hand held up beside it): for each bone, the vertices it weighs on form pieces over the
    mesh; the piece nearest the bone is its own, and any other piece whose nearest vertex is
    over `far` of the height from the bone is cut loose from it. Its weight there is dropped
    and the rest renormalised; a vertex left with none takes a neighbour's influences. Returns
    the vertices changed and the bones dropped."""
    me = obj.data
    P = positions(me)
    E = edges_of(me)
    J, W = influences(obj, order)
    n = len(P)
    drop = np.zeros_like(W, bool)
    names = [b.name for b in order]
    dropped = {}
    for bi, b in enumerate(order):
        on = ((J == bi) & (W > 0.01)).any(1)
        if not on.any():
            continue
        keep = on[E[:, 0]] & on[E[:, 1]]
        lab = components(n, E[keep])
        idx = np.flatnonzero(on)
        d = segment_distance(P[idx], np.asarray(b.head_local), np.asarray(b.tail_local))
        ids, inv = np.unique(lab[idx], return_inverse=True)
        nearest = np.full(len(ids), np.inf)
        np.minimum.at(nearest, inv, d)
        own = int(np.argmin(nearest))
        loose = (np.arange(len(ids)) != own) & (nearest > far * height)
        if loose.any():
            verts = idx[loose[inv]]
            drop[verts] |= J[verts] == bi
            dropped[names[bi]] = int(len(verts))
    W2 = np.where(drop, 0.0, W)
    s = W2.sum(1)
    empty = s <= 0
    W2[~empty] /= s[~empty, None]
    J2 = J.copy()
    # Vertices left with no weight take a weighted neighbour's influences, spreading inward.
    # A separate piece left with none (a held prop hung only on the hand) keeps Rodin's own
    # binding: the cut is for skin that strays onto a far bone, not for a whole part.
    restored = 0
    while empty.any():
        a, b = E[:, 0], E[:, 1]
        fill = np.flatnonzero(empty[a] & ~empty[b])
        fill2 = np.flatnonzero(empty[b] & ~empty[a])
        if not len(fill) and not len(fill2):
            rest = np.flatnonzero(empty)
            s0 = W[rest].sum(1)
            if (s0 <= 0).any():
                raise ValueError(f'{int((s0 <= 0).sum())} vertices had no weight in the source')
            J2[rest], W2[rest] = J[rest], W[rest] / s0[:, None]
            drop[rest] = False
            restored = int(len(rest))
            break
        J2[a[fill]], W2[a[fill]] = J2[b[fill]], W2[b[fill]]
        J2[b[fill2]], W2[b[fill2]] = J2[a[fill2]], W2[a[fill2]]
        empty[a[fill]] = False
        empty[b[fill2]] = False
    rows = np.flatnonzero(drop.any(1))
    for g in list(obj.vertex_groups):
        g.remove([int(v) for v in rows])
    groups = {g.name: g for g in obj.vertex_groups}
    for v in rows:
        for k in range(4):
            if W2[v, k] > 0:
                groups[names[J2[v, k]]].add([int(v)], float(W2[v, k]), 'REPLACE')
    log(f"weights: {len(rows)} vertices cut loose from a far bone ({dropped}); {restored} in separate pieces kept their binding")
    return dict(vertices=int(len(rows)), bones=dropped, restored=restored,
                bounds=[P[rows].min(0).round(3).tolist(), P[rows].max(0).round(3).tolist()] if len(rows) else None)


def stretch_report(obj, arm, order, scene, fps, height, frames_per_clip=8):
    """The skin's worst stretch per clip: how many triangles have an edge that grows by over a
    share of the height, and the bones the worst ones hang on. Reported, not removed: what is
    left after `repair_weights` is skin bridging parts Rodin's mesh fuses (arms to the sides,
    a held hand to the belly), and removing it opens the body."""
    me = obj.data
    P = positions(me)
    J, W = influences(obj, order)
    T = triangles_of(me)
    rest = np.stack([np.linalg.norm(P[T[:, k]] - P[T[:, (k + 1) % 3]], axis=1) for k in range(3)], 1)
    names = [b.name for b in order]
    report = {}
    for action in bpy.data.actions:
        use_action(arm, action)
        f0, f1, _ = clip_span(action, fps)
        worst = np.zeros(len(T))
        for f in np.linspace(f0, f1, frames_per_clip):
            set_time(scene, f)
            Q = skin(P, J, W, pose_matrices(arm, order))
            posed = np.stack([np.linalg.norm(Q[T[:, k]] - Q[T[:, (k + 1) % 3]], axis=1) for k in range(3)], 1)
            worst = np.maximum(worst, (posed - rest).max(1) / height)
        i = int(np.argmax(worst))
        bones = sorted({names[J[v, k]] for v in T[i] for k in range(4) if W[v, k] > 0.1})
        report[CLIPS.get(action.name, action.name)] = dict(over_5pc=int((worst > 0.05).sum()), over_10pc=int((worst > 0.1).sum()),
                                                           worst=round(float(worst.max()), 3), worst_bones=bones)
    use_action(arm, None)
    log(f"stretch (triangles whose edge grows by over 5% / 10% of the height): {report}")
    return report



def root_motion(arm, order, obj, scene, fps, floor_z, height):
    """Takes each clip's ground travel off the root's location keys and stands its lowest point
    on the floor. Returns per action: travel (source units), duration (s), shift."""
    root = order[0]
    rot = root.matrix_local.to_3x3()
    rinv = np.asarray(rot.transposed())
    me = obj.data
    P = positions(me)
    J, W = influences(obj, order)
    # The soles: vertices the feet and toes hold most, in the bottom fifth at rest. A clip
    # stands on them (Rodin's clips put the hips at the source skeleton's height, so the feet
    # sink or float); the whole body's lowest point is logged beside them.
    feet = {i for i, b in enumerate(order) if 'Foot' in b.name or 'ToeBase' in b.name}
    dom = J[np.arange(len(J)), np.argmax(W, 1)]
    soles = np.flatnonzero(np.isin(dom, list(feet)) & (P[:, 2] < floor_z + 0.2 * height))
    pick = np.flatnonzero(np.arange(len(P)) % 23 == 0)
    out = {}
    path = f'pose.bones["{root.name}"].location'
    for action in bpy.data.actions:
        use_action(arm, action)
        f0, f1, dur = clip_span(action, fps)
        set_time(scene, f0)
        h0 = np.asarray(arm.pose.bones[root.name].head)
        set_time(scene, f1)
        h1 = np.asarray(arm.pose.bones[root.name].head)
        travel = h1 - h0
        travel[2] = 0.0
        moves = np.linalg.norm(travel) > 0.05 * height
        curves = [fc for fc in fcurves(action) if fc.data_path == path]

        def shift(delta_of):
            for fc in curves:
                i = fc.array_index
                for kp in fc.keyframe_points:
                    kp.co[1] += (rinv @ delta_of(kp.co[0]))[i]
                    kp.handle_left[1] += (rinv @ delta_of(kp.handle_left[0]))[i]
                    kp.handle_right[1] += (rinv @ delta_of(kp.handle_right[0]))[i]
                fc.update()

        if moves:
            shift(lambda f: -travel * (f - f0) / max(f1 - f0, 1e-9))
        low, body = np.inf, np.inf
        for f in np.linspace(f0, f1, max(8, int(dur * 30))):
            set_time(scene, f)
            M = pose_matrices(arm, order)
            low = min(low, skin(P[soles], J[soles], W[soles], M)[:, 2].min())
            body = min(body, skin(P[pick], J[pick], W[pick], M)[:, 2].min())
        dz = floor_z - low
        shift(lambda f: np.array([0.0, 0.0, dz]))
        out[action.name] = dict(travel=travel if moves else np.zeros(3), duration=dur, shift=dz, body_below_soles=float(low - body))
        log(f"{action.name}: {dur:.3f} s, root travel {np.linalg.norm(travel):.3f}{' (taken out)' if moves else ' (none)'}, soles' lowest shifted {dz:+.4f}; body's lowest {low - body:.4f} below them")
    use_action(arm, None)
    return out


def frig_mesh(obj, order, A, path):
    me = obj.data
    P = positions(me)
    J, W = influences(obj, order)
    rgb = read_colours(me)
    T = triangles_of(me)
    pos = (P @ A[:3, :3].T + A[:3, 3]).astype('<f4')
    w = W * 255
    r = np.floor(w).astype(int)
    short = 255 - r.sum(1)
    order_frac = np.argsort(-(w - r), axis=1)
    for k in range(4):
        r[np.arange(len(r)), order_frac[:, k]] += (short > k)
    rec = np.zeros(len(P), VERTEX)
    rec['p'] = pos
    rec['c'][:, :3] = np.rint(np.clip(rgb, 0, 1) * 255).astype(np.uint8)
    rec['c'][:, 3] = 255
    rec['j'] = np.where(r > 0, J, 0).astype(np.uint8)
    rec['w'] = r.astype(np.uint8)
    with path.open('wb') as f:
        f.write(rec.tobytes())
        f.write(T.astype('<u4').tobytes())
    return dict(name=obj.name, vertices=len(rec), triangles=len(T), file=path.name)


def decimated(obj, target):
    copy = obj.copy()
    copy.data = obj.data.copy()
    bpy.context.collection.objects.link(copy)
    for m in list(copy.modifiers):
        copy.modifiers.remove(m)
    tris = len(triangles_of(copy.data))
    mod = copy.modifiers.new('lod', 'DECIMATE')
    mod.ratio = min(1.0, target / tris)
    dg = bpy.context.evaluated_depsgraph_get()
    me = bpy.data.meshes.new_from_object(copy.evaluated_get(dg), preserve_all_data_layers=True, depsgraph=dg)
    lod = bpy.data.objects.new(f'lod{target // 1000}k', me)
    bpy.context.collection.objects.link(lod)
    for g in obj.vertex_groups:
        if g.name not in lod.vertex_groups:
            lod.vertex_groups.new(name=g.name)
    bpy.data.objects.remove(copy, do_unlink=True)
    return lod


def validate(rigdir):
    rig = json.loads((rigdir / 'rig.json').read_text())
    nb = len(rig['bones'])
    assert all(b['parent'] < i for i, b in enumerate(rig['bones']))
    for m in rig['meshes']:
        raw = (rigdir / m['file']).read_bytes()
        assert len(raw) == m['vertices'] * 32 + m['triangles'] * 12, m['name']
        v = np.frombuffer(raw, VERTEX, count=m['vertices'])
        t = np.frombuffer(raw, '<u4', offset=m['vertices'] * 32).reshape(-1, 3)
        assert np.isfinite(v['p']).all() and (t < m['vertices']).all()
        assert (v['w'].astype(int).sum(1) == 255).all(), 'weights do not sum to 255'
        assert (v['j'][v['w'] > 0] < nb).all()
        assert abs(v['p'][:, 1].min()) < 1e-3 or m is not rig['meshes'][0]
    for c in rig['clips']:
        raw = (rigdir / c['file']).read_bytes()
        assert len(raw) == c['frames'] * nb * 64, c['name']
        assert np.isfinite(np.frombuffer(raw, '<f4')).all()
    log(f"validated {rigdir}: {nb} bones, {len(rig['meshes'])} meshes, {len(rig['clips'])} clips")


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument('src', type=Path)
    ap.add_argument('out', type=Path)
    ap.add_argument('--height-m', type=float, default=1.0, help='standing height, soles to the top of the head (m)')
    ap.add_argument('--ground', type=float, default=None, help='the sole level, source units (Blender z, rest pose)')
    ap.add_argument('--length-m', type=float, default=None, help="rig.json's length_m (default: the rest body's length along its heading)")
    ap.add_argument('--band', type=float, default=0.17, help="the tile-colour flood's reach above the cut, a share of the height")
    ap.add_argument('--dark-band', type=float, default=0.0, help='also flood dark, unsaturated vertices this share of the height above the cut (a dark tile top at the soles)')
    ap.add_argument('--glb', type=Path, default=None)
    ap.add_argument('--lods', default='100000,20000')
    a = ap.parse_args(sys.argv[sys.argv.index('--') + 1:])
    src = a.src.resolve()
    out = a.out.resolve()
    out.mkdir(parents=True, exist_ok=True)
    glb = (a.glb or src.with_name(src.stem.removesuffix('-rigged') + '-clean.glb')).resolve()

    bpy.ops.wm.read_factory_settings(use_empty=True)
    bpy.ops.import_scene.gltf(filepath=str(src))
    scene = bpy.context.scene
    fps = scene.render.fps / scene.render.fps_base
    arm = next(o for o in scene.objects if o.type == 'ARMATURE')
    meshes = [o for o in scene.objects if o.type == 'MESH']
    obj = max(meshes, key=lambda o: len(o.data.vertices))
    for o in meshes:
        if o is not obj:
            log(f"dropped stray mesh {o.name} ({len(o.data.vertices)} vertices)")
            bpy.data.objects.remove(o, do_unlink=True)
    for o in (arm, obj):
        assert np.allclose(np.asarray(o.matrix_world), np.eye(4), atol=1e-6), f'{o.name} is not at the identity'
    assert np.allclose(np.asarray(obj.matrix_parent_inverse), np.eye(4), atol=1e-6)
    arm.data.pose_position = 'POSE'
    order = bone_order(arm)
    tex = texture_array(base_image(obj))

    bm = bmesh.new()
    bm.from_mesh(obj.data)
    n0 = len(bm.verts)
    bmesh.ops.remove_doubles(bm, verts=list(bm.verts), dist=1e-6)
    bm.to_mesh(obj.data)
    bm.free()
    obj.data.update()
    log(f"source: {n0} vertices welded to {len(obj.data.vertices)}, {len(obj.data.polygons)} faces, {len(order)} bones, {len(bpy.data.actions)} clips at {fps:g} fps")

    use_action(arm, None)
    for pb in arm.pose.bones:
        pb.matrix_basis = Matrix.Identity(4)
    ground = remove_tile(obj, a.ground, a.band, tex, a.dark_band)
    P = positions(obj.data)
    floor_z, top = P[:, 2].min(), P[:, 2].max()
    height_src = top - floor_z
    weights = repair_weights(obj, order, height_src)
    strays = stretch_report(obj, arm, order, scene, fps, height_src)
    use_action(arm, None)
    P = positions(obj.data)
    floor_z, top = P[:, 2].min(), P[:, 2].max()
    height_src = top - floor_z
    s = a.height_m / height_src
    hips = order[0].head_local
    log(f"rest: soles at {floor_z:.4f}, top {top:.4f} ({height_src:.4f} units) -> {s:.5f} m a unit; hips at ({hips.x:.3f}, {hips.y:.3f})")
    motion = root_motion(arm, order, obj, scene, fps, floor_z, height_src)

    # Blender (x, y, z; facing -y, z up) -> FRIG (x forward, y up): (-y, z, -x), a proper
    # rotation, scaled to metres, the rest hips over the origin, soles on y = 0.
    R = np.array([[0, -1, 0], [0, 0, 1], [-1, 0, 0]], float)
    c = np.array([hips.x, hips.y, floor_z])
    A = np.eye(4)
    A[:3, :3] = s * R
    A[:3, 3] = -s * R @ c
    Ainv = np.linalg.inv(A)

    # The cleaned .glb: Rodin's frame, standing on z = 0 at the output height.
    names = {}
    acts = {}
    for action in list(bpy.data.actions):
        short = CLIPS.get(action.name, action.name.lower())
        names[short] = action.name
        acts[short] = action
        action.name = short
        action.use_fake_user = True
    arm.location = Vector((-s * hips.x, -s * hips.y, -s * floor_z))
    arm.scale = (s, s, s)
    bpy.context.view_layer.update()
    attr = obj.data.color_attributes.get(COLOUR_ATTR)
    colours = read_colours(obj.data)
    if attr is not None:
        obj.data.color_attributes.remove(attr)
    for o in scene.objects:
        o.select_set(o in (arm, obj))
    bpy.context.view_layer.objects.active = arm
    bpy.ops.export_scene.gltf(filepath=str(glb), export_format='GLB', use_selection=True, export_animations=True,
                              export_animation_mode='ACTIONS', export_force_sampling=True, export_skins=True,
                              export_yup=True, export_texcoords=True, export_normals=True, export_vertex_color='NONE')
    log(f"wrote {glb} ({glb.stat().st_size >> 20} MiB)")
    store_colours(obj, colours)
    arm.location = Vector((0, 0, 0))
    arm.scale = (1, 1, 1)
    bpy.context.view_layer.update()

    # FRIG1.
    use_action(arm, None)
    arm.data.pose_position = 'REST'
    for f in out.glob('*.bin'):
        f.unlink()
    obj.name = 'full'
    rig = dict(format='FRIG1', units='m', length_m=a.height_m, vertex_stride=32, reserved_tail_bytes=8,
               bones=[dict(name=b.name, parent=order.index(b.parent) if b.parent else -1,
                           head=(A @ np.r_[np.asarray(b.head_local), 1])[:3].tolist(),
                           tail=(A @ np.r_[np.asarray(b.tail_local), 1])[:3].tolist()) for b in order],
               meshes=[], clips=[])
    rig['meshes'].append(frig_mesh(obj, order, A, out / 'full.bin'))
    # length_m: the body's length along its heading (rest mesh's x extent), as an animal's is
    # (the frondgrazer's 0.75 m): the pose driver's body lengths a second and its one-length
    # placement jump, and the app capture's screen box. A standing height here (8 world
    # voxels) leaves the app capture no herd site in its true-pixel crop.
    xs = (positions(obj.data) @ A[:3, :3].T + A[:3, 3])[:, 0]
    rig['length_m'] = a.length_m if a.length_m else round(float(xs.max() - xs.min()), 4)
    log(f"length_m {rig['length_m']} (x extent {xs.min():.3f} .. {xs.max():.3f} m)")
    for target in [int(x) for x in a.lods.split(',') if x]:
        lod = decimated(obj, target)
        rig['meshes'].append(frig_mesh(lod, order, A, out / f'{lod.name}.bin'))
        log(f"LOD {lod.name}: {rig['meshes'][-1]['vertices']} vertices, {rig['meshes'][-1]['triangles']} triangles")
        bpy.data.objects.remove(lod, do_unlink=True)
    arm.data.pose_position = 'POSE'
    for short, source in names.items():
        action = acts[short]
        m = motion[source]
        dur = m['duration']
        use_action(arm, action)
        f0, f1, _ = clip_span(action, fps)
        n = max(1, round(dur * FPS_OUT))
        set_time(scene, f0)
        first = pose_matrices(arm, order)
        set_time(scene, f1)
        last = pose_matrices(arm, order)
        loop = float(np.abs(first - last).max()) < 2e-3 * max(1.0, height_src)
        frames = n if loop else n + 1
        mats = np.empty((frames, len(order), 4, 4), '<f4')
        for k in range(frames):
            set_time(scene, f0 + (f1 - f0) * k / n)
            M = pose_matrices(arm, order)
            mats[k] = np.swapaxes(A @ M @ Ainv, -1, -2)  # stored column-major
        (out / f'{short}.bin').write_bytes(mats.tobytes())
        entry = dict(name=short, fps=FPS_OUT, frames=frames, loop=bool(loop), file=f'{short}.bin', source=source,
                     ground_shift_m=float(m['shift'] * s), body_below_soles_m=float(m['body_below_soles'] * s))
        travel = float(np.linalg.norm(m['travel']) * s)
        if travel > 0:
            entry['speed_mps'] = travel / dur
            entry['root_travel_m'] = travel
        rig['clips'].append(entry)
        log(f"clip {short} ({source}): {frames} frames, loop {loop}, speed {entry.get('speed_mps', 0):.3f} m/s")
    use_action(arm, None)
    rig['clips'].sort(key=lambda c: list(CLIPS.values()).index(c['name']) if c['name'] in CLIPS.values() else 99)
    rig['conversion'] = dict(source=str(src), clean_glb=str(glb), height_m=a.height_m, metres_per_unit=s,
                             ground_source_z=ground, band=a.band, dark_band=a.dark_band, rest_soles_source_z=float(floor_z),
                             centre_source=c.tolist(), weights_repaired=weights, stretch=strays,
                             axes='FRIG (x, y, z) = (-y, z, -x) of Blender after the import (Rodin faces -y)')
    (out / 'rig.json').write_text(json.dumps(rig, indent=1) + '\n')
    validate(out)
    log('done')


if __name__ == '__main__':
    main()
