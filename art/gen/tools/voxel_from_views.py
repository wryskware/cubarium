#!/usr/bin/env python3
"""Build a voxel model at its true grid size from orthographic front / side / back views.

Pipeline (all mechanical; no look decisions are made here):

1. Segment each view from a flat background (distance from the border's median colour).
   Views come either as one sheet with three figures side by side (front, side, back, split
   on empty columns) or as three separate images.
2. Snap each view to the grid: scale so the figure (head top to sole) is exactly N cells
   tall, centre it on the centre line of its lower legs (bottom quarter of the figure, so a
   held prop does not drag the centre), centre line on a cell boundary. A cell is solid when
   at least half its pixels are figure (majority). Its colour is the modal index of a shared
   palette (k-means in Oklab over the figure pixels of all views), not an average, so edges
   stay crisp.
3. Carve the visual hull: voxel (x, y, z) is solid when the front silhouette covers (x, y)
   and the side silhouette covers (z, y).
4. Colour rule: every voxel takes its colour from the view whose surface is nearest to it
   (front for distance to the +z surface of its (x, y) column, back for the -z surface,
   side for the nearer of the +-x surfaces of its (z, y) row). Ties go to front/back before
   side, so an edge voxel visible from both front and side shows its front colour. If the
   chosen view has no colour at that cell (views disagree on the silhouette), the next
   nearest view is used.
5. Write MagicaVoxel .vox (palette included; Z up there, +y of the .vox is the figure's
   back) and a .glb of merged cubes with culled inner faces, flat per-face vertex colours,
   1 voxel = (height_m / N) metres, feet at the origin, +Y up, figure facing +Z
   (+X is the figure's left).

Axes: x = figure's left (image right in the front view), y = up, z = figure's front.

    voxel_from_views.py --sheet VIEWS.png --side-faces left --heights 32 16 \
        --name botanist --out DIR [--colors 20] [--height-m 1.0] [--render --concept C.png]
    voxel_from_views.py --front F.png --side S.png --back B.png ...

--side-faces: which way the figure faces in the side view (left or right of the image).
The hull uses only the silhouette, which is the same seen from either side; the flag only
orients depth (z).

Writes into --out: <name>-palette.png, <name>-<N>-grids.png (snapped views, enlarged
nearest-neighbour), <name>-<N>.vox, <name>-<N>.glb, <name>-<N>-rows.txt, and prints a
short report. With --render: render-<name>-<N>-{front34,back34}.png from `blender -b`
(Workbench, vertex colours, never a window) and <name>-compare.png with a header band.
"""

from __future__ import annotations

import argparse
import json
import pathlib
import struct

import numpy as np
from PIL import Image, ImageDraw

# ---------------------------------------------------------------- colour


def srgb_to_linear(c: np.ndarray) -> np.ndarray:
    c = c / 255.0
    return np.where(c <= 0.04045, c / 12.92, ((c + 0.055) / 1.055) ** 2.4)


def to_oklab(rgb: np.ndarray) -> np.ndarray:
    lin = srgb_to_linear(rgb.astype(np.float64))
    m1 = np.array([[0.4122214708, 0.5363325363, 0.0514459929],
                   [0.2119034982, 0.6806995451, 0.1073969566],
                   [0.0883024619, 0.2817188376, 0.6299787005]])
    lms = np.cbrt(lin @ m1.T)
    m2 = np.array([[0.2104542553, 0.7936177850, -0.0040720468],
                   [1.9779984951, -2.4285922050, 0.4505937099],
                   [0.0259040371, 0.7827717662, -0.8086757660]])
    return lms @ m2.T


