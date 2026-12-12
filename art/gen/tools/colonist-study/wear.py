"""Export the field comparison as workshop GLBs and fine rigs for an offscreen capture."""
import argparse
import json
from pathlib import Path
import sys
from types import SimpleNamespace

import numpy as np
from scipy import ndimage as ndi

import field
import rig
from build import write_glb

TOOLS = Path(__file__).resolve().parents[1]
sys.path.extend([str(TOOLS), str(TOOLS / 'colonist-fit/lib')])
import clear
import veilhound_rig as frig


def dressed(person, style, build):
    ratio = {'A': 1., 'B': 1.19}[style]
    outfit, mount = field.fit(person, ratio, build == 'woman', with_bones=True)
    palette = list(person['palette'])
    grid = np.maximum.reduce([person[k] for k in ('base', 'face', 'hair')])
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
        assert list(data['names']) == rig.NAMES
        rig.J[:] = data['joints']
        rig.hang = rig.HANG[build]
        lo = data['lo']
        grid, bones, palette = dressed(data, style, build)
    # Check the actual rig poses against this fitted coat. The hands are separate
    # throughout the cycle, including the inward swing at the hip.
    person = SimpleNamespace(names=rig.NAMES, parents=rig.PARENTS, J=rig.J, lo=lo)
    clearance = clear.hands(rig, person, bones, grid > 0)
    worst = np.max(list(clearance.values()), axis=0)
    print(style, build, 'rest', clearance['rest'], 'max hand/forearm cells & depths', worst, flush=True)
    assert worst[1] == 0, (style, build, clearance)
    folder = out / style / build
    folder.mkdir(parents=True, exist_ok=True)
    glb = out / f'{style}-{build}.glb'
    # Keep the pack, head and loose hem rigid on their own bones. Filter shoulder,
    # knee and elbow weights as for the original bodies.
    rigid = np.isin(bones, [4, 17, 18])
    write_glb(glb, grid, bones, lo, palette, whole=rigid)
    names, parents, joints, mesh, clips, unit = frig.read_rigged_glb(glb)
    assert names == rig.NAMES and np.array_equal(parents, rig.PARENTS)
    assert np.allclose(joints, rig.J * rig.PITCH, atol=1e-6)
    assert set(clips) == {'rest', 'walk'} and clips['walk']['speed_mps'] == 1
    frig.write_rig(folder, names, parents, joints, mesh, clips, unit, stem=f'colonist-{build}')
    doc, _, _ = frig.read_rig(folder)
    assert doc['box_voxels'][1] == 256
    # Use the game's five tones for the exposed skin. Eyes, hair and kit keep their colours.
    tones = json.loads((TOOLS / 'colonist-body/skin-palette.json').read_text())['tones']
    skin = dict(format='SKIN1', drawn=[palette[0]],
                tones=[dict(name=t['name'], colours=[t['hex']]) for t in tones])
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
