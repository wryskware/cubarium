#!/usr/bin/env python3
"""COLONIST-FLATTEN (2026-10-25): flatten a FRIG1 rig's colours to a few solid colours per
region before the fine pass voxelises it, so a texture's fine detail (weave, fur strands,
painted pattern) stops landing as single voxels of clashing colour. Asset side only: it
rewrites a rig folder's vertex colours (and splits vertices along colour borders); the
renderer and the voxeliser are unchanged.

    blender -b -t 4 --python art/gen/tools/rodin_flatten.py -- flatten IN_RIG OUT_RIG \
        [--colours 8] [--radius-m 0.03] [--sigma 0.08] [--mode-passes 6]
    blender -b -t 4 --python art/gen/tools/rodin_flatten.py -- stills RIG OUTDIR
        OUTDIR/front.png and OUTDIR/three-quarter.png: the rig's full mesh at rest with its
        vertex colours (workbench, the camera of rodin_compare.py's stills)

Where colour lives: FRIG1's full mesh carries one sRGB colour per vertex (`rodin_frig.py`
samples the base-colour texture at the vertex's UVs); the fine pass (`fine_skin::voxelise`)
gives a surface voxel the barycentric blend of its nearest triangle's corner colours. So the
filter works on the mesh's vertex colours, and ends with every triangle one flat colour.

The flatten, in order (colours in Oklab throughout):
1. **Glow accents** are picked from the original colours: a core of bright, saturated
   cyan-to-blue (lamps, screens) or bright yellow (lantern light), grown over the mesh through
   same-hued vertices a little dimmer (`--glow-reach`). They are kept out of the smoothing and
   the vote and get palette entries of their own, so they survive as their own colours.
2. **Edge-preserving smoothing**: an iterated bilateral filter over the mesh's edges, each
   neighbour weighted by exp(-dE^2 / 2 sigma^2) (dE its Oklab distance). Iterations
   (radius / median edge)^2, so the reach is about `--radius-m` on the surface. Weave and
   strands average out; a border whose sides differ by well over sigma stays sharp.
3. **Palette**: k-means (k-means++ start, fixed seed) over the smoothed colours, each vertex
   weighted by its share of the surface, chroma counted `--chroma-weight` times lightness, `--colours` entries; glow vertices their own 1-2.
4. **One colour per triangle**: the palette entry nearest its corners' mean (same metric); then
   `--mode-passes` majority votes over each triangle and its three edge neighbours, which
   eat islands a few triangles wide (glow triangles neither vote away nor spread).
5. **Split**: a vertex shared by triangles of different colours is duplicated per colour
   (same position, joints, weights), so the voxeliser's barycentric blend never mixes two
   palette entries: borders run along the mesh's edges.
6. **LODs** take each triangle's colour from the nearest full-mesh triangle (centroids).
Clips are linked, rig.json is copied with the new counts and a `flatten` record.
"""
from __future__ import annotations

import argparse
import json
import math
import os
from pathlib import Path
import sys
import time

import numpy as np

T0 = time.monotonic()
VERTEX = np.dtype([('p', '<f4', 3), ('c', 'u1', 4), ('j', 'u1', 4), ('w', 'u1', 4), ('reserved', 'u1', 8)])
M1 = np.array([[0.4122214708, 0.5363325363, 0.0514459929], [0.2119034982, 0.6806995451, 0.1073969566], [0.0883024619, 0.2817188376, 0.6299787005]])
M2 = np.array([[0.2104542553, 0.7936177850, -0.0040720468], [1.9779984951, -2.4285922050, 0.4505937099], [0.0259040371, 0.7827717662, -0.8086757660]])


def log(msg):
    print(f"RODIN-FLATTEN {time.monotonic() - T0:6.1f}s: {msg}", flush=True)


# --- colour ----------------------------------------------------------------------------------

def srgb_to_oklab(c8):
    s = c8[:, :3].astype(np.float64) / 255.0
    lin = np.where(s <= 0.04045, s / 12.92, ((s + 0.055) / 1.055) ** 2.4)
    return np.cbrt(lin @ M1.T) @ M2.T


