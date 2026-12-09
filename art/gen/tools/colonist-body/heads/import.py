"""Bring the heads and hair the bodies were accepted with into the tool as voxels (run once; its output is committed).

  python heads/import.py

Wrysk accepted the two bodies (2026-12-08) from round 4's sheet, which drew the man with the short-haired stand-in
head and the woman with the drawn botanist head and its hair. Those four pieces are skinned voxel GLBs in scratch
(BODY-ART round 2 and COLONIST-HEAD); this reads each one's faces back to its voxels and writes
`heads/<piece>.npz`: `label` (0 empty, else 1 + an index into `colours`, per cell), `lo` (its first cell, tool axes:
x forward, y up, z the wearer's left; fine cells of 1/256 m), `colours` (sRGB hex), `role` (each colour's: skin,
shade, feature or hair) and `ratio` (a skin colour's linear ratio to the piece's main skin colour, the drawn shading
the tones keep; 1 for the rest).

Roles. The stand-in head's from its own materials (skin, shade; brow, iris, sclera, glint, mouth and lip are
features). The botanist head's from the drawing it was cut from: its skin colours are the drawing's skin swatches
(COLONIST-HEAD model.py SWATCHES: skin, jaw, temple, cheeks, nose, neck and ears), its others features. Hair is hair.
Cells with no face (inside) take the piece's commonest colour of its main role (never seen).
"""
import json
import struct
import sys
from pathlib import Path

import numpy as np

HERE = Path(__file__).resolve().parent
PITCH = 1 / 256
BODY_ART = Path('/build/scratch/BODY-ART')
HEAD = Path('/build/scratch/COLONIST-HEAD')
DRAWING = Path('/home/wrysk/wryskware/cubarium/art/gen/runs/colonist-look-2026-12-07/r4')
PIECES = {
    'stand-in-head': BODY_ART / 'colonist-head-man-stand-in-2',
    'short-hair': BODY_ART / 'colonist-hair-man-short-2',
    'botanist-head': HEAD / 'botanist-head-drawn',
    'botanist-hair': HEAD / 'botanist-hair',
}
SKIN_SWATCHES = ('skin', 'jaw', 'temple', 'cheek', 'cheek-middle', 'nose-light', 'nose-base', 'neck', 'neck-shadow')


def srgb_hex(lin):
    s = np.where(lin <= 0.0031308, lin * 12.92, 1.055 * np.clip(lin, 0, 1) ** (1 / 2.4) - 0.055)
    return ['%02x%02x%02x' % tuple(v) for v in np.clip(np.round(s * 255), 0, 255).astype(int)]


def lin(h):
    c = np.array([int(h[i:i + 2], 16) for i in (0, 2, 4)]) / 255
    return np.where(c <= 0.04045, c / 12.92, ((c + 0.055) / 1.055) ** 2.4)


def faces(path):
    """Each quad's owner cell (tool axes) and its sRGB hex."""
    raw = path.read_bytes()
    jl = struct.unpack_from('<I', raw, 12)[0]
    doc = json.loads(raw[20:20 + jl])
    start = 28 + jl

    def read(i):
        a = doc['accessors'][i]
        v = doc['bufferViews'][a['bufferView']]
        dim = {'VEC4': 4, 'VEC3': 3, 'SCALAR': 1}[a['type']]
        ty = {5126: '<f4', 5125: '<u4'}[a['componentType']]
        return np.frombuffer(raw, ty, a['count'] * dim, start + v.get('byteOffset', 0) + a.get('byteOffset', 0)).reshape(-1, dim)
    cells, hexes = [], []
    for p in doc['meshes'][0]['primitives']:
        at = p['attributes']
        pos = read(at['POSITION']) * [1, 1, -1] / PITCH
        nor = read(at['NORMAL']) * [1, 1, -1]
        col = read(at['COLOR_0'])
        tri = read(p['indices']).reshape(-1, 3)
        c = pos[tri].mean(1)
        n = nor[tri[:, 0]]
        cells.append(np.floor(c - .5 * n + 1e-4).astype(int))
        hexes += srgb_hex(col[tri[:, 0]].astype(float))
    return np.concatenate(cells), np.array(hexes)


