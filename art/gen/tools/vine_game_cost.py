"""Count first-sight LODs from saved front cells and the three still cameras.

The optional CSV contains the Rust rule's per-front-cell cube and exposed-quad
counts (including spill-only cells). Geometry is shared between repeated laps.
"""
from pathlib import Path
import json
import math
import sys

import msgpack
import numpy as np
import zstandard


def enter(stream, name):
    for _ in range(stream.read_map_header()):
        if stream.unpack() == name:
            return
        stream.skip()
    raise KeyError(name)


def front_cells(save):
    offsets = dict(PosX=(1,0,0), NegX=(-1,0,0), Down=(0,-1,0), PosZ=(0,0,1), NegZ=(0,0,-1))
    dims = json.loads((save/'meta.json').read_text())['size']
    counts = {}
    path, = save.glob('flora-*.bin')
    with path.open('rb') as file:
        stream = msgpack.Unpacker(zstandard.ZstdDecompressor().stream_reader(file),raw=False)
        enter(stream,'flora')
        enter(stream,'cover')
        enter(stream,'faces')
        for _ in range(stream.read_array_header()):
            f=stream.unpack()['face']
            dx,dy,dz=offsets[f['dir']]
            p=((f['x']+dx)%dims[0],f['y']+dy,(f['z']+dz)%dims[2])
            counts[p]=counts.get(p,0)+1
    return counts, dims


def classify(camera, cells, dims, target, weights, cubes=None, quads=None):
    # CoreCamera::basis, perspective and reach; reference at 1080 rows as in FineConfig.
    yaw,pitch=np.radians([camera['yaw'],camera['pitch']])
    forward=np.array([np.sin(yaw)*np.cos(pitch),-np.sin(pitch),np.cos(yaw)*np.cos(pitch)])
    right=np.array([np.cos(yaw),0,-np.sin(yaw)])
    up=np.cross(forward,right)
    eye=np.array(camera['focus'])-camera['zoom']*forward
    th=math.tan(math.radians(camera['fov'])/2)
    full=(1.25+1.0)*max(dims[0],dims[2])
    center=cells+0.5
    # The existing fine pass first chooses its instance's level at its canonical
    # anchor before expanding laps. Behind-camera anchors receive px_per_voxel=0.
    depth=(center-eye)@forward
    anchor_lod=np.full(len(cells),3,dtype=int)
    ahead=depth>1e-6
    anchor_lod[ahead]=np.floor(np.clip(np.log2(target*2*th*depth[ahead]*8/1080),0,3)+0.5).astype(int)
    anchor_counts=np.bincount(anchor_lod,weights,minlength=4).astype(int)
    seen=np.zeros(len(cells),bool)
    resident=np.zeros((len(cells),4),bool)
    first=np.zeros(4,int)
    draws=np.zeros(4,int)
    existing_draws=np.zeros(4,int)
    existing_cubes=existing_quads=0
    existing_resident=np.zeros_like(resident)
    cube_count=quad_count=fine_quads=0
    # Bound laps by the same fully hazed ground distance the default app uses.
    ranges=[range(math.floor((eye[a]-full)/dims[a]),math.ceil((eye[a]+full)/dims[a])+1) for a in (0,2)]
    for ix in ranges[0]:
        for iz in ranges[1]:
            rel=center+[ix*dims[0],0,iz*dims[2]]-eye
            d=rel@forward
            visible=(d>=0.25)&(d<=camera['zoom']+1200)&(abs(rel@right)<=d*th*16/9)&(abs(rel@up)<=d*th)&(np.hypot(rel[:,0],rel[:,2])<full)
            if not visible.any():
                continue
            ids=np.flatnonzero(visible)
            # target = pixel width of one level cube. No previous LOD or cross-fade.
            ideal=np.log2(target*2*th*d[ids]*8/1080)
            lod=np.floor(np.clip(ideal,0,3)+0.5).astype(int)
            existing_lod=anchor_lod[ids]
            existing_draws+=np.bincount(existing_lod,weights[ids],minlength=4).astype(int)
            existing_resident[ids,existing_lod]=True
            draws+=np.bincount(lod,weights[ids],minlength=4).astype(int)
            if ix==0 and iz==0:
                first=np.bincount(lod,weights[ids],minlength=4).astype(int)
            if cubes is not None:
                existing_cubes+=int(cubes[ids,existing_lod].sum())
                existing_quads+=int(quads[ids,existing_lod].sum())
                cube_count+=int(cubes[ids,lod].sum())
                submitted=quads[ids,lod]
                quad_count+=int(submitted.sum())
                fine_quads+=int(submitted[lod<3].sum())
            seen[ids]=True
            resident[ids,lod]=True
    result=dict(canonical_all=anchor_counts.tolist(), existing_lap_lods=existing_draws.tolist(),first_lap=first.tolist(),copies=draws.tolist(),unique_faces=int(weights[seen].sum()))
    if cubes is not None:
        result.update(existing_drawn_cubes=existing_cubes,existing_drawn_quads=existing_quads,
                      existing_held_cubes=int(cubes[existing_resident].sum()),
                      existing_fine_bytes=int(8*(quads[:,:3]*existing_resident[:,:3]).sum()),
                      cubes=cube_count,quads=quad_count,drawn_fine_quads=fine_quads,held_cubes=int(cubes[resident].sum()),
                      held_quad_bytes=int(8*quads[resident].sum()),fine_quad_bytes=int(8*(quads[:,:3]*resident[:,:3]).sum()))
    return result


def main():
    save,cameras=map(Path,sys.argv[1:3])
    front,dims=front_cells(save)
    cubes=quads=None
    if len(sys.argv)>3:
        geometry=np.concatenate([np.loadtxt(p,delimiter=',',dtype=np.int64,ndmin=2) for p in sys.argv[3:]])
        cells=geometry[:,:3]
        cubes,quads=geometry[:,3::2],geometry[:,4::2]
        assert sum(front.values())==sum(front.get(tuple(p),0) for p in cells)
        assert len(set(map(tuple,cells)))==len(cells)
    else:
        cells=np.array(list(front))
    weights=np.array([front.get(tuple(p),0) for p in cells])
    report=dict(covered_faces=int(weights.sum()),front_cells=len(front))
    if cubes is not None:
        report.update(all_cubes=cubes.sum(axis=0).tolist(),all_quads=quads.sum(axis=0).tolist())
    for name,cam in json.loads(cameras.read_text()).items():
        report[name]={scale:classify(cam,cells,dims,target,weights,cubes,quads) for scale,target in [('normal',4),('fine',2)]}
    print(json.dumps(report,indent=2))


if __name__=='__main__':
    main()
