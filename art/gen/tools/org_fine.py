#!/usr/bin/env python3
"""ORG-FINE: an organism's fine static model candidates by the frondgrazer's route, stage 1.

From an accepted artbook illustration, the local image-to-mesh model (TRELLIS.2 through the
local ComfyUI) makes a mesh at three seeds; each seed is voxelised fine, coloured from the
art's own pixels, sized to today's animal, cleaned of specks and written as a static `.fvx`
(the fine path's FVX1, whose level chain the engine makes by downsampling) and a `.glb`.
Every step is mechanical: no seed is picked, ranked or repaired here; the look is Wrysk's.

    org_fine.py NAME STAGE [STAGE ...] [--seed A|B|C] [--art PNG] [--run DIR]

NAME is the organism's model name (`assets/voxel-models/125/NAME.cvm`). The stages, in order:

  prep    the art's own alpha (>= 128) as the figure mask, placed on a white square as
          `img2mesh_hunyuan.py prep` places a figure (15 % border): RUN/NAME/src/
  mesh    one TRELLIS.2 mesh for one seed (--seed, required: one generation a call, about
          80 s on the RTX 5090, never two at once): RUN/NAME/mesh/NAME-seedX-trellis2.glb
  collect copy a generation that outran `mesh`'s wait out of ComfyUI's output (--seed)
  model   every seed present (or --seed): the mesh turned to face +x by its own symmetry,
          voxelised at the fine voxel with today's adult length, specks removed, feet on the
          ground, every colour an actual pixel of the art; RUN/NAME/models/NAME-seedX.fvx and
          .json (and palette.json, models.json for the capture)
  today   today's coarse model as NAME-today.fvx in the app's colours (--app-palette)
  all     prep, model and today (not mesh: run `mesh --seed A`, `B`, `C` first, one at a time)

The seeds: A is the workflow template's own (56/42/42/43), B is 1, C is 2, as the frondgrazer's
three were. `org_fine_sheets.py` then draws them (the engine's fine pass, headless).

A new organism needs a row in ORGANISMS (or --art, --head and, with no founder row in
assets/voxel-models/source.json, --size). `org_fine.sh NAME` runs the whole route.
Run from anywhere; RUN defaults to the main checkout's art/gen/runs/org-fine-2026-11-27.
"""
from __future__ import annotations

import argparse
import json
import os
import pathlib
import struct
import subprocess
import sys
import time

import numpy as np
from PIL import Image

TOOLS = pathlib.Path(__file__).resolve().parent
REPO = TOOLS.parents[2]
sys.path.insert(0, str(TOOLS))

RUN = pathlib.Path("/home/wrysk/wryskware/cubarium/art/gen/runs/org-fine-2026-11-27")
ARTBOOK = pathlib.Path("/home/wrysk/wryskware/cubarium/art/gen/artbook/clean")
SEEDS = {"A": None, "B": 1, "C": 2}
WORLD_MM = 125.0
MAX_DIM = 256  # cubarium_gpu::fine::MAX_DIM: a level's box is at most this many voxels an axis

# Per organism: the accepted art (in ARTBOOK), which way the animal faces in that picture (`head`:
# x the picture's right, y up, z toward the viewer; it only chooses between the two ends of the
# mesh's own symmetry plane), and today's adult size where source.json has no founder row
# (length, width, height in metres).
ORGANISMS = {
    # scripts/blender/bake_voxel_models.py: "capgnawer 0.25 x 0.21 x 0.19"; it faces the viewer,
    # turned a little to the picture's left
    "capgnawer": {"art": "capgnawer-rose-bark.png", "head": [-0.4, 0, 1], "size_m": [0.25, 0.21, 0.19]},
    # its plough is at the picture's left
    "littershredder": {"art": "littershredder.png", "head": [-1, 0, 0]},
}


def paths(a):
    d = a.run / a.name
    return {k: d / k for k in ("src", "mesh", "vox", "models")}


def art_of(a):
    if a.art:
        return pathlib.Path(a.art)
    return ARTBOOK / ORGANISMS[a.name]["art"]


def prep(a):
    from img2mesh_hunyuan import place, placed_mask
    p = paths(a)
    p["src"].mkdir(parents=True, exist_ok=True)
    art = np.asarray(Image.open(art_of(a)).convert("RGBA"))
    m = art[..., 3] >= 128
    ys, xs = np.nonzero(m)
    ext = max(np.ptp(ys), np.ptp(xs)) + 1
    s = 1024 * (1 - 2 * 0.15) / ext
    cy, cx = (ys.min() + ys.max()) / 2, (xs.min() + xs.max()) / 2
    place(art[..., :3], m, 1024, s, cy, cx).save(p["src"] / f"{a.name}-input.png")
    Image.fromarray((m * 255).astype(np.uint8)).save(p["src"] / f"{a.name}-input-mask.png")
    placed_mask(m, 1024, s, cy, cx).save(p["src"] / f"{a.name}-input-placed-mask.png")
    info = {"art": str(art_of(a)), "scale": round(float(s), 4), "centre_xy": [float(cx), float(cy)],
            "figure_px": [int(np.ptp(xs) + 1), int(np.ptp(ys) + 1)]}
    (p["src"] / "prep.json").write_text(json.dumps(info, indent=1) + "\n")
    print("prep", a.name, info)


