"""Pack the actual 256-cell workshop pieces in a single offline inspection page."""
import base64
from dataclasses import asdict, replace
import json
from pathlib import Path
import sys

import numpy as np

import field
import portraits
import study
import wear
from build import faces, glb_armature, vertex_skin
from cast import CAST
from weights import fitted

SIZE = (76,256,128)
DEFAULTS = {'Cartographer':'man','Botanist':'woman',**CAST}


def encode(a):
    """Consecutive occupied runs. Each little-endian pair is start, (length << 8) + colour."""
    voxel = a.ravel()
    cuts = np.r_[0, np.flatnonzero(voxel[1:] != voxel[:-1])+1, len(voxel)]
    start, width = cuts[:-1], np.diff(cuts)
    selected = voxel[start]>0
    pairs = np.stack((start, (width << 8)+voxel[start]),axis=1)[selected].astype('<u4')
    return base64.b64encode(pairs.tobytes()).decode('ascii')


def attachments(grid, bones, pivots):
    """GLB corner weights for a body in base layers or its fitted coat.

    The bare neck is included, even where a beard or a different jaw would cover
    it. The browser overrides corners touching a mounted head with its rigid joint.
    """
    quads, _, _ = faces(grid)
    size = np.array(grid.shape)+1
    ids = np.unique(np.ravel_multi_index(quads.transpose(2,0,1),size))
    positions = np.stack(np.unravel_index(ids,size),axis=1)
    joints, values = vertex_skin(bones,positions,np.isin(bones,[4,18]),
                                 refine=fitted(pivots,study.LO))
    packed = joints.astype('<u2') | (np.rint(values*2047).astype('<u2')<<5)
    words = np.column_stack((ids,packed.view('<u4'))).astype('<u4')
    return base64.b64encode(words.tobytes()).decode('ascii')


def motion(joints, build):
    """Rest followed by the 36 walk samples. These matrices act in model cells."""
    rig = study.rig
    rig.J[:] = joints
    rig.hang = study.HANG[build]
    track = []
    for phase in [None] + list(np.arange(36)/36):
        rotations, pivots = wear.clear.posed(rig, joints, rig.PARENTS, phase)
        matrices = np.tile(np.eye(4),(len(joints),1,1))
        matrices[:,:3,:3] = rotations
        matrices[:,:3,3] = pivots - np.einsum('nij,nj->ni',rotations,joints)
        track.append(matrices.transpose(0,2,1))
    return base64.b64encode(np.asarray(track,dtype='<f4').tobytes()).decode('ascii')


def armature(joints, build):
    """Pack the native glTF joint nodes and clip data once per body."""
    study.rig.J[:] = joints
    study.rig.hang = study.HANG[build]
    blocks = []

    def store(values, kind, component, bounds=False):
        assert component == 5126
        raw = np.asarray(values, '<f4').tobytes()
        blocks.append(dict(type=kind, count=len(values), data=base64.b64encode(raw).decode('ascii'),
                           bounds=bounds))
        return len(blocks)-1

    nodes, skin, clips = glb_armature('B-'+build, store)
    return dict(nodes=nodes, skins=[skin], animations=clips, blocks=blocks)


def catalog():
    ratio = study.HEAD_SCALES['B']
    head = portraits.Head(ratio)
    preset = portraits.EXAMPLES['Botanist']
    pieces, weights, tracks, rigs = {}, {}, {}, {}

    def add(name, grids):
        full = np.zeros(SIZE,'B')
        full[head.box] = grids
        pieces[name] = encode(full)

    for jaw in ('oval','square','broad'):
        for expression in ('bright','steady','calm','wry'):
            for relief in ('button','bridge'):
                look = replace(preset, jaw=jaw, expression=expression, nose=relief)
                skull = head.skull(look)
                add(f'{jaw}/{expression}/{relief}',skull)
        add(f'freckles/{jaw}',np.where(head.spots(skull),5,0))
    for cut in {item.style for item in portraits.EXAMPLES.values()}:
        add(cut,head.hair(cut))
    for beard in ('full','trim'):
        add(beard,head.beard(beard))
    add('specs',head.frames(True))
    for build in ('man','woman'):
        f = build=='woman'
        body = study.sculpt_body(f,'B')
        ink, bones, _ = body
        n = len(preset.palette())
        pieces[build] = encode(np.where(ink>1,ink+n-1,ink))
        weights[build] = attachments(ink,bones,body[2])
        kit, mount = field.fit(dict(base=ink,bone=bones),ratio,f,goggles=False,with_bones=True)
        labels = np.where(kit>0,kit+n+3,0)
        pieces[build+'/kit'] = encode(labels)
        weights[build+'/kit'] = attachments(np.where(kit>0,labels,ink),np.where(kit>0,mount,bones),body[2])
        tracks[build] = motion(body[2],build)
        rigs[build] = armature(body[2],build)
    for cut in {item.style for item in portraits.EXAMPLES.values()} | {'bare'}:
        hair = np.zeros(SIZE,'B')
        hair[head.box] = head.hair(cut)
        band = field.headband(ratio,hair)
        pieces[f'goggles/{cut}'] = encode(np.where(band>0,band+n+3,0))
    styles = {name:dict(build=DEFAULTS[name],**asdict(item)) for name,item in portraits.EXAMPLES.items()}
    palette = ['000000']+preset.palette()+study.PALETTE[1:4]+list(field.COLOURS.values())
    return dict(size=SIZE, origin=study.LO.tolist(), pieces=pieces, palette=palette,
                tones=[portraits.complexion(i) for i in range(len(portraits.TONES))],
                colours=portraits.HAIR, styles=styles, weights=weights, tracks=tracks,
                seconds=study.rig.SEC, joints=len(study.rig.NAMES), rigs=rigs, pitch=study.rig.PITCH)


if __name__ == '__main__':
    page = Path(__file__).with_name('viewer.html').read_text()
    packed = json.dumps(catalog(), separators=(',',':'),sort_keys=True)
    assert page.count('/*PIECES*/') == page.count('/*DOWNLOAD*/') == 1
    page = page.replace('/*DOWNLOAD*/',Path(__file__).with_name('download.js').read_text())
    out = Path(sys.argv[1])
    out.parent.mkdir(parents=True,exist_ok=True)
    out.write_text(page.replace('/*PIECES*/',packed))
    print(out, out.stat().st_size,'bytes')