def kmeans(x: np.ndarray, k: int, iters: int = 30, seed: int = 0) -> tuple[np.ndarray, np.ndarray]:
    """k-means with k-means++ init. Returns (centres, labels)."""
    rng = np.random.default_rng(seed)
    centres = [x[rng.integers(len(x))]]
    d2 = ((x - centres[0]) ** 2).sum(1)
    for _ in range(1, k):
        p = d2 / d2.sum()
        centres.append(x[rng.choice(len(x), p=p)])
        d2 = np.minimum(d2, ((x - centres[-1]) ** 2).sum(1))
    c = np.array(centres)
    for _ in range(iters):
        lab = (((x[:, None, :] - c[None]) ** 2).sum(2)).argmin(1)
        for j in range(k):
            sel = x[lab == j]
            if len(sel):
                c[j] = sel.mean(0)
    lab = (((x[:, None, :] - c[None]) ** 2).sum(2)).argmin(1)
    return c, lab


def assign(lab_px: np.ndarray, centres: np.ndarray) -> np.ndarray:
    out = np.empty(len(lab_px), dtype=np.int32)
    for s in range(0, len(lab_px), 200_000):
        chunk = lab_px[s:s + 200_000]
        out[s:s + 200_000] = (((chunk[:, None, :] - centres[None]) ** 2).sum(2)).argmin(1)
    return out


# ---------------------------------------------------------------- segmentation


def background_mask(rgb: np.ndarray, thresh: float) -> np.ndarray:
    """True where the pixel is figure (far from the border's median colour, in Oklab)."""
    border = np.concatenate([rgb[0], rgb[-1], rgb[:, 0], rgb[:, -1]])
    bg = np.median(border, axis=0)
    lab = to_oklab(rgb.reshape(-1, 3).astype(np.float64)).reshape(rgb.shape)
    bgl = to_oklab(bg[None].astype(np.float64))[0]
    d = np.sqrt(((lab - bgl) ** 2).sum(2))
    return d > thresh


