"""Workshop only. Sculpt in forward, up, left cells and export with the colonist GLB writer."""
import argparse
import sys
from pathlib import Path

import numpy as np
from scipy.interpolate import PchipInterpolator
from scipy import ndimage as ndi

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / 'colonist-body/lib'))
import rig
from build import write_glb

LO = np.array([-36, 0, -64])
PALETTE = ['c89a79','234052','437772','ffb65d','392737','fff2d6','703c3b','493144','754443','b86140','e5904c']


def section(x, y, z, rows, power=2):
    """Loft cross sections (height, forward, lateral, depth radius, width radius)."""
    table = np.array(rows)
    t = np.clip(y, table[0,0], table[-1,0])
    a, b, r, w = PchipInterpolator(table[:,0], table[:,1:], axis=0)(t).transpose(3,0,1,2)
    radial = ((abs(x-a)/r)**power + (abs(z-b)/w)**power)**(1/power)
    return np.maximum(
        (radial-1)*np.minimum(r,w), np.maximum(table[0,0]-y,y-table[-1,0])).astype('f')


def join(a,b,k):
    return np.minimum(a,b)-np.maximum(k-abs(a-b),0)**2/(4*k)


def sculpt(f, ratio, hair):
    # A common head socket. The compact build trades leg and trunk length for a larger head.
    scale = {'A': 1., 'B': 1.19, 'C': .86}[ratio]
    stretch = (256-46*scale)/210
    X,Y,Z = [v.astype('f')+.5 for v in np.ogrid[-36:40,0:256,-64:64]]
    y = Y/stretch
    y -= 4*np.clip((y-145)/45,0,1)
    z = abs(Z)
    x = X
    def loft(rows, p=2):
        return section(x,y,z,rows,p)

    # One continuous yoke, including the trapezius. Shoulder width falls away from the neck.
    trunk = loft([
        (111,0,0,6,10),(116,-1,0,12,20),(124,-2,0,16,27 if f else 25),
        (130,-2,0,16,27 if f else 25),(141,0,0,13,22 if f else 23),
        (149,1,0,12 if f else 14,20 if f else 23),(157,1,0,13 if f else 15,21 if f else 25),
        (167,2 if f else 1,0,17,24 if f else 28),(175,2 if f else 1,0,17,25 if f else 30),
        (182,0,0,14 if f else 16,26 if f else 31),(188,-1,0,13,27 if f else 32),
        (192,-1,0,11,26 if f else 31),(195,-1,0,10,24 if f else 29),
        (198,0,0,9,15 if f else 19),(202,1,0,8 if f else 10,8 if f else 10),
        (211,1,0,8 if f else 10,8 if f else 10),(218,1,0,7,7)],2.35)
    s = 27 if f else 33
    e = s+8
    w = e+4
    arm = loft([
        (87,3,w,2,1.8),(90,3,w,6,2.9),(96,3,w,8,3.7),(102,4,w,8,4),
        (110,4,w,5,3.6),(114,3,w,4.6,3.7),(121,2,w-.5,5,4.5),
        (134,-1,e+1,6.8,6.2),(141,-2,e,6,5.6),(146,-2,e,6,5.8),
        (158,-1,e-2,7.6,6.8),(169,-1,e-4,8,7.3),(177,-1,s+2,8.6,8),
        (185,-1,s+1,10,9),(190,-1,s,8.8,8),(194,-1,s-1,6,5),(196,-1,s-3,2,2)])
    if f:
        arm += .65
    thumb = loft([(95,10,w-3,1,1),(99,11,w-3,2,2),(105,9,w-2,2.5,2),(108,7,w-1,1,1)])
    arm = join(arm,thumb,1.6)
    # Calf mass peaks higher behind the shin. Soft knee, distinct ankle and heel.
    h = 14 if f else 13
    leg = loft([
        (5,-4,17,5,5),(12,-4,17,7,6),(18,-4,17,6,5.4),
        (24,-4,17,6.4,6),(42,-4,16,9.6,8.4),(48,-3,16,9.5,8.7),
        (58,0,15,8,7.3),(65,1,15,9,8.5),(72,1,15,9.6,9.2),
        (90,1,h+1,12,11),(106,0,h,14,12.6),(116,-2,h,16,13.4),
        (124,-2,h,15,12.5),(132,-1,h,10,9),(137,-1,h,4,4)])
    foot = section(z-17,x,y,[
        (-13,0,6,2,3),(-10,0,7,6,7),(-4,0,8,7,9),(4,0,6,7,7),
        (13,.5,4,8.4,5),(21,1,3.5,8,4),(25,0,3,6,3),(27,-1,3,1,1)],2.6)
    leg = join(leg,foot,3)
    body = join(join(trunk,arm,np.where(y>175,6.,1.)),leg,5)
    skin = body<=0
    ink = np.zeros(skin.shape,np.uint8)
    ink[skin] = 1
    shorts = (y>=101+.07*z)&(y<138)
    top = (y>=159)&(y<183+np.minimum(z*.54,9))
    cloth = (shorts & (arm>leg)) | (top & (arm>trunk))
    cloth |= (y>=138)&(y<159)&(arm>trunk)&(not f)
    ink[skin & cloth] = 2
    ink[skin & cloth & (((y>=134)&(y<138))|((y>=159)&(y<162)&f)|(y>181+.54*z))] = 3
    ink[skin & cloth & (x>0)&(z<3)&(y>134)&(y<138)] = 4
    bn = np.where(y>198,3,np.where(y>156,2,np.where(y>132,1,0)))
    side = np.where(Z<0,0,6)
    bn = np.where(leg<trunk,side+np.where(y<13,10,np.where(y<65,9,8)),bn)
    bn = np.where(arm<np.minimum(leg,trunk),side+np.where(y<113,7,np.where(y<145,6,5)),bn)
    # Sculpt and paint in head-local coordinates. Keep hair and facial details independently addressable.
    x = (X+1.5)/scale
    y = 256+(Y-256)/scale
    z = abs(Z)/scale
    skull = loft([(210,11,0,4,5),(213,8,0,9,10),(219,4,0,15,14),
                  (226,2,0,18,16),(234,1,0,19,16.5),(241,0,0,18,16),
                  (248,0,0,14,13),(252,0,0,9,8),(254,0,0,3,3)],2.5)
    ear = loft([(220,1,16,1,1),(224,2,16,3.5,2.6),(230,2,16,3,2.5),(232,2,16,1,1)])
    nose = loft([(222,18,0,2,2),(224,20,0,3,2.5),(231,18,0,2,1.3)])
    head = join(join(skull,ear,1),nose,1)<=0
    ink[head] = 1
    face = head & (x>12)
    features = np.zeros_like(ink)
    def mark(mask,c):
        features[face & mask] = c
    mark((z>4)&(z<11)&(y>=226)&(y<230),6)
    mark((z>=5)&(z<9)&(y>=226)&(y<231),5)
    mark((z>4)&(z<12)&(y>=229)&(y<231),5)
    mark((z>5)&(z<7)&(y>=228)&(y<229),6)
    mark((z>3)&(z<12)&(abs(y-234-.06*z)<1.15),5)
    mark((z<4)&(abs(y-217-.18*z)<.65),7)
    cap = loft([(214,-10,0,6,10),(224,-6,0,15,17),(238,0,0,21,18.5),
                (246,1,0,20,18),(252,1,0,15,14),(256,1,0,6,6)],2.45)
    fringe = 236 + .23*Z/scale + 2*np.sin(Z/scale*.32)
    cut = np.where(x<0,215-x*.2,np.where(x<9,224+1.25*x,fringe))
    locks = (cap<=0)&(y>cut)&~head
    if hair=='bun':
        locks |= ((x+20)**2+(y-242)**2+z*z<11**2)&~head
    if hair=='bare':
        locks[:] = False
    hairpiece = np.where(locks,np.where(y>248+.28*Z,9,8) if hair=='crop'
                         else np.where(y>247-.28*Z,11,10),0).astype('B')
    bn = np.where(head|locks,4,bn).astype('B')
    # Move pivots with the sculpt, preserving the game's bone names and hierarchy.
    joints = rig.J.copy()
    joints[:5] = [[0,123,0],[0,145,0],[0,172,0],[1,199,0],[3,211,0]]
    for sign,i in [(-1,5),(1,11)]:
        joints[i:i+6] = [[-1,186,sign*s],[-2,145,sign*e],[3,113,sign*w],
                         [-2,123,sign*h],[1,65,sign*15],[-4,13,sign*17]]
        joints[21+(sign>0)] = [4,104,sign*w]
    joints[:,1] += 4*np.clip((joints[:,1]-145)/45,0,1)
    joints[:,1] *= stretch
    return ink, features, hairpiece, bn, joints


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument('out',type=Path)
    parser.add_argument('build',choices=['man','woman'])
    parser.add_argument('ratio',choices=['A','B','C'])
    parser.add_argument('--hair',choices=['bare','crop','bun'],default='crop')
    parser.add_argument('--glb',action='store_true')
    args = parser.parse_args()
    args.out.mkdir(exist_ok=True,parents=True)
    name = args.out / (args.ratio+'-'+args.build+'-'+args.hair)
    base,face,hair,bones,joints = sculpt(args.build=='woman',args.ratio,args.hair)
    rig.J[:] = joints
    label = np.where(hair,hair,np.where(face,face,base))
    for grid in (base,label):
        n = ndi.label(grid>0)[1]
        assert n==1, (name,n)
    for i in (21,22):
        p = tuple(np.floor(rig.J[i]).astype(int)-LO)
        assert base[p] and bones[p]==7+(i-21)*6
    bones[label==0] = 255
    np.savez_compressed(name.with_suffix('.npz'),base=base,face=face,hair=hair,bone=bones,
                        lo=LO,joints=rig.J,names=rig.NAMES,palette=PALETTE)
    if args.glb:
        write_glb(name.with_suffix('.glb'),label,bones,LO,PALETTE,whole=bones==4)
    print(name, np.count_nonzero(label))


if __name__=='__main__':
    main()