def oklab_to_srgb8(lab):
    lms = (lab @ np.linalg.inv(M2).T) ** 3
    lin = np.clip(lms @ np.linalg.inv(M1).T, 0, 1)
    s = np.where(lin <= 0.0031308, lin * 12.92, 1.055 * lin ** (1 / 2.4) - 0.055)
    return np.rint(np.clip(s, 0, 1) * 255).astype(np.uint8)


def glow_mask(lab, a, edges):
    """Glow accents, by hysteresis: a core of bright, saturated cyan-blue (or brighter yellow),
    grown over the mesh through same-hued vertices up to `--glow-reach` dimmer and less
    saturated (a lamp's rim fades into its housing)."""
    L = lab[:, 0]
    C = np.hypot(lab[:, 1], lab[:, 2])
    h = np.degrees(np.arctan2(lab[:, 2], lab[:, 1])) % 360
    cyan_h = (h >= 160) & (h <= 260)
    warm_h = (h >= 60) & (h <= 120)
    core = ((L >= a.glow_l) & (C >= a.glow_c) & cyan_h) | ((L >= a.lantern_l) & (C >= a.glow_c) & warm_h)
    soft = (C >= a.glow_c - a.glow_reach * 0.5) & ((cyan_h & (L >= a.glow_l - a.glow_reach)) | (warm_h & (L >= a.lantern_l - a.glow_reach)))
    reached = core.copy()
    e0, e1 = edges[:, 0], edges[:, 1]
    while True:
        grow = np.zeros_like(reached)
        grow[e1[reached[e0] & ~reached[e1]]] = True
        grow[e0[reached[e1] & ~reached[e0]]] = True
        grow &= soft
        if not grow.any():
            return core, reached
        reached |= grow


def kmeans(x, w, k, seed=0, iters=40):
    """Weighted k-means, k-means++ start. Returns centres (k', 3) and labels."""
    rng = np.random.default_rng(seed)
    k = min(k, len(x))
    p = w / w.sum()
    centres = [x[rng.choice(len(x), p=p)]]
    d2 = ((x - centres[0]) ** 2).sum(1)
    for _ in range(1, k):
        q = w * d2
        if q.sum() <= 0:
            break
        centres.append(x[rng.choice(len(x), p=q / q.sum())])
        d2 = np.minimum(d2, ((x - centres[-1]) ** 2).sum(1))
    c = np.array(centres)
    for _ in range(iters):
        lab = nearest(x, c)
        new = np.array([np.average(x[lab == j], axis=0, weights=w[lab == j]) if (lab == j).any() else c[j] for j in range(len(c))])
        if np.abs(new - c).max() < 1e-5:
            c = new
            break
        c = new
    lab = nearest(x, c)
    keep = np.unique(lab)
    remap = np.full(len(c), -1)
    remap[keep] = np.arange(len(keep))
    return c[keep], remap[lab]


def nearest(x, c, chunk=1 << 16):
    out = np.empty(len(x), np.int64)
    for i in range(0, len(x), chunk):
        out[i:i + chunk] = ((x[i:i + chunk, None, :] - c[None]) ** 2).sum(-1).argmin(1)
    return out


# --- mesh ------------------------------------------------------------------------------------

def read_mesh(rig, m):
    raw = (rig / m['file']).read_bytes()
    v = np.frombuffer(raw, VERTEX, count=m['vertices']).copy()
    t = np.frombuffer(raw, '<u4', offset=m['vertices'] * VERTEX.itemsize).reshape(-1, 3).astype(np.int64)
    return v, t


def write_mesh(path, v, t):
    with path.open('wb') as f:
        f.write(v.tobytes())
        f.write(t.astype('<u4').tobytes())


def unique_edges(t):
    e = np.concatenate([t[:, [0, 1]], t[:, [1, 2]], t[:, [2, 0]]])
    e.sort(1)
    return np.unique(e, axis=0)


def vertex_areas(P, t):
    a = 0.5 * np.linalg.norm(np.cross(P[t[:, 1]] - P[t[:, 0]], P[t[:, 2]] - P[t[:, 0]]), axis=1)
    return np.bincount(t.ravel(), np.repeat(a / 3, 3), len(P))


