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


_BIND = rig.J.copy()
HEAD_SCALES = {'A': 1., 'B': 1.19, 'C': .86}
# Outward lean of the upper arm and forearm. Clear the moving coat at the hip.
HANG = {'man': (.245,.102), 'woman': (.345,.16)}


def arm_space(y, z, shoulder, inverse=False):
    """Open the bind pose by seven degrees. The rest and walk poses set the actual hang."""
    a = np.deg2rad(-7. if inverse else 7.)
    c, s = np.cos(a), np.sin(a)
    return (186+c*(y-186)+s*(z-shoulder), shoulder-s*(y-186)+c*(z-shoulder))


def sculpt_body(f, ratio):
    # A common head socket. The compact build trades leg and trunk length for a larger head.
    scale = HEAD_SCALES[ratio]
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
        (110,-3,0,7,10),(116,-3,0,14.5,21),(123,-3,0,17,27 if f else 25.5),
        (131,-2,0,16,26.5 if f else 25),(141,0,0,13.4,22 if f else 23),
        (149,1,0,12 if f else 14,20 if f else 23),(157,1,0,13 if f else 15,21 if f else 25),
        (164,1,0,15,23 if f else 27),(171,2 if f else 1,0,17,25 if f else 29),
        (176,1,0,16.5,25.5 if f else 30),
        (182,0,0,14 if f else 16,26 if f else 31),(188,-1,0,13,27 if f else 32),
        (192,-1,0,11.5,26 if f else 31),(195,-1,0,10.3,24.4 if f else 29.4),
        (198,0,0,9.5,16 if f else 20.5),(202,1,0,8 if f else 10,8 if f else 10),
        (211,1,0,8 if f else 10,8 if f else 10),(218,1,0,7,7)],2.35)
    # Ease the front into the sternum at the top of the rib cage. Keep the back smooth.
    crest = np.clip(1-((y-171)/13)**2-((z-10)/13)**2,0,1)
    if f:
        trunk -= (x>7)*crest**2*2.0
    s = 27 if f else 33
    e = s+8
    w = e+4
    # Work in the local arm frame so the elbow and wrist keep their lengths.
    ay, az = arm_space(y,z,s,inverse=True)
    def arm_loft(rows, p=2):
        return section(x,ay,az,rows,p)
    # The palm narrows through the wrist. Rotate the heel of the palm slightly in
    # toward the thigh and carry the arc into four staggered, relaxed fingertips.
    arm = arm_loft([
        (97,4,w,6,2.7),(100,4,w,7.9,3.7),(104,4,w,7.8,4.1),
        (110,3.8,w,5.7,4.05),(114,3,w,5.25,4.1),(121,2,w-.5,5.55,4.7),
        (133,-.6,e+1.6,6.96,6.32),(141,-1.8,e+.3,6.56,5.94),(146,-2,e,6.52,6),
        (158,-1,e-2,7.55,6.92),(169,-1,e-4,8.15,7.4),(177,-1,s+2,8.8,8.2),
        (185,-1,s+1,10,9),(190,-1,s,8.55,7.9),(193,-1,s-1,6,5.8),
        (194.6,-1,s-3,3.6,3)],2.18)
    if f:
        arm += .58*np.clip((ay-96)/19,.35,1)
    for knuckle, tip, width, curl in [(9.7,88.4,2.12,2.1),(5.85,86.8,2.13,2.8),
                                      (2,88.1,2.04,3.2),(-1.6,91.3,1.86,3.65)]:
        r = width - (.09 if f else 0)
        digit = arm_loft([(tip, knuckle-.42,w-curl,1.25,1.3),
                      (tip+1.65,knuckle-.34,w-.85*curl,r-.27,1.95),
                      (95.5,knuckle,w-.44*curl,r,2.42),
                      (100.7,knuckle,w,r+.36,3),
                      (103,knuckle,w,1.6,1.9)],2.35)
        arm = join(arm, digit, .77)
    thumb = arm_loft([(94.9,11.85,w-4.65,1.32,1.2),(97,12.12,w-4.4,2.04,1.92),
                  (101,11.75,w-3.84,2.3,2.27),(106,9.25,w-2.35,2.87,2.27),
                  (109,7.2,w-1.2,1.8,1.25)])
    arm = join(arm,thumb,1.6)
    # Calf mass peaks higher behind the shin. Soft knee, distinct ankle and heel.
    h = 14 if f else 13
    leg = loft([
        (5,-4,17,5,5),(12,-4,17,7,6),(18,-4,17,6,5.4),
        (25,-4,17,6.7,6),(41,-3.6,16,9.4,8.3),(48,-2.7,16,9.65,8.62),
        (58,-.35,15,8.55,7.8),(65,1,15,9.25,8.7),(72,1,15,9.8,9.25),
        (90,1,h+1,12.3,11.2),(106,-.2,h,14.35,12.85),(116,-2,h,16.1,13.4),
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
    # The top wraps over the shoulder. The outside edge curves into the armhole.
    inner = (181 if f else 182) + 11*np.clip((z/14)**1.8,0,1)
    outer = (20 if f else 23) + .045*np.maximum(0,195-y)**1.6
    straps = (z>=14)&(z<outer)
    top = (y>=(159 if f else 138))&((y<inner)|straps)&(z<outer)&(arm>trunk)
    cloth = (shorts & (arm>leg)) | top
    ink[skin & cloth] = 2
    hem = ((y>=134)&(y<138))|((y>=159)&(y<162)&f)
    edging = ((z<14)&(y>=inner-1.8)) | ((z<15.6)&(y>=191)) | ((z>outer-1.45)&(y>172))
    ink[skin & cloth & (hem | (top & edging))] = 3
    ink[skin & cloth & (x>0)&(z<3)&(y>134)&(y<138)] = 4
    bn = np.where(y>198,3,np.where(y>156,2,np.where(y>132,1,0)))
    side = np.where(Z<0,0,6)
    bn = np.where(leg<trunk,side+np.where(y<13,10,np.where(y<65,9,8)),bn)
    bn = np.where(arm<np.minimum(leg,trunk),side+np.where(ay<113,7,np.where(ay<145,6,5)),bn)
    # Move pivots with the sculpt, preserving the game's bone names and hierarchy.
    joints = _BIND.copy()
    joints[:5] = [[0,123,0],[0,145,0],[0,172,0],[1,199,0],[3,211,0]]
    for sign,i in [(-1,5),(1,11)]:
        joints[i:i+6] = [[-1,186,sign*s],[-2,145,sign*e],[3,113,sign*w],
                         [-2,123,sign*h],[1,65,sign*15],[-4,13,sign*17]]
        joints[21+(sign>0)] = [4,104,sign*w]
    # Hems follow the belt. Position pack, drone and slate at their new attachments.
    joints[17:21] = [[0,132,0],[-19,170,0],[-23,188,-19],[4,104,w]]
    for i in (6,7,12,13,20,21,22):
        new_y, new_z = arm_space(joints[i,1],abs(joints[i,2]),s)
        joints[i,1:3] = [new_y, np.sign(joints[i,2])*new_z]
    joints[:,1] += 4*np.clip((joints[:,1]-145)/45,0,1)
    joints[:,1] *= stretch
    return ink, np.where(skin,bn,255).astype('B'), joints


def sculpt(f, ratio, hair):
    ink, bn, joints = sculpt_body(f, ratio)
    scale = HEAD_SCALES[ratio]
    X,Y,Z = [v.astype('f')+.5 for v in np.ogrid[-36:40,0:256,-64:64]]
    def loft(rows, p=2):
        return section(x,y,z,rows,p)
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
