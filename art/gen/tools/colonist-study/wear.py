"""Export the field comparison as workshop GLBs and fine rigs for an offscreen capture."""
import argparse
import json
from pathlib import Path
import sys
from types import SimpleNamespace
from tempfile import TemporaryDirectory

import numpy as np
from scipy import ndimage as ndi

import field
import study
import surface
from weights import fitted
import rig
from build import write_glb

TOOLS = Path(__file__).resolve().parents[1]
sys.path.extend([str(TOOLS), str(TOOLS / 'colonist-fit/lib')])
import clear
import veilhound_rig as frig


def workshop_choices(data, frame, build, *, field=False, goggles=False):
    """Embed the assembly choices in editable GLBs, excluding earlier proportion studies."""
    if frame != 'B' or 'look' not in data:
        return None
    look = json.loads(data['look'].item())
    if not look['carved']:
        return None
    return dict(format='Cubarium B', build=build, look=look, field=field, goggles=goggles)


def dressed(person, style, build, goggles=True):
    ratio = study.HEAD_SCALES[style]
    outfit, mount = field.fit(person, ratio, build == 'woman', with_bones=True, goggles=goggles)
    palette = list(person['palette'])
    grid = np.maximum.reduce([person[k] for k in ('base', 'face', 'hair', 'beard', 'glasses') if k in person])
    covered = outfit > 0
    grid = np.where(covered, outfit + len(palette), grid)
    bones = np.where(covered, mount, person['bone'])
    assert np.array_equal(bones == 255, grid == 0)
    assert np.all(bones[grid > 0] < len(rig.NAMES))
    assert ndi.label(grid > 0)[1] == 1
    return grid, bones, palette + list(field.COLOURS.values())


def export(source, out, style, build):
    hair = 'crop' if build == 'man' else 'bun'
    with np.load(source / f'{style}-{build}-{hair}.npz') as data:
        write_fitting(data, out, style, build)


def write_fitting(data, out, style, build, goggles=True):
    assert list(data['names']) == rig.NAMES
    rig.J[:] = data['joints']
    rig.hang = study.HANG[build]
    lo = data['lo']
    grid, bones, palette = dressed(data, style, build, goggles)
    # Check the actual rig poses against this fitted coat. The hands are separate
    # throughout the cycle, including the inward swing at the hip.
    person = SimpleNamespace(names=rig.NAMES, parents=rig.PARENTS, J=rig.J, lo=lo)
    clearance = clear.hands(rig, person, bones, grid > 0)
    worst = np.max(list(clearance.values()), axis=0)
    print(style, build, 'rest', clearance['rest'], 'max hand/forearm cells & depths', worst, flush=True)
    assert worst[1] == worst[3] == 0, (style, build, clearance)
    folder = out / style / build
    folder.mkdir(parents=True, exist_ok=True)
    glb = out / f'{style}-{build}.glb'
    # Keep the head and pack rigid. The panels below the belt follow the stride.
    binding = dict(whole=np.isin(bones, [4, 18]), refine=fitted(rig.J,lo))
    if 'template_bones' in data:
        binding['smooth_from'] = np.where(bones==4, data['template_bones'], bones)
    if 'skin' in data:
        rendered, palette, skin = surface.finish(data, grid, bones, palette, keys=True)
    else:
        rendered = grid
        tones = json.loads((TOOLS / 'colonist-body/skin-palette.json').read_text())['tones']
        skin = dict(format='SKIN1', drawn=[palette[0]],
                    tones=[dict(name=t['name'], colours=[t['hex']]) for t in tones])
    # The rig needs the unmodified keys for all five tones. Keep the Blender
    # file in ordinary display colours, so it also matches the wearer's base GLB.
    with TemporaryDirectory(dir=out) as stage:
        keyed = Path(stage)/glb.name if 'skin' in data else glb
        write_glb(keyed, rendered, bones, lo, palette, **binding)
        names, parents, joints, mesh, clips, unit = frig.read_rigged_glb(keyed)
    if 'skin' in data:
        tone = data['skin'][:,0].tolist().index(data['palette'][0])
        labels, colours = surface.display(rendered, palette, skin, tone)
        selection = workshop_choices(data, style, build, field=True, goggles=goggles)
        write_glb(glb, labels, bones, lo, colours, selection=selection, **binding)
    assert names == rig.NAMES and np.array_equal(parents, rig.PARENTS)
    assert np.allclose(joints, rig.J * rig.PITCH, atol=1e-6)
    assert set(clips) == {'rest', 'walk'} and clips['walk']['speed_mps'] == 1
    frig.write_rig(folder, names, parents, joints, mesh, clips, unit, stem=f'colonist-{build}')
    doc, _, _ = frig.read_rig(folder)
    height = int(np.flatnonzero(grid.any(axis=(0,2)))[-1])+1
    assert doc['box_voxels'][1] == height
    # Every tint key needs its own 6-bit bin, distinct from hair and the field kit.
    bins = [tuple(v >> 2 for v in bytes.fromhex(c)) for c in palette]
    for key in skin['drawn']:
        assert bins.count(tuple(v >> 2 for v in bytes.fromhex(key))) == 1, key
    (folder / 'skin.json').write_text(json.dumps(skin, indent=1) + '\n')
    print(glb, doc['box_voxels'], 'triangles', len(mesh['t']), flush=True)


if __name__ == '__main__':
    args = argparse.ArgumentParser()
    args.add_argument('source', type=Path)
    args.add_argument('out', type=Path)
    args.add_argument('--styles', default='AB')
    args.add_argument('--builds', nargs='+', default=['man', 'woman'])
    opt = args.parse_args()
    for frame in opt.styles:
        for body in opt.builds:
            export(opt.source, opt.out, frame, body)