def triangle_neighbours(t):
    """Pairs (i, j) of triangles sharing an edge."""
    n = len(t)
    e = np.concatenate([t[:, [0, 1]], t[:, [1, 2]], t[:, [2, 0]]])
    e.sort(1)
    owner = np.tile(np.arange(n), 3)
    key = e[:, 0] * (int(t.max()) + 1) + e[:, 1]
    o = np.argsort(key, kind='stable')
    key, owner = key[o], owner[o]
    same = key[1:] == key[:-1]
    return np.stack([owner[:-1][same], owner[1:][same]], 1)


def bilateral(lab, edges, frozen, iters, sigma):
    """Iterated bilateral smoothing over the mesh graph; frozen vertices neither change nor
    pass colour on."""
    a, b = edges[:, 0], edges[:, 1]
    live = ~(frozen[a] | frozen[b])
    a, b = a[live], b[live]
    n = len(lab)
    x = lab.copy()
    for _ in range(iters):
        w = np.exp(-((x[a] - x[b]) ** 2).sum(1) / (2 * sigma * sigma))
        acc = x.copy()  # self, weight 1
        den = np.ones(n)
        for ch in range(3):
            acc[:, ch] += np.bincount(a, w * x[b, ch], n) + np.bincount(b, w * x[a, ch], n)
        den += np.bincount(a, w, n) + np.bincount(b, w, n)
        x = np.where(frozen[:, None], x, acc / den[:, None])
    return x


def mode_filter(labels, pairs, k, fixed, passes):
    n = len(labels)
    i, j = pairs[:, 0], pairs[:, 1]
    lab = labels.copy()
    for _ in range(passes):
        counts = np.zeros(n * k)
        np.add.at(counts, np.arange(n) * k + lab, 1.5)
        np.add.at(counts, i * k + lab[j], np.where(fixed[j], 0.0, 1.0))
        np.add.at(counts, j * k + lab[i], np.where(fixed[i], 0.0, 1.0))
        new = counts.reshape(n, k).argmax(1)
        new = np.where(fixed, lab, new)
        if np.array_equal(new, lab):
            break
        lab = new
    return lab


def split_by_label(v, t, tl, palette8):
    """Duplicates each vertex per triangle colour around it; every corner takes its triangle's colour."""
    corner_v = t.ravel()
    corner_l = np.repeat(tl, 3)
    key = corner_v * (int(tl.max()) + 1) + corner_l
    uniq, inv = np.unique(key, return_inverse=True)
    src = uniq // (int(tl.max()) + 1)
    lab = uniq % (int(tl.max()) + 1)
    out = v[src].copy()
    out['c'][:, :3] = palette8[lab]
    out['c'][:, 3] = 255
    return out, inv.reshape(-1, 3)