def mesh(a):
    if a.seed is None:
        raise SystemExit("mesh: name one seed (--seed A, B or C); one generation a call")
    import urllib.request
    with urllib.request.urlopen("http://127.0.0.1:8188/queue", timeout=10) as r:
        q = json.loads(r.read())
    if q["queue_running"] or q["queue_pending"]:
        raise SystemExit("mesh: ComfyUI's queue is not empty; never two generations at once")
    p = paths(a)
    p["mesh"].mkdir(parents=True, exist_ok=True)
    out = p["mesh"] / f"{a.name}-seed{a.seed}-trellis2.glb"
    cmd = [sys.executable, str(TOOLS / "img2mesh_trellis2.py"), "--image", str(p["src"] / f"{a.name}-input.png"),
           "--out", str(out), "--timeout", str(a.wait)]
    if SEEDS[a.seed] is not None:
        cmd += ["--seed", str(SEEDS[a.seed])]
    r = subprocess.run(cmd, capture_output=True, text=True)
    line = (r.stdout + r.stderr).strip()
    with open(a.run / "run-meshes.log", "a") as f:
        f.write(line + "\n")
    print(line)
    if r.returncode:
        raise SystemExit(r.returncode)


def collect(a):
    """A generation that outran `mesh`'s wait (a cold model load took 290 s once) still finishes
    in ComfyUI: copy its newest output for this seed instead of generating again."""
    from img2mesh_hunyuan import COMFY_OUT
    import shutil
    if a.seed is None:
        raise SystemExit("collect: name the seed (--seed A, B or C)")
    stem = f"{a.name}-seed{a.seed}-trellis2"
    found = sorted((COMFY_OUT / "mesh/cubarium-trellis2").glob(stem + "_*.glb"), key=lambda f: f.stat().st_mtime)
    if not found:
        raise SystemExit(f"collect: ComfyUI has written no {stem}_*.glb")
    out = paths(a)["mesh"] / f"{stem}.glb"
    shutil.copy2(found[-1], out)
    line = f"{out} | collected from {found[-1]} after the wait ran out"
    with open(a.run / "run-meshes.log", "a") as f:
        f.write(line + "\n")
    print(line)


# ---------------------------------------------------------------- the fine model


def need_scipy():
    """The model stages use scipy (labelling, nearest lookups), which the system python lacks:
    run again under uv, as FROND-ART's fine_art.py was run."""
    try:
        import scipy  # noqa: F401
    except ImportError:
        if os.environ.get("ORG_FINE_UV"):
            raise
        os.environ["ORG_FINE_UV"] = "1"
        os.execvp("uv", ["uv", "run", "--no-project", "--with", "scipy", "--with", "pillow", "--with", "numpy",
                         "python", *sys.argv])


def symmetry_plane(pts):
    """The animal's own left-right symmetry: the vertical plane about which the surface's
    occupancy mirrors best (64 cells along the longest side), searched over every direction and
    sideways offset. Returns the plane's direction in degrees (0..180, `voxel_from_mesh.rot_y`'s:
    the direction turned onto +x), its sideways offset from the box's middle (mesh units, along
    the turned z), the overlap (shared cells over all cells) and the best overlap a quarter turn
    or more away."""
    from voxel_from_mesh import rot_y
    n = 64
    cell = np.ptp(pts, axis=0).max() / n
    mid = (pts.min(0) + pts.max(0)) / 2

    def score(deg, off):
        p = (pts - mid) @ rot_y(deg).T
        i = np.floor(p / cell).astype(int) + n
        i[:, 2] = np.floor((p[:, 2] - off * cell) / cell).astype(int) + n
        ok = ((i >= 0) & (i < 2 * n)).all(1)
        g = np.zeros((2 * n,) * 3, bool)
        g[tuple(i[ok].T)] = True
        m = g[:, :, ::-1]
        return (g & m).sum() / max(1, (g | m).sum())

    coarse = {(d, o): score(d, o) for d in range(0, 180, 3) for o in range(-6, 7)}
    d0, o0 = max(coarse, key=coarse.get)
    fine = {(d, o): score(d, o) for d in np.arange(d0 - 3, d0 + 3.01, 0.5) for o in np.arange(o0 - 1, o0 + 1.01, 0.25)}
    deg, off = max(fine, key=fine.get)
    away = max(v for (d, _), v in coarse.items() if min(abs(d - d0), 180 - abs(d - d0)) >= 45)
    return float(deg), float(off * cell), float(fine[(deg, off)]), float(away)


