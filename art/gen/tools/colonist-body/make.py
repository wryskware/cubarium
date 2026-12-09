"""Build one base body as anatomy alone and write it as a skinned GLB with its bone side file.

  python make.py man|woman RUN
Writes RUN/colonist-body-<build>.glb and .bones.npz, and RUN/measure-<build>.json. The anatomy is lib/sculpt4.py's
BUILDS; the skeleton skeleton-<build>.json; the head and hair, joined in, heads/ (lib/heads.py); the skin, painted in
every tone, skin-palette.json (lib/skin.py), which also writes RUN/skin-<build>.json, the tones the game draws.
"""
import os, sys, json
from pathlib import Path
HERE = Path(__file__).resolve().parent
build, RUN = sys.argv[1], Path(sys.argv[2]).resolve()
RUN.mkdir(parents=True, exist_ok=True)
os.environ['BODY_DONOR'] = build
os.environ['BODY_ART_WORK'] = str(RUN)
sys.path.insert(0, str(HERE / 'lib'))
import numpy as np
from rig import J, NAMES, PARENTS, PITCH, DONOR
from build import write_glb, CLOTH, voxkit
import sculpt4 as S
import skin
import heads


def measure(g, b, lo):
    occ = g != 0
    c = np.argwhere(occ) + lo + .5
    bn = b[occ]
    idx = lambda *ns: np.isin(bn, [NAMES.index(n) for n in ns])
    trunk = idx('pelvis', 'spine', 'chest')
    out = {}
    def width(mask, y0, y1, axis=2, fn=max):
        vals = []
        for y in np.arange(np.floor(y0), np.ceil(y1)) + .5:
            m = mask & (c[:, 1] == y)
            if m.any():
                vals.append(np.ptp(c[m, axis]) + 1)
        return float(fn(vals))
    sy = J[NAMES.index('arm.upper.R')][1]
    lm = S.BUILDS[build]['landmarks']
    out['height'] = int(c[:, 1].max() + .5)
    out['shoulders (over deltoids)'] = width(trunk | idx('arm.upper.R', 'arm.upper.L'), sy - 10, sy + 2)
    out['chest width (torso only)'] = width(trunk, sy - 20, sy - 6)
    out['waist'] = width(trunk, lm[5] - 10, lm[5] + 10, fn=min)
    hy = J[NAMES.index('leg.upper.R')][1]
    out['hips (with thighs)'] = width(trunk | idx('leg.upper.R', 'leg.upper.L'), lm[3], hy + 6)
    out['chest depth'] = width(trunk, sy - 26, sy - 2, axis=0)
    out['waist depth'] = width(trunk, lm[5] - 4, lm[5] + 4, axis=0, fn=min)
    mid = (np.abs(c[:, 2]) < 1.5) & (c[:, 1] > 60) & idx('pelvis', 'spine', 'chest', 'leg.upper.R', 'leg.upper.L')
    out['crotch height'] = float(c[mid, 1].min() - .5)
    nk = idx('neck')
    out['neck (width x depth at its middle)'] = [width(nk, sy + 10, sy + 13), width(nk, sy + 10, sy + 13, axis=0)]
    for label, (p0, p1) in {'upper arm': ('arm.upper.R', 'arm.lower.R'), 'forearm': ('arm.lower.R', 'arm.hand.R'),
                            'thigh': ('leg.upper.R', 'leg.lower.R'), 'shin': ('leg.lower.R', 'leg.foot.R')}.items():
        a = J[NAMES.index(p0)]; e = J[NAMES.index(p1)]
        u = (e - a) / np.linalg.norm(e - a)
        f1 = np.array([1., 0, 0]) - u * u[0]; f1 /= np.linalg.norm(f1); f2 = np.cross(u, f1)
        m = idx(p0)
        L = np.linalg.norm(e - a)
        rows = []
        for t in np.linspace(.1, .9, 17):
            rel = c[m] - a
            sl = np.abs(rel @ u - t * L) < .7
            if sl.sum() < 4:
                continue
            rows.append((t, float(np.ptp(rel[sl] @ f1) + 1), float(np.ptp(rel[sl] @ f2) + 1)))
        # The upper arm's thickest is taken below the deltoid (from 30 % down the bone).
        thick = max([r for r in rows if r[0] >= .3] if label == 'upper arm' else rows, key=lambda r: r[1] + r[2])
        thin = min([r for r in rows if r[0] >= .6] or rows, key=lambda r: r[1] + r[2])
        out[label + ' thickest (depth x width, at)'] = [round(thick[1]), round(thick[2]), round(thick[0], 2)]
        out[label + ' narrowest low (depth x width, at)'] = [round(thin[1]), round(thin[2]), round(thin[0], 2)]
    a = J[NAMES.index('arm.lower.R')]; e = J[NAMES.index('arm.hand.R')]
    u = (e - a) / np.linalg.norm(e - a); f1 = np.array([1., 0, 0]) - u * u[0]; f1 /= np.linalg.norm(f1); f2 = np.cross(u, f1)
    L = np.linalg.norm(e - a); m = idx('arm.lower.R', 'arm.hand.R'); rel = c[m] - a; rows = []
    for t in np.linspace(.6, 1.0, 17):
        sl = np.abs(rel @ u - t * L) < .7
        if sl.sum() >= 4:
            rows.append((t, float(np.ptp(rel[sl] @ f1) + 1), float(np.ptp(rel[sl] @ f2) + 1)))
    w = min(rows, key=lambda r: r[1] + r[2])
    out['wrist (fore-aft x across, at)'] = [round(w[1]), round(w[2]), round(w[0], 2)]
    hm = idx('arm.hand.R'); hc = c[hm]; mid = hc[:, 1] < (e[1] - 8)
    out['hand breadth x thickness (palm)'] = [float(np.ptp(hc[mid & (hc[:, 1] > e[1] - 12), 0]) + 1),
                                             float(np.ptp(hc[mid & (hc[:, 1] > e[1] - 12), 2]) + 1)]
    foot = idx('leg.foot.R') & (c[:, 1] < 8)
    out['foot length x breadth'] = [float(np.ptp(c[foot, 0]) + 1), float(np.ptp(c[foot, 2]) + 1)]
    hand = idx('arm.hand.R')
    wrist_y = J[NAMES.index('arm.hand.R')][1]
    out['wrist to fingertip'] = float(wrist_y - c[hand, 1].min() + .5)
    out['cells'] = int(occ.sum())
    return out