def flatten(a):
    src, dst = a.src.resolve(), a.dst.resolve()
    dst.mkdir(parents=True, exist_ok=True)
    rig = json.loads((src / 'rig.json').read_text())
    full = rig['meshes'][0]
    v, t = read_mesh(src, full)
    P = v['p'].astype(np.float64)
    lab0 = srgb_to_oklab(v['c'])
    edges = unique_edges(t)
    core, glow = glow_mask(lab0, a, edges)
    edge_med = float(np.median(np.linalg.norm(P[edges[:, 0]] - P[edges[:, 1]], axis=1)))
    iters = max(1, round((a.radius_m / edge_med) ** 2))
    log(f"{src}: {len(v)} vertices, {len(t)} triangles, median edge {edge_med * 1000:.2f} mm; glow vertices {int(glow.sum())} ({int(core.sum())} core); "
        f"bilateral {iters} iterations (radius {a.radius_m * 100:.1f} cm, sigma {a.sigma})")
    smooth = bilateral(lab0, edges, glow, iters, a.sigma)
    area = vertex_areas(P, t)
    body = ~glow
    # Clustered with chroma counted `--chroma-weight` times L, so small regions of a distinct hue
    # (a trim, a sash) are not folded into the large browns.
    cw = np.array([1.0, a.chroma_weight, a.chroma_weight])
    cb, lb = kmeans(smooth[body] * cw, area[body] + 1e-12, a.colours, seed=1)
    cb = cb / cw
    if glow.sum() >= a.glow_min:
        k_glow = 2 if glow.sum() >= 4 * a.glow_min else 1
        cg, lg = kmeans(lab0[glow], area[glow] + 1e-12, k_glow, seed=2)
    else:
        cg = np.zeros((0, 3))
    palette = np.concatenate([cb, cg])
    nb = len(cb)
    # One colour per triangle.
    tglow = glow[t].sum(1) >= 2
    mean = smooth[t].mean(1)
    tl = np.where(tglow, -1, 0)
    tl[~tglow] = nearest(mean[~tglow] * cw, cb * cw)
    if len(cg):
        tl[tglow] = nb + nearest(lab0[t[tglow]].mean(1), cg)
    else:
        tl[tglow] = nearest(mean[tglow] * cw, cb * cw)
        tglow[:] = False
    pairs = triangle_neighbours(t)
    before = tl.copy()
    tl = mode_filter(tl, pairs, len(palette), tglow, a.mode_passes)
    log(f"palette {nb} body + {len(cg)} glow; mode filter changed {int((tl != before).sum())} triangles in {a.mode_passes} passes")
    pal8 = oklab_to_srgb8(palette)
    nv, nt = split_by_label(v, t, tl, pal8)
    tri_area = 0.5 * np.linalg.norm(np.cross(P[t[:, 1]] - P[t[:, 0]], P[t[:, 2]] - P[t[:, 0]]), axis=1)
    share = np.bincount(tl, tri_area, len(palette)) / tri_area.sum()
    for f in dst.glob('*.bin'):
        f.unlink()
    write_mesh(dst / full['file'], nv, nt)
    meshes = [dict(full, vertices=len(nv), triangles=len(nt))]
    log(f"full: {len(v)} -> {len(nv)} vertices after the split")
    # LODs: the nearest full triangle's colour.
    if len(rig['meshes']) > 1:
        from mathutils.kdtree import KDTree
        cen = P[t].mean(1)
        tree = KDTree(len(cen))
        for i, c in enumerate(cen):
            tree.insert(c, i)
        tree.balance()
        for m in rig['meshes'][1:]:
            lv, lt = read_mesh(src, m)
            lc = lv['p'].astype(np.float64)[lt].mean(1)
            ll = np.array([tl[tree.find(c)[1]] for c in lc])
            sv, st = split_by_label(lv, lt, ll, pal8)
            write_mesh(dst / m['file'], sv, st)
            meshes.append(dict(m, vertices=len(sv), triangles=len(st)))
            log(f"{m['name']}: {len(lv)} -> {len(sv)} vertices")
    for c in rig['clips']:
        link = dst / c['file']
        if link.exists() or link.is_symlink():
            link.unlink()
        os.symlink(src / c['file'], link)
    rig['meshes'] = meshes
    rig['flatten'] = dict(source=str(src), colours=a.colours, chroma_weight=a.chroma_weight, radius_m=a.radius_m, sigma=a.sigma, mode_passes=a.mode_passes,
                          bilateral_iterations=iters, median_edge_m=edge_med, glow_vertices=int(glow.sum()),
                          glow=dict(l=a.glow_l, lantern_l=a.lantern_l, c=a.glow_c, reach=a.glow_reach, core_vertices=int(core.sum()), hues='160-260 deg (cyan-blue), 60-120 deg (yellow, lantern_l)'),
                          palette=[dict(srgb='#%02x%02x%02x' % tuple(int(x) for x in pal8[i]), glow=bool(i >= nb), area_share=round(float(share[i]), 4))
                                   for i in np.argsort(-share)])
    (dst / 'rig.json').write_text(json.dumps(rig, indent=1) + '\n')
    for m in meshes:
        raw = (dst / m['file']).stat().st_size
        assert raw == m['vertices'] * 32 + m['triangles'] * 12, m['name']
    entries = ['%s%s %.3f' % (p['srgb'], '*' if p['glow'] else '', p['area_share']) for p in rig['flatten']['palette']]
    log('palette (area share; * glow): ' + ', '.join(entries))
    log('done')


# --- smooth stills ---------------------------------------------------------------------------

