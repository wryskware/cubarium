"""Validate a compact pair and optionally copy just the ten files Cubarium loads."""
import argparse
import json
from pathlib import Path
import shutil

import numpy as np

from models import BUILDS
from wear import frig, rig, write_fitting


def inspect_pair(run, build):
    folder = run / 'kit' / 'B' / build
    files = ['colonist-'+build+s for s in ('-surface.bin','-motion-0.bin','-motion-1.bin')]
    spec = json.loads((folder/'rig.json').read_text())
    assert [item['file'] for item in spec['meshes']+spec['clips']] == files
    doc, [(vertices, triangles)], clips = frig.read_rig(folder)
    assert [b['name'] for b in doc['bones']] == rig.NAMES
    assert doc['voxel_m']==1/256 and doc['per_world']==32
    assert np.allclose(np.ptp(vertices['p'][:,1]),1,atol=1/256)
    assert set(clips)=={'rest', 'walk'} and len(clips['walk'])==36
    assert all(c['fps']==60 and c['loop'] for c in doc['clips'])
    assert doc['clips'][1]['speed_mps']==1
    # The matched base export must have the same skeleton and motion as its clothing.
    names, parents, joints, _, motion, unit = frig.read_rigged_glb(run/'base'/f'B-{build}.glb')
    assert names==rig.NAMES and np.array_equal(parents,rig.PARENTS) and unit==doc['voxel_m']
    assert np.allclose(joints,[b['head'] for b in doc['bones']])
    for name in clips:
        assert np.allclose(clips[name], motion[name]['matrices'],atol=1e-6)
    skin = json.loads((folder/'skin.json').read_text())
    used = {c.tobytes().hex() for c in np.unique(vertices['c'][:,:3],axis=0)}
    keys = set(skin['drawn'])
    assert skin['format']=='SKIN1' and len(skin['tones'])==5 and keys
    assert keys <= used <= keys | set(skin['kept']['colours'])
    assert all(len(t['colours'])==len(keys) for t in skin['tones'])
    print(build,len(triangles),'triangles',len(keys),'skin keys, 5 tones, 1 m, rest and walk')
    return [folder/name for name in [*files,'skin.json','rig.json']]


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('run',type=Path)
    parser.add_argument('--dest',type=Path,help='Copy to this colonist rig folder after checking both bodies')
    parser.add_argument('--dress',action='store_true',help='Fit the saved base grids with the standard field kit first')
    args = parser.parse_args()
    if args.dress:
        for build in BUILDS:
            with np.load(args.run/'base'/f'B-{build}.npz',allow_pickle=False) as body:
                assert body['build'].item()==build and body['frame'].item()=='B'
                look = json.loads(body['look'].item())
                write_fitting(body,args.run/'kit','B',build,goggles=look['style']=='sweep')
    pair = {build: inspect_pair(args.run,build) for build in BUILDS}
    if args.dest:
        for build, paths in pair.items():
            folder = args.dest/build
            folder.mkdir(parents=True,exist_ok=True)
            for path in paths:
                dest = folder/path.name
                shutil.copyfile(path,dest)
                assert path.read_bytes() == dest.read_bytes()
            print('Wrote',folder)