def view_matrix(yaw, pitch):
    """A camera `yaw` degrees round the animal and `pitch` above it, without perspective: a point
    times this (as `pts @ M.T`) is x the picture's right, y up, z toward the viewer."""
    y, t = np.radians(yaw), np.radians(pitch)
    ry = np.array([[np.cos(y), 0, np.sin(y)], [0, 1, 0], [-np.sin(y), 0, np.cos(y)]])
    rx = np.array([[1, 0, 0], [0, np.cos(t), -np.sin(t)], [0, np.sin(t), np.cos(t)]])
    return rx @ ry


def art_figure(art):
    """The art (RGBA), its figure's box (alpha >= 128) and that box's mask at about 256 pixels."""
    a = np.asarray(Image.open(art).convert("RGBA"))
    ys, xs = np.nonzero(a[..., 3] >= 128)
    box = (int(xs.min()), int(ys.min()), int(xs.max()) + 1, int(ys.max()) + 1)
    k = max(1, int(np.ceil(max(box[2] - box[0], box[3] - box[1]) / 256)))
    return a, box, k, a[box[1]:box[3]:k, box[0]:box[2]:k, 3] >= 128


def fit_picture(q, mask):
    """The scale and offset that lay the projected points over the art's figure (its mask's box):
    the better of fitting the widths and fitting the heights, by silhouette overlap (shared pixels
    over all pixels). Returns the overlap and (scale, x offset, y offset) to mask pixels."""
    H, W = mask.shape
    lo, hi = q.min(0), q.max(0)
    best = (-1.0, None)
    for s in (W / (hi[0] - lo[0]), H / (hi[1] - lo[1])):
        ox, oy = W / 2 - (lo[0] + hi[0]) / 2 * s, H / 2 + (lo[1] + hi[1]) / 2 * s
        px, py = np.floor(q[:, 0] * s + ox).astype(int), np.floor(oy - q[:, 1] * s).astype(int)
        ok = (px >= 0) & (px < W) & (py >= 0) & (py < H)
        g = np.zeros((H, W), bool)
        g[py[ok], px[ok]] = True
        v = (g & mask).sum() / ((g | mask).sum() + (~ok).mean() * g.sum())
        if v > best[0]:
            best = (float(v), (s, ox, oy))
    return best


def fit_view(pts, art):
    """Where the picture was drawn from. The mesh model returns the animal square to its own axes
    (its front along +z), not as the picture sees it, so the viewpoint is searched: every 10
    degrees round and every 5 from level to 45 above (a picture is not drawn from under the
    ground, which also settles the two directions a side view's outline cannot tell apart), then
    by 1 degree, for the silhouette that lies best over the art's own alpha."""
    _, _, _, small = art_figure(art)
    rng = np.random.default_rng(0)
    sub = pts[rng.choice(len(pts), min(150_000, len(pts)), replace=False)]
    coarse = {(yw, pt): fit_picture(sub @ view_matrix(yw, pt).T, small)[0] for yw in range(-180, 180, 10) for pt in range(0, 46, 5)}
    yw0, pt0 = max(coarse, key=coarse.get)
    near = {(yw, pt): fit_picture(sub @ view_matrix(yw, pt).T, small)[0]
            for yw in np.arange(yw0 - 8, yw0 + 8.1, 1) for pt in np.arange(max(0, pt0 - 4), pt0 + 4.1, 1)}
    yw, pt = max(near, key=near.get)
    other = max((v, k) for k, v in coarse.items() if min(abs(k[0] - yw0), 360 - abs(k[0] - yw0)) >= 30)
    return {"yaw": float(yw), "pitch": float(pt), "silhouette_overlap": round(near[(yw, pt)], 3),
            "next_best_elsewhere": {"yaw": other[1][0], "pitch": other[1][1], "silhouette_overlap": round(other[0], 3)}}


