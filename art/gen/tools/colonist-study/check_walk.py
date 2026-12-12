"""Inspect the *skinned* staged models at all the game samples, including the inside of the coat."""
import argparse
import base64
import json
from pathlib import Path

import numpy as np
from scipy.spatial import cKDTree

import wear


def compare_player(page, name, vertices, lattice, clips, unit, rigid_head):
    """The browser uses 11-bit weights. The installed rig format quantises to bytes."""
    poses = np.frombuffer(base64.b64decode(page['tracks'][name]),'<f4').reshape(-1,page['joints'],4,4)
    poses = poses.transpose(0,1,3,2).copy()
    poses[:,:,:3,3] *= unit
    assert np.allclose(poses[0], clips['rest'][0],atol=1e-6)
    assert np.allclose(poses[1:], clips['walk'],atol=1e-6)
    data = np.frombuffer(base64.b64decode(page['weights'][name+'/kit']),'<u4').reshape(-1,3)
    address = np.flatnonzero(~rigid_head)
    indices = np.searchsorted(data[:,0],lattice[address])
    assert np.array_equal(data[indices,0],lattice[address])
    packed = data[indices,1:].copy().view('<u2')
    weights = (packed>>5).astype('f')
    weights /= weights.sum(1,keepdims=True)
    preview = np.zeros((len(lattice),page['joints']),'f')
    preview[:,4] = 1
    preview[address] = 0
    np.add.at(preview,(address[:,None],packed&31),weights)
    np.add.at(preview,(np.arange(len(lattice))[:,None],vertices['j']),-vertices['w'].astype('f')/255)
    delta = np.max(abs(preview))
    print(name,'rest and walk match the preview. Largest weight difference',round(float(delta),5))
    assert delta < 2/255


def inspect(folder, build, page):
    doc, [(raw, triangles)], clips = wear.frig.read_rig(folder/'kit'/'B'/build)
    unit = doc['voxel_m']
    with np.load(folder/'base'/f'B-{build}.npz') as saved:
        choices = json.loads(saved['look'].item())
        _, bones, _ = wear.dressed(saved,'B',build,choices['style']=='sweep')
        lo = saved['lo']
    # Merge duplicate corners on different colours/normals, then select the
    # unit edges of the quads and leave the triangulation diagonals out.
    cell = np.rint(raw['p']/unit).astype(int)-lo
    lattice, first, ids = np.unique(np.ravel_multi_index(cell.T,np.array(bones.shape)+1),
                                    return_index=True,return_inverse=True)
    v = raw[first]
    assert np.array_equal(v['j'][ids],raw['j']) and np.array_equal(v['w'][ids],raw['w'])
    at = cell[first]
    y = at[:,1]+lo[1]
    a,b,c = ids[triangles].T
    u,t = np.r_[a,b,c], np.r_[b,c,a]
    edges = (u<t)&(np.abs(at[u]-at[t]).sum(1)==1)
    u,t = u[edges], t[edges]
    # Classify by neighbouring cells, not by weight. The front panels take
    # some thigh influence but still need to clear the trouser surface.
    kind = np.zeros(256,'B')
    kind[[5,11]],kind[[6,7,12,13]],kind[[8,9,10,14,15,16]],kind[17] = 1,2,4,8
    pad = np.pad(bones,1,constant_values=255)
    parts = np.zeros(len(v),'B')
    head = np.zeros(len(v),bool)
    for offset in np.ndindex(2,2,2):
        joint = pad[tuple((at+offset).T)]
        parts |= kind[joint]
        head |= joint==4
    if page:
        compare_player(page,build,v,lattice,clips,unit,head)
    assert not np.any((parts==12)&(y<100)), 'Hem welded to legs'
    assert not np.any((parts&2!=0)&(parts&12!=0)), 'Hands welded to clothes'
    arms = (parts&3)!=0
    fingers = (parts==2)&(y<125)
    body = (~arms)&(y<157)&(y>30)
    trousers = (parts==4)&(y<106)&(y>=28)
    panels = (parts==8)&(y<106)
    op = wear.frig.skin_map(v['p'],v['j'],v['w'],len(doc['bones']))
    finger_gap, leg_gap, peak = np.inf, np.inf, 0.
    for mat in np.concatenate((clips['rest'][:1],clips['walk'])):
        xyz = (op @ mat[:,:3,:].transpose(0,2,1).reshape(-1,3))/unit
        length = np.linalg.norm(xyz[u]-xyz[t],axis=1)
        peak = max(peak, length.max())
        finger_gap = min(finger_gap, cKDTree(xyz[body]).query(xyz[fingers])[0].min())
        leg_gap = min(leg_gap, cKDTree(xyz[trousers]).query(xyz[panels])[0].min())
    print(f"{build}  {len(u)} edges, rest + {len(clips['walk'])} samples, longest edge {peak:.2f} cells, "
          f"nearest vertices at hands {finger_gap:.2f}, at hem {leg_gap:.2f}",flush=True)
    assert np.isfinite([peak,finger_gap,leg_gap]).all()


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('out',type=Path)
    parser.add_argument('--page',type=Path,help='Also compare the default dressed fits with the offline viewer')
    opt = parser.parse_args()
    source = None
    if opt.page:
        encoded = opt.page.read_text().split('const kit = ',1)[1].split(';\n',1)[0]
        source = json.loads(encoded)
    for model in ('man','woman'):
        inspect(opt.out, model, source)
