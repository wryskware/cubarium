"""Write a body as a skinned binary glTF: its surface quads (one primitive a colour), vertex weights, rest and walk."""
import json
import struct
from pathlib import Path
import numpy as np
from rig import J,NAMES,PARENTS,PITCH,SEC,pose
import voxkit

# The undergarments' colour (skin-palette.json).
CLOTH=json.loads((Path(__file__).resolve().parents[1]/'skin-palette.json').read_text())['underwear']

def quaternions(matrix):
    """All poses are proper rotations. Choose a common glTF quaternion hemisphere."""
    # Davenport's symmetric matrix is stable even for large elbow rotations.
    a,b,c=matrix
    k=np.array([[a[0]-b[1]-c[2],a[1]+b[0],a[2]+c[0],c[1]-b[2]],
                [a[1]+b[0],b[1]-a[0]-c[2],b[2]+c[1],a[2]-c[0]],
                [a[2]+c[0],b[2]+c[1],c[2]-a[0]-b[1],b[0]-a[1]],
                [c[1]-b[2],a[2]-c[0],b[0]-a[1],np.trace(matrix)]])
    v=np.linalg.eigh(k)[1][:,-1]
    return v if v[-1]>=0 else -v

def box_filter(a,r,axis):
    pads=[(0,0)]*3;pads[axis]=(r+1,r)
    cs=np.cumsum(np.pad(a,pads),axis=axis,dtype='f4')
    sl=[slice(None)]*3;sr=sl.copy();sl[axis]=slice(2*r+1,None);sr[axis]=slice(None,-2*r-1)
    return (cs[tuple(sl)]-cs[tuple(sr)])/(2*r+1)

def vertex_skin(bones,points,whole=None,*,refine=None,smooth_from=None):
    # Filter per-bone occupancy, then sample it at the shared corners of surface cells.
    # Every face meeting a corner receives exactly the same deformation.
    # `whole`: cells whose every corner is weighted wholly to the cell's own bone (the head and hair).
    # Removable rigid parts can cover cells in a separately fitted body. Sample the
    # uncovered body for the smooth weights and the visible parts for the rigid ones.
    source=bones if smooth_from is None else smooth_from
    weights=np.zeros((len(points),len(J)),'f4')
    for joint in np.unique(source[source!=255]):
        hits=np.where(source==joint)
        lo=np.maximum(0,[d.min()-10 for d in hits]);hi=np.minimum(source.shape,[d.max()+12 for d in hits])
        sel=np.all((points>=lo)&(points<=hi),axis=1)
        q=points[sel]-lo
        region=source[tuple(slice(a,b) for a,b in zip(lo,hi))]
        density=(region==joint).astype('f4')
        for r in (3,3,2):
            for axis in range(3):
                density=box_filter(density,r,axis)
        density=np.pad(density,1)
        w=np.zeros(len(q),'f4')
        for offset in np.ndindex(2,2,2):
            w+=density[tuple((q+offset).T)]
        weights[sel,joint]=w
    if refine is not None:
        # A fitted garment can constrain the filter to neighbouring parts of the same limb.
        refine(source,points,weights)
    if whole is not None:
        # A corner of any `whole` cell takes that cell's bone alone (the pieces are one bone's).
        bone_of=np.full(np.array(bones.shape)+1,255,'u1')
        for offset in np.ndindex(2,2,2):
            sl=tuple(slice(o,o+n) for o,n in zip(offset,bones.shape))
            sub=bone_of[sl]
            sub[whole]=bones[whole]
        corner=bone_of[tuple(points.T)]
        hit=corner!=255
        weights[hit]=0
        weights[np.flatnonzero(hit),corner[hit]]=1
    indices=np.argsort(-weights,axis=1,kind='stable')[:,:4]
    values=np.take_along_axis(weights,indices,axis=1)
    assert values[:,0].min()>0
    return indices.astype('u1'),values/values.sum(axis=1)[:,None]

def faces(material):
    occ=material!=0
    corners=[]; colors=[]; normal=[]
    for d in range(3):
        u,v=(d+1)%3,(d+2)%3
        for sign in (-1,1):
            n=np.roll(occ,-sign,axis=d)
            end=[slice(None)]*3;end[d]=-1 if sign==1 else 0
            n[tuple(end)]=False
            idx=np.argwhere(occ&~n)
            base=idx.copy();base[:,d]+=int(sign==1)
            delta=np.zeros((4,3),int);delta[1:3,u]=1;delta[2:4,v]=1
            if sign==1: delta=delta[[0,3,2,1]]  # GLB mirrors the transverse axis.
            corners.append((base[:,None,:]+delta).astype('i2'))
            colors.append(material[tuple(idx.T)])
            normal.append(np.full(len(idx),d*2+int(sign>0),dtype='u1'))
    return np.concatenate(corners),np.concatenate(colors),np.concatenate(normal)