def art_palette(a, k):
    """`k` colours that are actual pixels of the art (alpha >= 250, so no feathered edge): k-means
    in Oklab over the figure's pixels, each centre moved to the nearest real pixel. Returns the
    sRGB colours and each one's (x, y) in the art."""
    from scipy.spatial import cKDTree
    from voxel_from_views import to_oklab
    ys, xs = np.nonzero(a[..., 3] >= 250)
    px = a[ys, xs, :3]
    lab = to_oklab(px.astype(np.float64))
    rng = np.random.default_rng(0)
    x = lab[rng.choice(len(lab), min(60_000, len(lab)), replace=False)]
    c = x[rng.choice(len(x), k, replace=False)]
    for _ in range(30):
        _, own = cKDTree(c).query(x)
        n = np.bincount(own, minlength=k)
        mean = np.stack([np.bincount(own, x[:, j], minlength=k) for j in range(3)], 1) / np.maximum(n, 1)[:, None]
        c = np.where(n[:, None] > 0, mean, c)
    _, at = cKDTree(lab).query(c)
    at = np.unique(at)
    return px[at], np.stack([xs[at], ys[at]], 1)


def paint(pts, nrm, M, plane_z, vs, art, colours):
    """Every colour from the art's pixels, by laying the picture back over the model.

    The mesh's own texture is not used: TRELLIS.2's came out dark, bluish speckle with none of the
    art's markings. Instead, with the picture's viewpoint `M` (`fit_view`):
    - a sample the picture shows (nothing in front of it in a depth buffer of 4 art pixels a
      cell, turned at least 25 degrees from edge-on, under an opaque art pixel at least 10 pixels
      inside the figure, so the outline's ink round the silhouette is never a source) takes that
      pixel;
    - every other sample looks for the nearest shown sample, both from where it is and from its
      mirror image in the animal's symmetry plane, whichever is nearer: within 4 voxels it takes
      that sample's pixel (the far side takes the near side's markings mirrored);
    - farther than that (the rear, the underside: what neither the picture nor its mirror image
      shows) it takes the palette colour nearest the median (Oklab) of the 32 nearest shown
      samples: a plain local colour without markings, because the art gives none there.
    The pixels are drawn from a palette of `colours` actual art pixels (the nearest in Oklab).
    Returns each sample's palette index, how it got it, the palette, each entry's (x, y) in the
    art and a report."""
    from scipy import ndimage as ndi
    from scipy.spatial import cKDTree
    from voxel_from_views import to_oklab
    a, box, k, small = art_figure(art)
    full = a[box[1]:box[3], box[0]:box[2]]
    q = pts @ M.T
    overlap, (s, ox, oy) = fit_picture(q, small)
    ax, ay = (q[:, 0] * s + ox) * k, (oy - q[:, 1] * s) * k  # the art's box, full pixels
    cx, cy = np.floor(ax / 4).astype(int), np.floor(ay / 4).astype(int)
    gw, gh = full.shape[1] // 4 + 2, full.shape[0] // 4 + 2
    ok = (cx >= 0) & (cx < gw) & (cy >= 0) & (cy < gh)
    zb = np.full(gw * gh, -np.inf)
    np.maximum.at(zb, (cy * gw + cx)[ok], q[ok, 2])
    px, py = np.floor(ax).astype(int), np.floor(ay).astype(int)
    shown = ok & (px >= 0) & (px < full.shape[1]) & (py >= 0) & (py < full.shape[0])
    shown[shown] = q[shown, 2] >= zb[(cy * gw + cx)[shown]] - 8 / (s * k)
    shown &= np.abs(nrm @ M[2]) >= np.sin(np.radians(25))
    inner = ndi.binary_erosion(full[..., 3] >= 250, iterations=10)
    shown[shown] = inner[py[shown], px[shown]]
    palette, where = art_palette(a, colours)
    tree = cKDTree(to_oklab(palette.astype(np.float64)))
    pix, inverse = np.unique(py[shown].astype(np.int64) * full.shape[1] + px[shown], return_inverse=True)
    _, pal_of_pix = tree.query(to_oklab(full[pix // full.shape[1], pix % full.shape[1], :3].astype(np.float64)), workers=-1)
    ci = np.full(len(pts), -1, np.int32)
    ci[shown] = pal_of_pix[inverse]
    src = cKDTree(pts[shown])
    rest = np.flatnonzero(~shown)
    d_here, i_here = src.query(pts[rest], workers=-1)
    d_mirror, i_mirror = src.query(pts[rest] * [1, 1, -1] + [0, 0, 2 * plane_z], workers=-1)
    through = d_mirror < d_here
    ci_shown = ci[shown]
    ci[rest] = ci_shown[np.where(through, i_mirror, i_here)]
    d = np.where(through, d_mirror, d_here) / vs
    far = d > 4
    if far.any():
        at = np.where(through[far, None], pts[rest[far]] * [1, 1, -1] + [0, 0, 2 * plane_z], pts[rest[far]])
        _, near = src.query(at, k=min(32, int(shown.sum())), workers=-1)
        pal_lab = to_oklab(palette.astype(np.float64))
        _, plain = tree.query(np.median(pal_lab[ci_shown[near]], 1), workers=-1)
        ci[rest[far]] = plain
    # how each sample got its pixel: 0 the art shows it, 1 its mirror image is shown (within 4
    # voxels), 2 a shown part beside it (within 4 voxels), 3 filled from farther away
    how = np.zeros(len(pts), np.int8)
    how[rest] = np.where(far, 3, np.where(through, 1, 2))
    report = {"silhouette_overlap": round(overlap, 3), "palette_art_pixels": len(palette),
              "fill_distance_voxels_median_of_far": round(float(np.median(d[far])), 1) if far.any() else 0.0}
    return ci, how, palette, where, report


def voxelise(V, F, yaw, length_vox):
    """The mesh turned so its forward is +x, feet on y = 0, scaled so its length is `length_vox`
    voxels: solid (voxel_from_mesh's rule: the centre inside by 3 of 4 parity votes, or the
    surface passing through), and the surface samples (six a voxel edge): each one's voxel, place
    and normal in the turned mesh's units, the shift that was applied and the voxel's size."""
    from voxel_from_mesh import inside_votes, rot_y, sample_surface
    Vr = V @ rot_y(yaw).T
    lo, hi = Vr.min(0), Vr.max(0)
    vs = (hi[0] - lo[0]) / length_vox
    pad = 2
    shift = np.array([pad * vs - lo[0], -lo[1], pad * vs - lo[2]])
    Vr = Vr + shift
    nx, ny, nz = (np.ceil((hi - lo) / vs).astype(int) + 2 * pad).tolist()
    solid = inside_votes(Vr, F, 0.0, 0.0, vs, nx, ny, nz)
    pts, nrm, _, _ = sample_surface(Vr, F, vs / 6)
    gi = np.floor(pts / vs).astype(int)
    gi[:, 1] = gi[:, 1].clip(0, ny - 1)
    solid[gi[:, 0], gi[:, 1], gi[:, 2]] = True
    return solid, gi, pts, nrm, shift, vs


def clean(solid, small, low):
    """Specks removed: every detached piece (26-connected) under `small` voxels, and every piece
    that never rises above the lowest `low` rows unless it is the largest (floor scraps)."""
    from scipy import ndimage as ndi
    lab, n = ndi.label(solid, np.ones((3, 3, 3)))
    sizes = np.bincount(lab.ravel())
    sizes[0] = 0
    boxes = ndi.find_objects(lab)
    main = int(sizes.argmax())
    drop = [i for i in range(1, n + 1) if i != main and (sizes[i] < small or boxes[i - 1][1].stop <= low)]
    gone = np.isin(lab, drop)
    kept = sorted((int(sizes[i]) for i in range(1, n + 1) if i not in drop), reverse=True)
    return solid & ~gone, {"pieces_before": int(n), "pieces_removed": len(drop), "voxels_removed": int(gone.sum()),
                           "pieces_kept_voxels": kept}


def feet(solid, rows):
    """Ground contact: the separate patches (8-connected, seen from above) of the lowest `rows`
    rows, each one's middle (x, z) and area in voxels."""
    from scipy import ndimage as ndi
    lab, n = ndi.label(solid[:, :rows, :].any(1), np.ones((3, 3)))
    out = []
    for i in range(1, n + 1):
        x, z = np.nonzero(lab == i)
        if len(x) >= 12:
            out.append({"x": round(float(x.mean()), 1), "z": round(float(z.mean()), 1), "voxels": int(len(x))})
    return out


def write_fvx(path, per_world, names, P, mat):
    """The fine path's FVX1 (`scripts/blender/bake_fine_models.py`), static: no bones, tag 0, one
    material name a colour (`palette.json` beside the file maps each name to its sRGB)."""
    assert len(names) <= 255 and np.abs(P).max() < 32768
    b = bytearray(b"FVX1")
    b += struct.pack("<BfH", 1, WORLD_MM / 1000 / per_world, per_world)
    b += struct.pack("<B", len(names))
    for n in names:
        e = n.encode()
        b += struct.pack("<B", len(e)) + e
    b += struct.pack("<B", 0)
    cells = np.zeros(len(P), np.dtype([("x", "<i2"), ("y", "<i2"), ("z", "<i2"), ("m", "u1"), ("t", "u1"), ("b", "u1")]))
    cells["x"], cells["y"], cells["z"], cells["m"] = P[:, 0], P[:, 1], P[:, 2], mat
    b += struct.pack("<I", len(cells)) + cells.tobytes()
    pathlib.Path(path).write_bytes(bytes(b))
    return len(b)


def add_palette(p, colours):
    """Add colours (name -> sRGB hex) to the folder's palette.json and a model name to models.json."""
    f = p["models"] / "palette.json"
    pal = json.loads(f.read_text()) if f.exists() else {}
    pal.update({n: {"srgb": "#" + n} for n in colours})
    f.write_text(json.dumps(pal, indent=0, sort_keys=True) + "\n")


def add_model(p, name):
    f = p["models"] / "models.json"
    names = json.loads(f.read_text()) if f.exists() else []
    if name not in names:
        names.append(name)
    f.write_text(json.dumps(sorted(names)) + "\n")


def size_of(a):
    """Today's adult size (length, width, height in metres): `--size`, else ORGANISMS, else the
    founder's row in assets/voxel-models/source.json."""
    if a.size:
        return [float(v) for v in a.size.split(",")]
    o = ORGANISMS.get(a.name, {})
    if "size_m" in o:
        return o["size_m"]
    src = json.loads((REPO / "assets/voxel-models/source.json").read_text())
    for f in src["founders"]:
        if f["name"] == a.name:
            return [f["adult_length_m"], f["adult_width_m"], f["adult_height_m"]]
    raise SystemExit(f"{a.name}: no adult size; give --size L,W,H (metres)")


def per_world_of(a):
    """The fine voxel, from numbers: the world's 125 mm cell divided by the largest power of two
    that keeps the longest side of today's adult (with a quarter spare for a mesh that is wider or
    taller for its length than today's model) inside the fine path's 256 voxels an axis, and no
    finer than a body of 192 voxels needs (the fine frondgrazer's length in voxels: 750 mm at
    125 / 32 = 3.9 mm)."""
    if a.per_world:
        return a.per_world
    longest = max(size_of(a)) * 1000
    per = 1
    while per < 1024 and longest * 1.25 / (WORLD_MM / (per * 2)) <= MAX_DIM and longest / (WORLD_MM / per) < 192:
        per *= 2
    return per


def model(a):
    need_scipy()
    from scipy import ndimage as ndi
    from voxel_from_mesh import read_glb, rot_y, sample_surface
    p = paths(a)
    p["models"].mkdir(parents=True, exist_ok=True)
    per = per_world_of(a)
    vox_mm = WORLD_MM / per
    size = size_of(a)
    length_vox = int(round(size[0] * 1000 / vox_mm))
    hint = a.head.split(",") if a.head else ORGANISMS[a.name]["head"]
    hint = np.array([float(v) for v in hint])
    seeds = [a.seed] if a.seed else [s for s in SEEDS if (p["mesh"] / f"{a.name}-seed{s}-trellis2.glb").exists()]
    for seed in seeds:
        t0 = time.time()
        name = f"{a.name}-seed{seed}"
        V, F = read_glb(p["mesh"] / f"{name}-trellis2.glb")
        pts0, _, _, _ = sample_surface(V, F, np.ptp(V, axis=0).max() / 200)
        timing = {}
        tm = time.time()
        view = fit_view(pts0, art_of(a))
        timing["view"] = round(time.time() - tm, 1)
        # Forward: of the symmetry plane's two ends, the one that points in the picture where the
        # art's animal faces (`head`).
        yaw, off, overlap, away = symmetry_plane(pts0)
        t = np.radians(yaw)
        seen_as = view_matrix(view["yaw"], view["pitch"]) @ [np.cos(t), 0.0, np.sin(t)]
        along = float(seen_as @ hint / np.linalg.norm(hint))
        if abs(along) < 0.2:
            raise SystemExit(f"{name}: in the picture the symmetry plane ({yaw} deg) runs square to the head hint {hint}")
        if along < 0:
            yaw, off = yaw + 180.0, -off
        mid = (pts0.min(0) + pts0.max(0)) / 2
        # The frondgrazer's speck rule (FROND-ART: under 128 voxels at 3.9 mm, or within its
        # lowest 8 rows of 106), by volume and by share of the height here.
        small = int(round(128 * (3.90625 / vox_mm) ** 3))
        want = length_vox
        tm = time.time()
        for _ in range(2):  # once more when specks had stretched the length
            solid, gi, spts, snrm, shift, vs = voxelise(V, F, yaw, want)
            solid, cleaned = clean(solid, small, int(round(solid.shape[1] * 8 / 106)))
            xs = np.nonzero(solid.any((1, 2)))[0]
            got = int(xs[-1] - xs[0] + 1)
            if abs(got - length_vox) <= 1:
                break
            want = want * length_vox / got
        timing["voxelise"] = round(time.time() - tm, 1)
        # Colours: every surface sample takes an art pixel (`paint`); a voxel the colour most of
        # its samples took; a voxel with none the nearest coloured one's.
        ok = solid[gi[:, 0], gi[:, 1], gi[:, 2]]
        ok &= np.arange(len(ok)) % 4 == 0  # a quarter of the samples (nine a voxel face) carry colour
        turn = rot_y(yaw)
        plane_z = float((mid @ turn.T)[2] + off + shift[2])
        tm = time.time()
        ci, how, palette, palette_xy, colouring = paint(spts[ok], snrm[ok], view_matrix(view["yaw"], view["pitch"]) @ turn.T,
                                                    plane_z, vs, art_of(a), a.colours)
        timing["paint"] = round(time.time() - tm, 1)
        colouring["picture_viewpoint"] = view
        flat = np.ravel_multi_index(gi[ok].T, solid.shape)
        pair, count = np.unique(flat.astype(np.int64) * 256 + ci, return_counts=True)
        order = np.lexsort((count, pair // 256))
        last = np.r_[np.flatnonzero(np.diff(pair[order] // 256)), len(order) - 1]
        col = np.full(solid.size, -1, np.int16)
        col[pair[order][last] // 256] = pair[order][last] % 256
        col = col.reshape(solid.shape)
        # Of the voxels that show (an empty neighbour) and hold a coloured sample: the share the
        # art shows (any of its samples), the share mirrored, beside a shown part, filled from afar.
        best = np.full(solid.size, 9, np.int8)
        np.minimum.at(best, flat, how)
        best = best.reshape(solid.shape)
        open_ = solid & ~ndi.binary_erosion(solid, border_value=0) & (best < 9)
        names_how = ("shown_by_the_art", "mirror_image_of_a_shown_part", "beside_a_shown_part", "plain_colour_no_markings")
        colouring["surface_voxels"] = {n: round(float((best[open_] == i).mean()), 3) for i, n in enumerate(names_how)}
        near = ndi.distance_transform_edt(col < 0, return_distances=False, return_indices=True)
        col = col[tuple(near)]
        # The frame: the engine's (x forward, y up, z = -the mesh's z, so nothing is mirrored: its
        # camera's right is +x looking along +z), the box's middle over the anchor (the middle
        # of world cell (0, 0), fine voxel per/2), feet on y = 0.
        x, y, z = np.nonzero(solid)
        c = col[x, y, z]
        z = -z
        P = np.stack([x - x.min() - (np.ptp(x) + 1) // 2 + per // 2, y - y.min(),
                      z - z.min() - (np.ptp(z) + 1) // 2 + per // 2], 1).astype(np.int32)
        dims = (np.ptp(P, axis=0) + 1).tolist()
        if max(dims) > MAX_DIM:
            raise SystemExit(f"{name}: {dims} voxels is past the fine path's {MAX_DIM} an axis")
        # Materials in order of use, most used first (the chain's tie rule takes the first listed).
        used, n_used = np.unique(c, return_counts=True)
        rank = used[np.argsort(-n_used, kind="stable")]
        to_local = np.zeros(len(palette), np.int16)
        to_local[rank] = np.arange(len(rank))
        names = ["%02x%02x%02x" % tuple(palette[i]) for i in rank]
        order = np.lexsort((P[:, 0], P[:, 1], P[:, 2]))
        nbytes = write_fvx(p["models"] / f"{name}.fvx", per, names, P[order], to_local[c][order])
        add_palette(p, names)
        add_model(p, name)
        grid = np.zeros(dims, bool)
        grid[tuple((P - P.min(0)).T)] = True
        rows = max(2, int(round(grid.shape[1] * 0.04)))
        info = {
            "mesh": str(p["mesh"] / f"{name}-trellis2.glb"), "mesh_triangles": int(len(F)),
            "art": str(art_of(a)), "per_world": per, "voxel_mm": vox_mm, "levels": per.bit_length(),
            "today_adult_m": size, "target_length_voxels": length_vox,
            "size_voxels_xyz": dims, "size_mm_xyz": [round(d * vox_mm, 1) for d in dims],
            "cells": int(len(P)), "fvx_bytes": nbytes,
            "forward": {"yaw_deg": round(yaw, 1), "mirror_overlap": round(overlap, 3),
                        "best_overlap_a_quarter_turn_away": round(away, 3), "head_hint": hint.tolist()},
            "specks": cleaned, "colours_used": len(names), "colouring": colouring,
            "ground_contact": {"rows": rows, "patches": feet(grid, rows)},
            "seconds": round(time.time() - t0, 1), "seconds_by_part": timing,
            "palette": [["#%02x%02x%02x" % tuple(palette[i]), [int(v) for v in palette_xy[i]]] for i in rank],
        }
        (p["models"] / f"{name}.json").write_text(json.dumps(info, indent=1) + "\n")
        print(name, json.dumps({k: info[k] for k in ("voxel_mm", "size_voxels_xyz", "size_mm_xyz", "cells", "forward",
                                                     "specks", "colours_used", "colouring", "seconds", "seconds_by_part")}))


# ---------------------------------------------------------------- today's coarse model


def read_cvm(path):
    """A committed `.cvm` (CVM2, `bake_voxel_models.write_cvm`): its material names and the last
    (adult) bin's first variant and state as rows (dx, dy, dz, material, tag)."""
    b = pathlib.Path(path).read_bytes()
    assert b[:4] == b"CVM2", path
    n, at, mats = b[5], 6, []
    for _ in range(n):
        mats.append(b[at + 1:at + 1 + b[at]].decode())
        at += 1 + b[at]
    states, at = b[at], at + 1
    for _ in range(states):
        at += 1 + b[at] + 8
    steps, = struct.unpack_from("<H", b, at)
    at += 2
    cells = None
    for _ in range(steps):
        at += 16
        nv, at = b[at], at + 1
        for k in range(nv * states):
            nc, = struct.unpack_from("<I", b, at)
            at += 4
            if k == 0:
                cells = np.array(list(struct.iter_unpack("<bbbBB", b[at:at + 5 * nc])))
            at += 5 * nc
    assert at == len(b), path
    return mats, cells


def today(a):
    """Today's coarse model (the adult bin of assets/voxel-models/125/NAME.cvm) as a one-level
    `.fvx` on the world's own 125 mm grid, in the app's colours: `--app-palette`, the file
    `cargo run --release -p cubarium --example godot_palette -- --write FILE` writes from the
    presenter (`animals[NAME]["material:band"]`, the band by `voxel::colours::band`)."""
    p = paths(a)
    p["models"].mkdir(parents=True, exist_ok=True)
    mats, cells = read_cvm(REPO / "assets/voxel-models/125" / f"{a.name}.cvm")
    pal = json.loads(pathlib.Path(a.app_palette).read_text())
    coat = pal["animals"][a.name]
    order = pal["model_palette"]
    top = int(cells[:, 1].max())
    bands = 4
    names, mat = [], []
    for dx, dy, dz, m, _tag in cells:
        band = bands - 1 if top <= 0 else int(np.floor(min(max(dy, 0), top) / top * (bands - 1) + 0.5))
        hexc = coat[f"{order.index(mats[m])}:{band}"].lstrip("#")
        if hexc not in names:
            names.append(hexc)
        mat.append(names.index(hexc))
    name = f"{a.name}-today"
    write_fvx(p["models"] / f"{name}.fvx", 1, names, cells[:, :3].astype(np.int32), np.array(mat))
    add_palette(p, names)
    add_model(p, name)
    lo, hi = cells[:, :3].min(0), cells[:, :3].max(0)
    info = {"cvm": f"assets/voxel-models/125/{a.name}.cvm", "cells": int(len(cells)), "voxel_mm": WORLD_MM,
            "box_cells": [lo.tolist(), hi.tolist()], "colours": names, "app_palette": str(a.app_palette)}
    (p["models"] / f"{name}.json").write_text(json.dumps(info, indent=1) + "\n")
    print(name, info)


STAGES = {"prep": prep, "mesh": mesh, "collect": collect, "model": model, "today": today}


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("name")
    ap.add_argument("stages", nargs="+")
    ap.add_argument("--seed", choices=sorted(SEEDS))
    ap.add_argument("--wait", type=int, default=265, help="mesh: seconds to wait for the generation (then `collect`)")
    ap.add_argument("--art", help="the accepted illustration (RGBA); default ORGANISMS[NAME]")
    ap.add_argument("--head", help="which way the animal faces in the art: x,y,z (picture right, up, toward the viewer)")
    ap.add_argument("--size", help="today's adult length,width,height in metres")
    ap.add_argument("--per-world", type=int, help="the fine voxel is 125 mm over this (a power of two)")
    ap.add_argument("--colours", type=int, default=48,
                    help="art pixels in the palette (at most 255). 48: with 255 near-alike shades the chain's "
                         "rule (a coarser voxel takes the colour most of its eight children have) let the few "
                         "uniform colours, the ink and the white, win the coarse levels")
    ap.add_argument("--app-palette", help="godot_palette's file (today)")
    ap.add_argument("--run", type=pathlib.Path, default=RUN)
    a = ap.parse_args()
    if a.name not in ORGANISMS and not a.art:
        raise SystemExit(f"{a.name}: not in ORGANISMS; name its art with --art")
    a.run.mkdir(parents=True, exist_ok=True)
    stages = []
    for s in a.stages:
        stages += ["prep", "model", "today"] if s == "all" else [s]
    for s in stages:
        STAGES[s](a)


if __name__ == "__main__":
    main()
