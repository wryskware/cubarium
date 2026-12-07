"""Measure the Veilhound handoffs on the common world lattice, including hidden cells."""
import importlib.util
import json
from pathlib import Path
import sys
import tempfile

# Archived builders are read-only, including their bytecode caches.
sys.dont_write_bytecode = True
import numpy as np
import build

ROOT = Path(__file__).resolve().parent
MOUTH = ('muzzle', 'muzzle_lo', 'tooth', 'mouth', 'throat')


def archived(number):
    path = ROOT / f'round-{number}/build.py'
    spec = importlib.util.spec_from_file_location(f'veilhound_round_{number}', path)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def head_mask(v):
    ids = [i for i,n in enumerate(v.names) if n == 'head' or n.startswith(('veil.', 'lip.'))]
    return np.isin(v.b, ids)


def symmetry(v):
    h = head_mask(v)
    indices = np.argwhere(h)
    low, high = indices.min(0), indices.max(0) + 1
    sl = tuple(slice(a,b) for a,b in zip(low,high))
    zz = v.lo[2] + np.array([low[2], high[2]])
    extent = max(-zz[0], zz[1])
    pad = ((0,0), (0,0), (extent+zz[0], extent-zz[1]))
    g = np.pad(np.where(h[sl], v.g[sl], 0), pad)
    b = np.pad(np.where(h[sl], v.b[sl], 255), pad, constant_values=255)
    partners = np.arange(256)
    for i, n in enumerate(v.names):
        if n.endswith(('.R', '.L')):
            partners[i] = v.bi[n[:-1] + ('L' if n[-1]=='R' else 'R')]
    mirrored_b = partners[b[:,:,::-1]]
    mirrored_g = g[:,:,::-1]
    diff = (g != mirrored_g) | (b != mirrored_b)
    count = lambda x: int(np.count_nonzero(x))
    return dict(occupied=count((g>0) != (mirrored_g>0)), material=count(g != mirrored_g),
                material_or_bone=count(diff), by_bone_occupancy={
                    n:count((b==i) != (mirrored_b==i)) for i,n in enumerate(v.names) if np.any(b==i)},
                by_material={n:count((g==i) != (mirrored_g==i)) for n,i in build.MID.items() if np.any(g==i)})


def aligned(v, attr, lo, hi, empty):
    result = np.full(hi-lo, empty, dtype=np.uint8)
    at = v.lo - lo
    dest = tuple(slice(i,i+d) for i,d in zip(at,v.g.shape))
    result[dest] = getattr(v,attr)
    return result


def compare_models(old, fourth, new):
    lo = np.min([v.lo for v in (old, fourth, new)], axis=0)
    hi = np.max([v.lo+v.g.shape for v in (old, fourth, new)], axis=0)
    material = [aligned(v,'g',lo,hi,0) for v in (old,fourth,new)]
    owner = [aligned(v,'b',lo,hi,255) for v in (old,fourth,new)]
    ids = [i for i,n in enumerate(new.names) if n=='head' or n.startswith(('veil.','lip.'))]
    heads = [np.isin(b, ids) for b in owner]
    body = ~(heads[1] | heads[2])
    changed = (owner[1]!=owner[2]) | (material[1]!=material[2])
    beyond = int(np.count_nonzero(body & changed))
    report = {}
    for name in MOUTH:
        a,c = (g==build.MID[name] for g in (material[0], material[2]))
        assert np.array_equal(a,c) and np.array_equal(owner[0][a],owner[2][c]), name
        report[name] = int(c.sum())
    colour_ids = [build.MID['muzzle'], build.MID['muzzle_lo']]
    cyan = np.isin(material[0], colour_ids)
    covered, uncovered = 0, 0
    for axis in range(3):
        for sign in (-1,1):
            exposed = [cyan & (np.roll(g, sign, axis=axis)==0) for g in (material[0],material[2])]
            covered += int(np.count_nonzero(exposed[0] & ~exposed[1]))
            uncovered += int(np.count_nonzero(exposed[1] & ~exposed[0]))
    join = 0
    neck = np.isin(owner[2], [new.bi[f'neck.{i}'] for i in range(1,5)])
    for axis in range(3):
        for sign in (-1,1):
            join += int(np.count_nonzero(heads[2] & np.roll(neck, sign, axis=axis)))
    raw_head_difference = int(np.count_nonzero(((material[0] != material[2]) | (owner[0] != owner[2])) &
                                                (heads[0] | heads[2])))
    return dict(mouth_identical_positions_and_owners=report, body_differences_outside_head_union=beyond,
                newly_covered_cyan_faces=covered, newly_exposed_cyan_faces=uncovered, head_to_neck_shared_faces=join, head_difference_from_round_3=raw_head_difference)


def main():
    packages = {3:archived(3), 4:archived(4), 5:build}
    out = {'plane':'z = 0 m; world grid index z reflects to -1-z. Counts include both sides.',
           'counts':{}, 'comparison':{}}
    for name, pose, mane, gape, lobes, deliver in build.VARIANTS:
        if not deliver:
            continue
        versions = []
        expected_rig = None
        for n,module in packages.items():
            v = module.Body(pose,mane,gape,lobes)
            folder = ROOT if n==5 else ROOT/f'round-{n}'
            with np.load(folder/f'veilhound-{name}.bones.npz') as data:
                assert np.array_equal(v.b, data['bone']) and np.array_equal(v.lo, data['lo'])
                assert np.array_equal(v.M, data['matrices'])
                rig = (data['names'],data['parents'],data['joints_m'])
                if expected_rig is not None:
                    assert all(np.array_equal(a,b) for a,b in zip(rig,expected_rig))
                expected_rig = rig
            # Rebuild the same GLB into scratch and compare every byte, including all vertex colours.
            file = f'veilhound-{name}.glb'
            with tempfile.TemporaryDirectory(prefix='veilhound-audit-', dir=ROOT/'work') as temp:
                mesh = Path(temp) / file
                v.write(str(mesh), bones=False)
                assert mesh.read_bytes() == (folder/file).read_bytes(), (n,file)
            versions.append(v)
            counts = symmetry(v)
            if n==5 and not gape:
                assert counts['material_or_bone']==0, (name,counts)
            out['counts'].setdefault(name,{})[f'round-{n}'] = counts
        r = compare_models(*versions)
        assert r['head_to_neck_shared_faces'] > 0 and r['newly_covered_cyan_faces'] == 0
        out['comparison'][name] = r
    r4 = packages[4]
    # Change only the two main lobe transforms. This tests whether the eyes or petals
    # have a second source of asymmetry beneath the differently posed main plates.
    r4.POSES['standing'] = {k:v for k,v in r4.POSES['standing'].items() if k not in ('veil.L','veil.R')}
    neutral = symmetry(r4.Body())
    assert neutral['material'] == 0 and neutral['occupied'] == 0
    out['round-4-neutral-main-lobes'] = neutral
    (ROOT/'fit/veilhound-symmetry.json').write_text(json.dumps(out,indent=2)+'\n')
    for item,rounds in out['counts'].items():
        print(item, [tuple(c[k] for k in ('occupied','material','material_or_bone')) for c in rounds.values()],
              out['comparison'][item],flush=True)


if __name__ == '__main__':
    main()