def split_sheet(mask: np.ndarray, n: int = 3, min_gap: int = 8) -> list[tuple[int, int]]:
    """Column spans of the n widest figure runs separated by empty columns."""
    col = mask.sum(0) > max(2, mask.shape[0] // 200)
    runs, start, gap = [], None, 0
    for i, v in enumerate(col):
        if v:
            if start is None:
                start = i
            gap = 0
            end = i
        elif start is not None:
            gap += 1
            if gap >= min_gap:
                runs.append((start, end + 1))
                start = None
    if start is not None:
        runs.append((start, end + 1))
    runs = sorted(sorted(runs, key=lambda r: r[1] - r[0], reverse=True)[:n])
    if len(runs) != n:
        raise SystemExit(f"expected {n} figures in the sheet, found {len(runs)}")
    return runs


def largest_rows(mask: np.ndarray) -> tuple[int, int]:
    rows = np.where(mask.sum(1) > 0)[0]
    return rows[0], rows[-1] + 1


# ---------------------------------------------------------------- snapping


class View:
    def __init__(self, name: str, rgb: np.ndarray, mask: np.ndarray, mirror: bool = False):
        if mirror:
            rgb, mask = rgb[:, ::-1], mask[:, ::-1]
        self.name, self.rgb, self.mask = name, rgb, mask
        self.top, self.bottom = largest_rows(mask)
        h = self.bottom - self.top
        legs = mask[self.bottom - h // 4:self.bottom]
        ys, xs = np.nonzero(legs)
        self.cx = xs.mean()

    def snap(self, n: int, pal_idx_img: np.ndarray, k: int) -> tuple[np.ndarray, np.ndarray, int]:
        """Returns (solid[h=n, w], colour index[h, w] (-1 empty), centre column)."""
        s = (self.bottom - self.top) / n
        half = int(np.ceil(max(self.cx, self.mask.shape[1] - self.cx) / s)) + 1
        w = 2 * half
        solid = np.zeros((n, w), bool)
        col = np.full((n, w), -1, np.int32)
        for r in range(n):  # r = 0 is the top row
            y0, y1 = self.top + r * s, self.top + (r + 1) * s
            ya, yb = int(round(y0)), max(int(round(y1)), int(round(y0)) + 1)
            for c in range(w):
                x0 = self.cx + (c - half) * s
                xa, xb = int(round(x0)), int(round(x0 + s))
                xa, xb = max(xa, 0), min(xb, self.mask.shape[1])
                if xb <= xa:
                    continue
                m = self.mask[ya:yb, xa:xb]
                if m.size and m.mean() >= 0.5:
                    solid[r, c] = True
                    idx = pal_idx_img[ya:yb, xa:xb][m]
                    col[r, c] = np.bincount(idx, minlength=k).argmax()
        return solid, col, half


def trim_pair(a: np.ndarray, ca: np.ndarray, half: int) -> tuple[np.ndarray, np.ndarray, int]:
    """Drop empty columns symmetrically so the centre line stays on a cell boundary."""
    used = np.where(a.any(0))[0]
    lo, hi = used[0], used[-1] + 1
    ext = max(half - lo, hi - half)
    a2, c2 = a[:, half - ext:half + ext], ca[:, half - ext:half + ext]
    return a2, c2, ext


# ---------------------------------------------------------------- carving


def carve(front, fcol, side, scol, back, bcol):
    """front/back: [n, W] (row 0 top), side: [n, D] with column 0 = figure's back.
    Returns solid[x, y, z] and colour index[x, y, z] with y = 0 at the feet."""
    n, W = front.shape
    D = side.shape[1]
    F = front[::-1].T  # [x, y]
    S = side[::-1].T   # [z, y]
    Fc, Sc = fcol[::-1].T, scol[::-1].T
    Bc = bcol[::-1].T if bcol is not None else None
    solid = F[:, :, None] & S.T[None, :, :]  # x, y, z
    X, Y, Z = solid.shape
    col = np.full(solid.shape, -1, np.int32)
    big = 10 ** 6
    for x in range(X):
        for y in range(Y):
            zs = np.where(solid[x, y])[0]
            if not len(zs):
                continue
            zmin, zmax = zs[0], zs[-1]
            for z in zs:
                xs = np.where(solid[:, y, z])[0]
                d_side = min(x - xs[0], xs[-1] - x)
                cands = [(zmax - z, 0, Fc[x, y]),
                         (z - zmin, 0, Bc[x, y] if Bc is not None else -1),
                         (d_side, 1, Sc[z, y])]
                cands.sort(key=lambda t: (t[0], t[1]))
                c = next((v for _, _, v in cands if v >= 0), -1)
                col[x, y, z] = c
    return solid, col


def concavity_report(solid: np.ndarray, front: np.ndarray, side: np.ndarray) -> list[str]:
    """Rows where the hull's depth is the whole side width though the front is narrow, etc.
    Mechanical summary: per row, voxels / (front width * side depth)."""
    out = []
    X, Y, Z = solid.shape
    for y in range(Y - 1, -1, -1):
        fw = solid[:, y, :].any(1).sum()
        sd = solid[:, y, :].any(0).sum()
        out.append(f"y={y:2d} front-width={fw:2d} side-depth={sd:2d} voxels={solid[:, y, :].sum()}")
    return out


# ---------------------------------------------------------------- writers


def write_vox(path: pathlib.Path, solid, col, palette_rgb):
    X, Y, Z = solid.shape
    pts = []
    for x, y, z in zip(*np.nonzero(solid)):
        # .vox is Z up: vox x = x, vox y = back-to-front flipped (so the figure faces -y),
        # vox z = y. A proper rotation, no mirror.
        pts.append(struct.pack("<BBBB", x, Z - 1 - z, y, int(col[x, y, z]) + 1))
    size = struct.pack("<iii", X, Z, Y)
    xyzi = struct.pack("<i", len(pts)) + b"".join(pts)
    rgba = bytearray()
    for i in range(256):
        if i < len(palette_rgb):
            r, g, b = palette_rgb[i]
            rgba += bytes([r, g, b, 255])
        else:
            rgba += bytes([0, 0, 0, 255])

    def chunk(cid, content, children=b""):
        return cid + struct.pack("<ii", len(content), len(children)) + content + children

    children = chunk(b"SIZE", size) + chunk(b"XYZI", xyzi) + chunk(b"RGBA", bytes(rgba))
    path.write_bytes(b"VOX " + struct.pack("<i", 150) + chunk(b"MAIN", b"", children))


FACES = [  # normal, 4 corners (counter-clockwise seen from outside)
    ((1, 0, 0), [(1, 0, 0), (1, 1, 0), (1, 1, 1), (1, 0, 1)]),
    ((-1, 0, 0), [(0, 0, 0), (0, 0, 1), (0, 1, 1), (0, 1, 0)]),
    ((0, 1, 0), [(0, 1, 0), (0, 1, 1), (1, 1, 1), (1, 1, 0)]),
    ((0, -1, 0), [(0, 0, 0), (1, 0, 0), (1, 0, 1), (0, 0, 1)]),
    ((0, 0, 1), [(0, 0, 1), (1, 0, 1), (1, 1, 1), (0, 1, 1)]),
    ((0, 0, -1), [(0, 0, 0), (0, 1, 0), (1, 1, 0), (1, 0, 0)]),
]


def write_glb(path: pathlib.Path, solid, col, palette_rgb, voxel_m: float, origin_xz):
    X, Y, Z = solid.shape
    pad = np.zeros((X + 2, Y + 2, Z + 2), bool)
    pad[1:-1, 1:-1, 1:-1] = solid
    lin = srgb_to_linear(np.array(palette_rgb, np.float64))
    pos, nrm, clr, idx = [], [], [], []
    ox, oz = origin_xz
    for x, y, z in zip(*np.nonzero(solid)):
        c = lin[col[x, y, z]]
        for n, corners in FACES:
            if pad[x + 1 + n[0], y + 1 + n[1], z + 1 + n[2]]:
                continue
            base = len(pos)
            for cx, cy, cz in corners:
                pos.append(((x + cx - ox) * voxel_m, (y + cy) * voxel_m, (z + cz - oz) * voxel_m))
                nrm.append(n)
                clr.append(c)
            idx += [base, base + 1, base + 2, base, base + 2, base + 3]
    P = np.array(pos, np.float32)
    N = np.array(nrm, np.float32)
    C = np.array(clr, np.float32)
    I = np.array(idx, np.uint32)
    blobs = [I.tobytes(), P.tobytes(), N.tobytes(), C.tobytes()]
    views, off, binbuf = [], 0, b""
    for i, b in enumerate(blobs):
        while len(binbuf) % 4:
            binbuf += b"\0"
        off = len(binbuf)
        binbuf += b
        views.append({"buffer": 0, "byteOffset": off, "byteLength": len(b),
                      "target": 34963 if i == 0 else 34962})
    while len(binbuf) % 4:
        binbuf += b"\0"
    gltf = {
        "asset": {"version": "2.0", "generator": "cubarium voxel_from_views.py"},
        "scene": 0, "scenes": [{"nodes": [0]}],
        "nodes": [{"mesh": 0, "name": path.stem}],
        "meshes": [{"name": path.stem, "primitives": [{
            "attributes": {"POSITION": 1, "NORMAL": 2, "COLOR_0": 3},
            "indices": 0, "material": 0}]}],
        "materials": [{"name": "voxel", "pbrMetallicRoughness": {
            "baseColorFactor": [1, 1, 1, 1], "metallicFactor": 0.0, "roughnessFactor": 1.0}}],
        "buffers": [{"byteLength": len(binbuf)}],
        "bufferViews": views,
        "accessors": [
            {"bufferView": 0, "componentType": 5125, "count": len(I), "type": "SCALAR"},
            {"bufferView": 1, "componentType": 5126, "count": len(P), "type": "VEC3",
             "min": P.min(0).tolist(), "max": P.max(0).tolist()},
            {"bufferView": 2, "componentType": 5126, "count": len(N), "type": "VEC3"},
            {"bufferView": 3, "componentType": 5126, "count": len(C), "type": "VEC3"},
        ],
    }
    js = json.dumps(gltf, separators=(",", ":")).encode()
    while len(js) % 4:
        js += b" "
    out = struct.pack("<III", 0x46546C67, 2, 12 + 8 + len(js) + 8 + len(binbuf))
    out += struct.pack("<II", len(js), 0x4E4F534A) + js
    out += struct.pack("<II", len(binbuf), 0x004E4942) + binbuf
    path.write_bytes(out)
    return len(I) // 6


# ---------------------------------------------------------------- pictures


def grid_png(grids, palette_rgb, cell: int) -> Image.Image:
    bgc = (40, 40, 48)
    gap = cell * 2
    n = grids[0][1].shape[0]
    W = sum(g[1].shape[1] for g in grids) * cell + gap * (len(grids) + 1)
    H = n * cell + gap * 2 + 28
    im = Image.new("RGB", (W, H), bgc)
    d = ImageDraw.Draw(im)
    x = gap
    for name, colgrid in grids:
        h, w = colgrid.shape
        d.text((x, 8), name, fill=(230, 230, 230))
        for r in range(h):
            for c in range(w):
                v = colgrid[r, c]
                if v >= 0:
                    x0, y0 = x + c * cell, 28 + gap + r * cell
                    d.rectangle([x0, y0, x0 + cell - 1, y0 + cell - 1], fill=tuple(palette_rgb[v]))
        x += w * cell + gap
    return im


def palette_png(palette_rgb, counts) -> Image.Image:
    sw = 48
    im = Image.new("RGB", (sw * len(palette_rgb), sw + 16), (255, 255, 255))
    d = ImageDraw.Draw(im)
    for i, (c, k) in enumerate(zip(palette_rgb, counts)):
        d.rectangle([i * sw, 0, i * sw + sw - 1, sw - 1], fill=tuple(c))
        d.text((i * sw + 2, sw + 2), str(i + 1), fill=(0, 0, 0))
    return im


# ---------------------------------------------------------------- headless render

BLENDER_SCRIPT = r'''
import bpy, sys, math
from mathutils import Vector
argv = sys.argv[sys.argv.index("--") + 1:]
glb, prefix = argv[0], argv[1]
bpy.ops.wm.read_factory_settings(use_empty=True)
bpy.ops.import_scene.gltf(filepath=glb)
sc = bpy.context.scene
sc.render.engine = "BLENDER_WORKBENCH"
sc.view_settings.view_transform = "Standard"
sh = sc.display.shading
sh.color_type = "VERTEX"
sh.light = "STUDIO"
sh.studio_light = "paint.sl"   # keeps the palette colours readable, still shows the form
sh.background_type = "VIEWPORT"
sh.background_color = (0.86, 0.86, 0.86)
sc.render.resolution_x, sc.render.resolution_y = 640, 900
cd = bpy.data.cameras.new("cam"); cd.type = "ORTHO"; cd.ortho_scale = 1.25
cam = bpy.data.objects.new("cam", cd); sc.collection.objects.link(cam); sc.camera = cam
t = Vector((0, 0, 0.5))  # Blender Z up; the figure faces -Y after glTF import
for tag, az in (("front34", -35), ("back34", 145)):
    a, el = math.radians(az), math.radians(20)  # azimuth from her front toward her right
    cam.location = t + Vector((math.sin(a) * math.cos(el), -math.cos(a) * math.cos(el), math.sin(el))) * 5
    cam.rotation_euler = (t - cam.location).to_track_quat("-Z", "Y").to_euler()
    sc.render.filepath = prefix + "-" + tag + ".png"
    bpy.ops.render.render(write_still=True)
'''

FONT = "/usr/share/fonts/TTF/DejaVuSans-Bold.ttf"


def render_and_compare(out: pathlib.Path, name: str, heights, height_m: float, concept: str | None):
    import subprocess
    import tempfile
    from PIL import ImageFont
    with tempfile.TemporaryDirectory() as td:
        bs = pathlib.Path(td) / "render.py"
        bs.write_text(BLENDER_SCRIPT)
        for n in heights:
            subprocess.run(["timeout", "240", "blender", "-b", "--factory-startup", "--python", str(bs),
                            "--", str(out / f"{name}-{n}.glb"), str(out / f"render-{name}-{n}")],
                           check=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    font = ImageFont.truetype(FONT, 34)
    small = ImageFont.truetype(FONT, 24)
    cols = []
    if concept:
        c = Image.open(concept).convert("RGB")
        c = c.resize((int(c.width * 900 / c.height), 900), Image.LANCZOS)
        cols.append(("concept", [c]))
    for n in heights:
        mm = height_m / n * 1000
        ims = [Image.open(out / f"render-{name}-{n}-{t}.png").convert("RGB") for t in ("front34", "back34")]
        cols.append((f"{n} tall ({mm:g} mm)", ims))
    band, sub, pad = 70, 36, 20
    W = sum(sum(i.width for i in ims) for _, ims in cols) + pad * (len(cols) + 1)
    H = band + sub + 900 + pad
    sheet = Image.new("RGB", (W, H), (219, 219, 219))
    d = ImageDraw.Draw(sheet)
    d.rectangle([0, 0, W, band], fill=(34, 34, 40))
    x = pad
    for label, ims in cols:
        w = sum(i.width for i in ims)
        tw = d.textlength(label, font=font)
        d.text((x + (w - tw) / 2, 16), label, font=font, fill=(245, 245, 245))
        xx = x
        for i, im in enumerate(ims):
            if len(ims) == 2:
                s = "front three-quarter" if i == 0 else "back three-quarter"
                d.text((xx + 12, band + 6), s, font=small, fill=(40, 40, 40))
            sheet.paste(im, (xx, band + sub))
            xx += im.width
        x += w + pad
    sheet.save(out / f"{name}-compare.png")


# ---------------------------------------------------------------- main


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--sheet")
    ap.add_argument("--front")
    ap.add_argument("--side")
    ap.add_argument("--back")
    ap.add_argument("--side-faces", choices=["left", "right"], required=True)
    ap.add_argument("--heights", type=int, nargs="+", default=[32, 16])
    ap.add_argument("--colors", type=int, default=20)
    ap.add_argument("--height-m", type=float, default=1.0)
    ap.add_argument("--bg-thresh", type=float, default=0.06, help="Oklab distance from background")
    ap.add_argument("--render", action="store_true",
                    help="render front/back three-quarter views headless (blender -b) and a comparison sheet")
    ap.add_argument("--concept", help="concept image shown beside the renders in the comparison")
    ap.add_argument("--name", required=True)
    ap.add_argument("--out", required=True)
    a = ap.parse_args()
    out = pathlib.Path(a.out).resolve()
    out.mkdir(parents=True, exist_ok=True)

    if a.sheet:
        rgb = np.asarray(Image.open(a.sheet).convert("RGB"))
        mask = background_mask(rgb, a.bg_thresh)
        spans = split_sheet(mask)
        parts = [(rgb[:, s:e], mask[:, s:e]) for s, e in spans]
    else:
        parts = []
        for p in (a.front, a.side, a.back):
            rgb = np.asarray(Image.open(p).convert("RGB"))
            parts.append((rgb, background_mask(rgb, a.bg_thresh)))

    # Shared palette over the figure pixels of all views.
    labs = [to_oklab(r[m].astype(np.float64)) for r, m in parts]
    allp = np.concatenate(labs)
    rng = np.random.default_rng(0)
    sample = allp[rng.choice(len(allp), min(60_000, len(allp)), replace=False)]
    centres, _ = kmeans(sample, a.colors)
    idx_imgs = []
    for (r, m), lab in zip(parts, labs):
        img = np.zeros(m.shape, np.int32)
        img[m] = assign(lab, centres)
        idx_imgs.append(img)
    # Palette colour = median sRGB of the member pixels (a real drawn colour, not a blend
    # across clusters).
    allrgb = np.concatenate([r[m] for r, m in parts])
    allidx = np.concatenate([i[m] for i, (r, m) in zip(idx_imgs, parts)])
    palette = []
    counts = []
    for j in range(a.colors):
        sel = allrgb[allidx == j]
        counts.append(len(sel))
        palette.append(tuple(int(v) for v in np.median(sel, 0)) if len(sel) else (255, 0, 255))
    palette_png(palette, counts).save(out / f"{a.name}-palette.png")

    front = View("front", *parts[0])
    side = View("side", *parts[1], mirror=(a.side_faces == "left"))  # figure faces right = +z
    back = View("back", *parts[2], mirror=True)
    # The mirrored images need mirrored index maps too.
    idx_front = idx_imgs[0]
    idx_side = idx_imgs[1][:, ::-1] if a.side_faces == "left" else idx_imgs[1]
    idx_back = idx_imgs[2][:, ::-1]

    print(f"palette: {a.colors} colours (k-means in Oklab, modal per cell)")
    for n in a.heights:
        fs, fc, fh = front.snap(n, idx_front, a.colors)
        bs, bc, bh = back.snap(n, idx_back, a.colors)
        ss, sc, sh = side.snap(n, idx_side, a.colors)
        fs, fc, fe = trim_pair(fs, fc, fh)
        ss, sc, se = trim_pair(ss, sc, sh)
        # Back grid onto the front's width.
        bw = np.zeros_like(fs)
        bcw = np.full_like(fc, -1)
        lo = bh - fe
        for c in range(fs.shape[1]):
            cc = lo + c
            if 0 <= cc < bs.shape[1]:
                bw[:, c], bcw[:, c] = bs[:, cc], bc[:, cc]
        agree = (fs & bw).sum() / max((fs | bw).sum(), 1)
        solid, col = carve(fs, fc, ss, sc, bw, bcw)
        # Feet at origin: centre of the bottom layer's footprint.
        foot = np.argwhere(solid[:, 0, :])
        ox, oz = foot[:, 0].mean() + 0.5, foot[:, 1].mean() + 0.5
        vm = a.height_m / n
        write_vox(out / f"{a.name}-{n}.vox", solid, col, palette)
        quads = write_glb(out / f"{a.name}-{n}.glb", solid, col, palette, vm, (ox, oz))
        cell = max(4, 384 // n)
        grid_png([("front", fc), ("side (faces right)", sc), ("back (mirrored)", bc[:, max(lo, 0):])],
                 palette, cell).save(out / f"{a.name}-{n}-grids.png")
        X, Y, Z = solid.shape
        used = len(set(col[solid].tolist()))
        print(f"N={n}: voxel {vm * 1000:.2f} mm, grid {X}x{Y}x{Z} (w x h x d), "
              f"{solid.sum()} voxels, {quads} faces, {used} palette entries used, "
              f"front/back silhouette IoU {agree:.2f}")
        (out / f"{a.name}-{n}-rows.txt").write_text("\n".join(concavity_report(solid, fs, ss)) + "\n")
    if a.render:
        render_and_compare(out, a.name, a.heights, a.height_m, a.concept)
        print(f"comparison: {out / (a.name + '-compare.png')}")


if __name__ == "__main__":
    main()