def main():
    v = S.field(build)
    g, b, lo, surface = S.finish(build, v)
    occ = g != 0
    occ0 = occ.copy(); b0 = b.copy()
    keep = voxkit.main_piece(occ, np.argwhere(b == NAMES.index('pelvis'))[0])
    stray = int(occ.sum() - keep.sum())
    g[~keep] = 0; b[~keep] = 255; occ = keep
    if stray: print('stray cells dropped', stray, 'by bone', {NAMES[k]: int(n) for k, n in zip(*np.unique(b0[occ0 & ~keep], return_counts=True))})
    for s in ('R', 'L'):
        i = np.floor(J[NAMES.index('hold.' + s)]).astype(int) - lo
        assert b[tuple(i)] == NAMES.index('arm.hand.' + s), 'socket outside the palm'
        assert np.any(b[:, 0, :] == NAMES.index('leg.foot.' + s))
    body_cells = int(occ.sum())
    g, b, lo, hd = heads.join(build, g, b, lo, NAMES.index('head'))
    occ = g != 0
    loose = int(occ.sum() - voxkit.main_piece(occ, np.argwhere(b == NAMES.index('pelvis'))[0]).sum())
    print(build, 'head', hd['pieces'], 'shift', hd['shift'], 'cells', int(hd['piece'].sum()), 'joined', int(occ.sum()) - body_cells,
          'not joined face to face to the body', loose)
    stem = RUN / f'colonist-body-{build}'
    pal = json.loads((HERE / 'skin-palette.json').read_text())
    label, colours, skin_doc, counts = skin.paint(g, b, lo, NAMES, J, pal, hd)
    print(build, 'skin', json.dumps(counts))
    (RUN / f'skin-{build}.json').write_text(json.dumps(skin_doc, indent=1) + '\n')
    faces = write_glb(stem.with_suffix('.glb'), label, b, lo, colours, whole=hd['piece'])
    head = hd['shift']
    np.savez_compressed(stem.with_suffix('.bones.npz'), bone=b, lo=lo, voxel_m=PITCH, names=NAMES, parents=PARENTS,
                        joints_m=J * PITCH, matrices=np.tile(np.eye(4), (len(J), 1, 1)), material=g,
                        material_names=['empty', 'skin', 'skin-shade', 'underwear', 'kept'], label=label,
                        label_srgb=colours, head_offset_cells=np.array(head), piece=hd['piece'], loose_cells=loose)
    m = measure(g, b, lo)
    m.update(skin=counts, stray_cells_dropped=stray, quads=int(faces), paint=int(np.sum(g == 3)), skeleton=DONOR,
             head_offset_cells=head, head_pieces=hd['pieces'], head_cells=int(hd['piece'].sum()), loose_cells=loose)
    (RUN / f'measure-{build}.json').write_text(json.dumps(m, indent=1))
    print(build, json.dumps(m))
    import verify
    verify.verify(build)


if __name__ == '__main__':
    main()