def drawing_skin():
    """The botanist drawing's skin colours (model.py's swatches, as round 4's studio read them)."""
    import ast
    from PIL import Image
    tree = ast.parse((HEAD / 'model.py').read_text())
    out = []
    for name, view in [('SWATCHES', 'front'), ('SIDE_SWATCHES', 'side')]:
        node = next(n for n in tree.body if isinstance(n, ast.Assign) and getattr(n.targets[0], 'id', None) == name)
        image = Image.open(DRAWING / f'botanist-f-{view}.png')
        for key, pt in ast.literal_eval(node.value).items():
            if key in SKIN_SWATCHES or key.startswith('ear'):
                out.append(bytes(image.getpixel(pt)[:3]).hex())
    return out


def piece(name, src):
    npz = np.load(src.with_suffix('.bones.npz'))
    occ = npz['bone'] != 255
    lo = np.asarray(npz['lo'], int)
    cells, hexes = faces(src.with_suffix('.glb'))
    own = cells - lo
    assert np.all((own >= 0) & (own < occ.shape)) and occ[tuple(own.T)].all(), f'{name}: a face outside its voxels'
    colours = sorted(set(hexes))
    idx = np.array([colours.index(h) for h in hexes])
    flat = np.ravel_multi_index(own.T, occ.shape)
    label = np.zeros(occ.shape, np.uint16)
    # One colour a voxel: every face of a voxel must agree.
    order = np.lexsort((idx, flat))
    f, k = flat[order], idx[order]
    first = np.r_[True, f[1:] != f[:-1]]
    clash = np.unique(f[~first][k[~first] != k[np.flatnonzero(~first) - 1]]) if (~first).any() else []
    assert len(clash) == 0, f'{name}: {len(clash)} voxels with faces of two colours'
    label.ravel()[f[first]] = k[first] + 1
    if name == 'stand-in-head':
        names = list(npz['material_names'])
        pal = list(npz['palette_srgb'])
        kind = {'skin': 'skin', 'shade': 'shade'}
        role = {pal[m - 1]: kind.get(names[m], 'feature') for m in range(1, len(names))}
        assert set(colours) <= set(role), f'{name}: colours {set(colours) - set(role)} not in its palette'
        # Its materials and its faces agree, voxel by voxel.
        mat = npz['material'][tuple(own.T)]
        assert all(pal[m - 1] == h for m, h in zip(mat, hexes)), f'{name}: a face not its material colour'
        role = [role[c] for c in colours]
    elif name == 'botanist-head':
        skin = drawing_skin()
        role = ['skin' if np.min(np.max(abs(lin(c) - np.array([lin(s) for s in skin])), axis=1)) < .006 else 'feature'
                for c in colours]
    else:
        role = ['hair'] * len(colours)
    main = 'skin' if 'skin' in role else 'hair'
    count = np.bincount(label[label > 0] - 1, minlength=len(colours))
    fill = max((i for i in range(len(colours)) if role[i] == main), key=lambda i: count[i])
    label[occ & (label == 0)] = fill + 1
    assert np.array_equal(label > 0, occ)
    basis = lin(drawing_skin()[0]) if name == 'botanist-head' else None
    ratio = np.array([lin(c) / basis if basis is not None and r == 'skin' else np.ones(3) for c, r in zip(colours, role)])
    np.savez_compressed(HERE / f'{name}.npz', label=label, lo=lo, colours=np.array(colours), role=np.array(role), ratio=ratio,
                        source=str(src), head_joint_cells=npz['joints_m'][list(npz['names']).index('head')] / PITCH)
    print(name, 'cells', int(occ.sum()), 'box', list(occ.shape), 'lo', lo.tolist(), 'colours',
          {r: sum(1 for x in role if x == r) for r in sorted(set(role))},
          'cells by role', {r: int(sum(count[i] for i in range(len(colours)) if role[i] == r)) for r in sorted(set(role))})


if __name__ == '__main__':
    for name, src in PIECES.items():
        if len(sys.argv) < 2 or name in sys.argv[1:]:
            piece(name, src)