def write_glb(path,label,b,lo,colours,whole=None,*,refine=None,smooth_from=None,selection=None):
    """`label`: each voxel's colour, 0 empty, else `colours[label - 1]` (sRGB hex). One primitive a colour, so no
    vertex is shared between colours (the game takes a voxel's colour from its own faces' vertices). `whole`: cells
    whose corners are weighted wholly to their own bone ([`vertex_skin`]). `refine` adjusts the raw corner weights."""
    quads,ink,face_normal=faces(label)
    # Encode a position by its lattice index, and share vertices on each coplanar surface.
    shape=np.array(label.shape)+1
    qi=np.ravel_multi_index(quads.transpose(2,0,1),shape)
    flat,inv=np.unique(qi,return_inverse=True)
    inv=inv.reshape(qi.shape)
    xyz=np.stack(np.unravel_index(flat,shape),axis=1)
    joint,wt=vertex_skin(b,xyz,whole,refine=refine,smooth_from=smooth_from)
    refl=np.diag([1,1,-1])
    allpos=((xyz+lo)@refl*PITCH).astype('<f4')
    normals=np.repeat(np.eye(3),2,axis=0)*np.tile([-1,1],3)[:,None]@refl
    binary=bytearray();views=[];access=[];mats=[];prims=[]
    def acc(data,w,ctype,target=None,bounds=False):
        while len(binary)%4:binary.append(0)
        arr=np.ascontiguousarray(data,dtype={5126:'<f4',5125:'<u4',5121:'u1'}[ctype])
        raw=arr.tobytes()
        view={'buffer':0,'byteOffset':len(binary),'byteLength':len(raw)}
        if target:view['target']=target
        views.append(view);binary.extend(raw)
        out={'bufferView':len(views)-1,'type':w,'count':len(arr),'componentType':ctype}
        if bounds:
            ar=arr.reshape(len(arr),-1)
            out.update(min=ar.min(0).tolist(),max=ar.max(0).tolist())
        access.append(out);return len(access)-1
    for ii in np.unique(ink):
        sel=ink==ii
        signed=inv[sel]*6+face_normal[sel,None]
        unique,index=np.unique(signed,return_inverse=True)
        vi,ni=unique//6,unique%6
        tri=index.reshape(-1,4)[:,[0,1,2,0,2,3]].ravel()
        attr={'POSITION':acc(allpos[vi],'VEC3',5126,34962,True),
              'NORMAL':acc(normals[ni],'VEC3',5126,34962),
              'COLOR_0':acc(np.tile(voxkit.srgb_linear(colours[ii-1]),(len(vi),1)),'VEC3',5126,34962),
              'JOINTS_0':acc(joint[vi],'VEC4',5121,34962),
              'WEIGHTS_0':acc(wt[vi],'VEC4',5126,34962)}
        mats.append({'name':'colour %d'%ii,'pbrMetallicRoughness':{'baseColorFactor':[1,1,1,1],'metallicFactor':0,'roughnessFactor':1},
                     'extras':{'label':int(ii),'srgb':colours[ii-1]}})
        prims.append({'attributes':attr,'indices':acc(tri,'SCALAR',5125,34963),'material':len(mats)-1})
    nodes,skin,anim=glb_armature(path.stem,acc)
    while len(binary)%4:binary.append(0)
    doc={'asset':{'version':'2.0','generator':'Cubarium colonist body tool'},'scene':0,'scenes':[{'nodes':[0,1]}],
         'meshes':[{'name':path.stem,'primitives':prims}],'nodes':nodes,'skins':[skin],
         'materials':mats,'buffers':[{'byteLength':len(binary)}],'bufferViews':views,'accessors':access,
         'extras':{'fineVoxelMetres':PITCH,'colours':len(colours)}}
    if selection is not None:doc['extras']['selection']=selection
    if anim:doc['animations']=anim
    jb=json.dumps(doc,separators=(',',':')).encode();jb+=b' '*(-len(jb)%4)
    path.write_bytes(struct.pack('<4sIII4s',b'glTF',2,28+len(jb)+len(binary),len(jb),b'JSON')+jb+
                     struct.pack('<I4s',len(binary),b'BIN\0')+binary)
    return len(quads)

def glb_armature(name,acc):
    """Shared joint hierarchy, inverse binds and clips for native and offline GLBs."""
    refl=np.diag([1,1,-1])
    jp=J@refl*PITCH
    ibm=np.tile(np.eye(4),(len(J),1,1));ibm[:,:3,3]=-jp
    skin={'joints':list(range(1,len(J)+1)),'skeleton':1,'inverseBindMatrices':acc(ibm.transpose(0,2,1),'MAT4',5126)}
    nodes=[{'name':name,'mesh':0,'skin':0}]
    rest,_,_=pose()
    for i,n in enumerate(NAMES):
        p=PARENTS[i]
        node={'name':n,'translation':(jp[i]-(jp[p] if p>=0 else 0)).tolist()}
        children=[j+1 for j,k in enumerate(PARENTS) if k==i]
        if children:node['children']=children
        if not np.allclose(rest[i],np.eye(3)):node['rotation']=quaternions(refl@rest[i]@refl).tolist()
        nodes.append(node)
    anim=[]
    for nm,phases,sec in [('rest',[None,None],1.),('walk',np.linspace(0,1,37),SEC)]:
        times=acc(np.linspace(0,sec,len(phases)),'SCALAR',5126,bounds=True)
        poses=[pose(t) for t in phases]
        channels=[];samplers=[]
        def channel(node,prop,values,typ):
            samplers.append({'input':times,'output':acc(values,typ,5126),'interpolation':'LINEAR'})
            channels.append({'sampler':len(samplers)-1,'target':{'node':node+1,'path':prop}})
        channel(0,'translation',[jp[0]+shift@refl*PITCH for _,shift,_ in poses],'VEC3')
        for s in ('R','L'):
            i=NAMES.index('leg.foot.'+s)
            channel(i,'translation',[jp[i]-jp[PARENTS[i]]+off[i]@refl*PITCH for _,_,off in poses],'VEC3')
        for i in range(17):
            values=[quaternions(refl@r[i]@refl) for r,_,_ in poses]
            channel(i,'rotation',values,'VEC4')
        anim.append({'name':nm,'channels':channels,'samplers':samplers,
                     'extras':{'loop':True,'speed_mps':1 if nm=='walk' else 0,'stride_m':SEC if nm=='walk' else 0}})
    return nodes,skin,anim