def stills(a):
    import bpy
    from mathutils import Vector
    rig = json.loads((a.src / 'rig.json').read_text())
    v, t = read_mesh(a.src, rig['meshes'][0])
    p = v['p'].astype(np.float64)
    # FRIG (x forward, y up) -> Blender facing -y, z up: (x, y, z)_b = (-z, -x, y)_f.
    pb = np.stack([-p[:, 2], -p[:, 0], p[:, 1]], 1)
    h = pb[:, 2].max()
    pb /= h  # 1 unit tall, as the clean .glb renders
    bpy.ops.wm.read_factory_settings(use_empty=True)
    me = bpy.data.meshes.new('frig')
    me.vertices.add(len(pb))
    me.vertices.foreach_set('co', pb.astype(np.float32).ravel())
    me.loops.add(len(t) * 3)
    me.loops.foreach_set('vertex_index', t.astype(np.int32).ravel())
    me.polygons.add(len(t))
    me.polygons.foreach_set('loop_start', np.arange(0, len(t) * 3, 3, dtype=np.int32))
    me.polygons.foreach_set('loop_total', np.full(len(t), 3, np.int32))
    me.update()
    me.validate()
    attr = me.color_attributes.new('srgb', 'BYTE_COLOR', 'POINT')
    rgba = v['c'].astype(np.float32) / 255.0
    attr.data.foreach_set('color_srgb', rgba.ravel())
    me.color_attributes.active_color = attr
    me.color_attributes.render_color_index = me.color_attributes.active_color_index
    obj = bpy.data.objects.new('frig', me)
    sc = bpy.context.scene
    sc.collection.objects.link(obj)
    sc.render.engine = 'BLENDER_WORKBENCH'
    sc.display.shading.light = 'STUDIO'
    sc.display.shading.color_type = 'VERTEX'
    sc.display.shading.show_shadows = True
    sc.world = bpy.data.worlds.new('w')
    sc.world.color = (0.16, 0.16, 0.2)
    sc.view_settings.view_transform = 'Standard'
    bpy.ops.mesh.primitive_circle_add(vertices=64, radius=0.6, fill_type='NGON', location=(0, 0, 0))
    cam = bpy.data.objects.new('cam', bpy.data.cameras.new('cam'))
    sc.collection.objects.link(cam)
    sc.camera = cam
    cam.data.type = 'ORTHO'
    sc.render.resolution_x, sc.render.resolution_y = (960, 1080)
    centre = Vector((0, 0, 0.52))
    a.dst.mkdir(parents=True, exist_ok=True)
    for name, az in (('front', 0), ('three-quarter', 35)):
        az_r, el = math.radians(az), math.radians(8)
        cam.location = centre + Vector((math.sin(az_r) * math.cos(el) * 6, -math.cos(az_r) * math.cos(el) * 6, math.sin(el) * 6))
        cam.rotation_euler = (centre - cam.location).to_track_quat('-Z', 'Y').to_euler()
        cam.data.ortho_scale = 1.3
        sc.render.filepath = str(a.dst / f'{name}.png')
        bpy.ops.render.render(write_still=True)
    log(f"stills of {a.src} in {a.dst}")


def main():
    argv = sys.argv[sys.argv.index('--') + 1:] if '--' in sys.argv else sys.argv[1:]
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument('mode', choices=['flatten', 'stills'])
    ap.add_argument('src', type=Path)
    ap.add_argument('dst', type=Path)
    ap.add_argument('--colours', type=int, default=8, help='body palette entries (glow accents get their own 1-2)')
    ap.add_argument('--radius-m', type=float, default=0.03, help="the smoothing's reach over the surface (m)")
    ap.add_argument('--sigma', type=float, default=0.08, help='the bilateral range, Oklab distance')
    ap.add_argument('--mode-passes', type=int, default=6, help='majority-vote passes over triangle neighbours')
    ap.add_argument('--chroma-weight', type=float, default=2.0, help="the palette's k-means counts Oklab a, b this many times L")
    ap.add_argument('--glow-l', type=float, default=0.78, help='glow: cyan-blue at least this Oklab L')
    ap.add_argument('--lantern-l', type=float, default=0.88, help='glow: yellow at least this Oklab L')
    ap.add_argument('--glow-c', type=float, default=0.09, help='glow: at least this Oklab chroma')
    ap.add_argument('--glow-reach', type=float, default=0.15, help='glow grows through same-hued vertices this much dimmer (L; chroma half that)')
    ap.add_argument('--glow-min', type=int, default=20, help='fewer glow vertices than this: no glow entry')
    a = ap.parse_args(argv)
    if a.mode == 'flatten':
        flatten(a)
    else:
        stills(a)


if __name__ == '__main__':
    main()
