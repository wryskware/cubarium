"""The Veilhound candidate model, built from joints.

    python3 build.py                       # the delivered .glb files, their bone side files, work/* (125 mm / 16)
    VEILHOUND_PER_WORLD=8 python3 build.py   # the same animal at another voxel (into per-world-8/)

One rest skeleton, one set of cross-sections and rigid parts, and two angular poses.
Each joint carries its sockets, pads and skin stations forward through its parent matrix.
The continuous trunk joins the transported stations before voxelisation. Every voxel records its bone (the .bones.npz beside
each .glb, `voxkit.write_bones`).

Frame: x forward (the animal faces +x), y up, z to its right; metres; the ground is y = 0 and
x = 0 is the coarse Veilhound model's anchor (cells x -11..6).
Voxel: 125 mm / PER_WORLD. Every length below is metres; change a number and run again.
"""

import colorsys
import json
import math
import os
import sys

import numpy as np

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import voxkit as K  # noqa: E402

LABEL = "veilhound"
PER_WORLD = int(os.environ.get("VEILHOUND_PER_WORLD", "16"))
VOX = K.WORLD_M / PER_WORLD
MAIN_PER_WORLD = 16
OUT = HERE if PER_WORLD == MAIN_PER_WORLD else os.path.join(HERE, f"per-world-{PER_WORLD}")
WORK = os.path.join(OUT, "work")
REPO = "/home/wrysk/wryskware/cubarium"
THIN = 0.72 * VOX          # no round part is drawn thinner than this radius, so thin ends stay joined
BOX = ((-1.44, 0.0, -0.40), (0.96, 1.76, 0.40))

# --- colours -----------------------------------------------------------------------------------
# name, sRGB, glows. Body colours are the sampled table's (design/art-direction/
# species-colours-2026-09-24.md, Veilhound row).
MATERIALS = [
    ("main", "#7954BF", False),        # flank, front limbs
    ("dark", "#493578", False),        # back
    ("pale", "#B9A8E2", False),        # belly, throat, tail underside
    ("mark", "#34244F", False),        # rosettes
    ("limb", "#493372", False),        # lower mid and hind legs, their paws
    ("claw", "#DCD0F4", False),        # claws, as round 3's pictures draw them (pale)
    ("veil_lo", "#B7AAE1", False),     # undersides of the veil
    ("veil", "#D1C4EF", False),        # the hood (invented step between the table's two)
    ("veil_hi", "#EBDDFC", False),     # the lobes' tops
    ("eye", "#FD22FE", True),
    ("eye_lo", "#D70FE3", True),       # the eye's lower third
    ("eye_glint", "#FFD2FF", True),    # one glint (invented)
    ("muzzle", "#55C5FB", True),
    ("muzzle_lo", "#2C8FD2", False),   # the closed mouth's seam (invented)
    ("mouth", "#5A1E46", False),       # the funnel's lining (from the mouth picture)
    ("throat", "#E0609C", False),      # its deep end (from the mouth picture)
    ("tooth", "#F4EBD0", False),       # teeth (from the mouth picture)
    ("fur", "#B9A8E2", False),         # mane and beard: the belly's colour
    ("fur_hi", "#DCD2F6", False),      # every second lock, lighter (invented)
    ("dorsal", "#63459A", False),
    ("belly-light", "#D5C1F3", False),
    ("petal-shade", "#9981BD", False),
    ("eye-rim", "#B320BA", True),
    ("jaw-blue", "#368EC2", False),
    ("jaw-light", "#51B0DE", False),
]
MID = {m[0]: i + 1 for i, m in enumerate(MATERIALS)}
VIOLET_FAMILY = ("main", "dark", "mark", "limb", "dorsal")


def coat(hue_deg=0.0, sat=1.0, val=1.0):
    """The palette of one individual: the violet family turned `hue_deg` round the colour
    wheel, its saturation and brightness times `sat` and `val`."""
    out = []
    for name, hexcode, glows in MATERIALS:
        if name in VIOLET_FAMILY:
            r, g, b = (int(hexcode[i:i + 2], 16) / 255.0 for i in (1, 3, 5))
            h, s, v = colorsys.rgb_to_hsv(r, g, b)
            r, g, b = colorsys.hsv_to_rgb((h + hue_deg / 360.0) % 1.0, min(1.0, s * sat), min(1.0, v * val))
            hexcode = "#%02X%02X%02X" % tuple(round(c * 255) for c in (r, g, b))
        out.append((name, hexcode, glows))
    return out


# --- the skeleton (rest pose: standing on six) -------------------------------------------------
# The spine: joint, then the body's half-height and half-width there.
# Even entries are skin stations. The interleaved pivots let the neck unfold.
# Two equal-length links per interval were solved from the two traced centre lines.
SPINE = [
    ("root",    (-.48,.538), .151,.184), ("spine.1",(-.325,.533), .148,.144),
    ("spine.2", (-.17,.522), .162,.190), ("spine.3",(-.0738,.527),.152,.138),
    ("spine.4", (.025,.519), .181,.188), ("spine.5",(.1133,.5366),.184,.152),
    ("spine.6", (.200,.555), .197,.192), ("spine.7",(.307,.481),.209,.152),
    ("chest.1", (.378,.590), .213,.181), ("chest.2",(.4653,.5848),.182,.135),
    ("neck.1",  (.500,.655), .146,.140), ("neck.2",(.567,.6276),.124,.111),
    ("neck.3",  (.595,.699), .119,.107), ("neck.4",(.6498,.649),.106,.099),
    ("head",    (.655,.723), .099,.094)]
SKIN = SPINE[::2]
TAIL = [
    ("tail.1",(-.604,.506),.130), ("tail.2",(-.741,.520),.103),
    ("tail.3",(-.884,.536),.080), ("tail.4",(-1.037,.567),.045),
    ("tail.5",(-1.177,.576),.027), ("tail.6",(-1.295,.585),.015)]
TAIL_TIP = ((-1.326,.599),.005)
LIMBS = {
    "front":dict(parent="chest.1",joints=[(.409,.544,.117),(.304,.380,.148),(.350,.178,.152),(.392,.068,.158)],
                 radii=[.098,.067,.045,.057],paw=1.40,claw=1.15,sock=.213),
    "mid":dict(parent="spine.4",joints=[(-.010,.514,.108),(-.006,.373,.132),(-.129,.230,.141),(-.095,.054,.139)],
               radii=[.082,.073,.057,.045],paw=1.03,claw=.83,sock=.218),
    "hind":dict(parent="root",joints=[(-.415,.542,.105),(-.382,.397,.136),(-.551,.221,.131),(-.527,.053,.127)],
                radii=[.110,.100,.059,.044],paw=1.02,claw=.83,sock=.216)}
GIRDLES = {"front":("neck.1",(.248,.707)), "mid":("spine.2",(.112,.668)), "hind":("root",(-.485,.655))}
SEGMENTS = ("upper", "lower", "foot", "paw")
HEAD_UP = 0.1875          # the head rides this much higher than round 1 (the taller animal); its own shape is unchanged
LIPS = ("lip.up", "lip.R", "lip.down", "lip.L")   # the mouth ring's four bones, by quadrant
VEIL_ROOT = (0.740, 0.620 + HEAD_UP, 0.050)
PETAL_ROOT = (0.640, 0.535 + HEAD_UP, 0.100)


def skeleton(lobes=2):
    """(names, parents, joints): parents come before their children."""
    names, parents, joints = [], [], []

    def add(name, parent, joint):
        names.append(name)
        parents.append(-1 if parent is None else names.index(parent))
        joints.append(tuple(float(v) for v in joint))

    prev = None
    for name, (x, y), _, _ in SPINE:
        add(name, prev, (x, y, 0.0))
        prev = name
    for sz, side in ((1, "R"), (-1, "L")):
        add(f"veil.{side}", "head", (VEIL_ROOT[0], VEIL_ROOT[1], sz * VEIL_ROOT[2]))
        add(f"veil.petal.{side}", "head", (PETAL_ROOT[0], PETAL_ROOT[1], sz * PETAL_ROOT[2]))
    if lobes == 3:
        add("veil.crest", "head", (VEIL_ROOT[0], VEIL_ROOT[1] + 0.02, 0.0))
    for name in LIPS:
        add(name, "head", (MUZZLE_LIP[0], MUZZLE_LIP[1], 0.0))
    add("tail.base","root",(*SPINE[0][1],0.0))
    prev = "tail.base"
    for name, (x, y), _ in TAIL:
        add(name, prev, (x, y, 0.0))
        prev = name
    for limb, d in LIMBS.items():
        for sz, side in ((1, "R"), (-1, "L")):
            parent,pivot=GIRDLES[limb]
            prev=f"{limb}.girdle.{side}"
            add(prev,parent,(*pivot,sz*d["joints"][0][2]*.45))
            for seg, j in zip(SEGMENTS, d["joints"]):
                add(f"{limb}.{seg}.{side}", prev, (j[0], j[1], sz * j[2]))
                prev = f"{limb}.{seg}.{side}"
            if limb=="front":
                ankle=d["joints"][-1]; k=d["paw"]
                add(f"front.toes.{side}",prev,(ankle[0]+.080*k,.045*k,sz*ankle[2]))
    return names, parents, np.array(joints)


# --- poses: degrees about each bone's own joint, (about x, about y, about z) -------------------
# About z, positive lifts the front (nose up). A limb entry without a side turns both sides
# (mirrored). Bones not named stay as in the rest pose. `gape` (0..1) opens the mouth ring.
# The upright pose is written as headings: the direction each bone points (degrees above level, in
# the side view) once the animal has reared up. The joint angles are the differences between
# neighbours (minus the same differences at rest), so the pose is still nothing but joint angles;
# `work/stats.json` lists them.
UPRIGHT_SPINE = dict(zip([s[0] for s in SPINE[:-1]],
    (7.6,11.2,-1.0,6.0,16.0,32.0,53.0,59.0,78.0,90.0,89.0,96.0,65.0,70.0)))

def heading(a,b):
    return math.degrees(math.atan2(b[1]-a[1],b[0]-a[0]))

def pose_angles(reared):
    pose, turns = {}, {}
    turn = 0.
    for i,(name,p,_,_) in enumerate(SPINE[:-1]):
        target = UPRIGHT_SPINE[name]-heading(p,SPINE[i+1][1]) if reared else 0.
        if reared: pose[name]=(0,0,round(target-turn,4))
        turns[name]=target
        turn=target
    if reared: pose['head']=(0,0,round(-turn,4))
    # Solve the three fixed links to the traced toe fan. Sample tarsus headings,
    # then solve the remaining two-link triangle exactly. Ground wins over x reach.
    targets={
      'front':{'L':((.282,.334),(.312,.158),.298),'R':((.421,.316),(.478,.144),.468)},
      'mid':{'L':((-.054,.343),(-.128,.232),-.150),'R':((.064,.332),(.030,.201),.023)},
      'hind':{'L':((-.442,.368),(-.545,.222),-.570),'R':((-.586,.359),(-.756,.223),-.805)}}
    up_targets={
      'mid':{'L':((.112,.425),(.043,.248),.032),'R':((.257,.431),(.224,.242),.238)},
      'hind':{'L':((-.433,.402),(-.543,.23),-.505),'R':((-.591,.365),(-.729,.232),-.751)}}
    for limb,d in LIMBS.items():
        j=np.array(d['joints']);lengths=np.linalg.norm(np.diff(j[:,:2],axis=0),axis=1)
        rest=np.array([heading(a,b) for a,b in zip(j,j[1:])])
        for side in ('L','R'):
            parent,pivot=GIRDLES[limb]
            girdle=f'{limb}.girdle.{side}'
            swings=({'front':(37,14),'mid':(58,79),'hind':(0,-54)} if reared else
                    {'front':(2,10),'mid':(-7,10),'hind':(0,-50)})
            swing=swings[limb][side=='R']
            pose[girdle]=(0,0,swing)
            base=turns[parent]+swing
            tmp,parents,joints=skeleton()
            mats=solve(tmp,parents,joints,pose)
            shoulder=(mats[tmp.index(girdle)]@[*j[0],1])[:2]
            if reared and limb=='front':
                headings=np.array([-106.,-44.,-80.] if side=='L' else [-71.,-59.,-91.])
                toe=-57.
            else:
                elbow,wrist,anklex=(up_targets if reared else targets)[limb][side]
                ankle=np.array([anklex,j[-1,1]])
                dy=ankle[1]-shoulder[1]
                reach=np.sqrt(max(0.,(lengths.sum()-.0001)**2-dy**2))
                ankle[0]=np.clip(ankle[0],shoulder[0]-reach,shoulder[0]+reach)
                angles=np.deg2rad(np.linspace(-177,-3,1393))
                tarsus=ankle-lengths[2]*np.stack((np.cos(angles),np.sin(angles)),axis=1)
                delta=tarsus-shoulder
                dist=np.linalg.norm(delta,axis=1)
                feasible=(dist<lengths[0]+lengths[1])&(dist>abs(lengths[0]-lengths[1]))
                direct=np.arctan2(delta[:,1],delta[:,0])
                alpha=np.arccos(np.clip((lengths[0]**2+dist**2-lengths[1]**2)/(2*lengths[0]*dist),-1,1))
                best=None
                for angle in (direct-alpha,direct+alpha):
                    second=shoulder+lengths[0]*np.stack((np.cos(angle),np.sin(angle)),axis=1)
                    error=np.sum((second-elbow)**2,axis=1)+np.sum((tarsus-wrist)**2,axis=1)
                    error+=1e5*(~feasible)+1e3*np.maximum(0,dist-lengths[0]-lengths[1])
                    index=np.argmin(error)
                    if best is None or error[index]<best[0]:
                        best=(error[index],np.array([np.rad2deg(angle[index]),heading(second[index],tarsus[index]),np.rad2deg(angles[index])]))
                headings=best[1];toe=0.
            for seg,angle,r in zip(SEGMENTS,[*headings,toe],[*rest,0.]):
                target=angle-r
                pose[f'{limb}.{seg}.{side}']=(0,0,round((target-base+180)%360-180,4))
                base=target
    if reared:
        pose['front.toes.R']=pose['front.toes.L']=(0,0,-54)
        for name,angle in zip(['tail.base']+[t[0] for t in TAIL],[-41.89,35.61,-.60,4.02,-5.46,.29,20.83]):
            pose[name]=(0,0,angle)
        # Alert hood fans outward and settles closer to the cranium.
        for side,sign in [('R',1),('L',-1)]:
            pose['veil.'+side]=(0,sign*15,2)
            pose['veil.petal.'+side]=(0,sign*6,20)
    return pose

def rot(rx, ry, rz):
    a, b, c = (math.radians(v) for v in (rx, ry, rz))
    Rx = np.array([[1, 0, 0], [0, math.cos(a), -math.sin(a)], [0, math.sin(a), math.cos(a)]])
    Ry = np.array([[math.cos(b), 0, math.sin(b)], [0, 1, 0], [-math.sin(b), 0, math.cos(b)]])
    Rz = np.array([[math.cos(c), -math.sin(c), 0], [math.sin(c), math.cos(c), 0], [0, 0, 1]])
    return Rz @ Ry @ Rx


def solve(names, parents, joints, pose):
    """Each bone's 4 x 4 map from the rest pose to the pose."""
    M = []
    for i, name in enumerate(names):
        ang = pose.get(name)
        if ang is None and name[-2:] in (".R", ".L"):
            ang = pose.get(name[:-2])
            if ang is not None and name.endswith(".L"):
                ang = (-ang[0], -ang[1], ang[2])
        T = np.eye(4)
        if ang is not None:
            R = rot(*ang)
            T[:3, :3] = R
            T[:3, 3] = joints[i] - R @ joints[i]
        M.append(T if parents[i] < 0 else M[parents[i]] @ T)
    return np.array(M)


# --- the head's sizes --------------------------------------------------------------------------
SKULL_C, SKULL_R = (0.655, 0.540 + HEAD_UP, 0.0), (0.140, 0.118, 0.112)
EYE_C, EYE_R = (0.722, 0.542 + HEAD_UP, 0.071), 0.062
MUZZLE_BASE, MUZZLE_LIP = (0.735, 0.474 + HEAD_UP), (0.820, 0.461 + HEAD_UP)       # its axis, in the middle plane
MUZZLE_R = (0.066, 0.052)                                      # closed: radius at the base, at the lip
GAPE_R = 0.062            # the open mouth's radius at gape 1
THROAT_R, THROAT_BACK = 0.016, 0.050    # the funnel's deep end: its radius, how far behind the muzzle's base
TEETH = 55                # one golden-angle spiral, tooth 1 deepest
TOOTH_LEN = (0.005, 0.021, 1.4)   # length of the deepest tooth, growth to the rim, the growth's power
GOLDEN = math.pi * (3.0 - math.sqrt(5.0))
RIM_TURN = 1.0 - 13 / TEETH   # the outermost turn of the spiral: its last 13 teeth, the slicing ones

# Rest stations for the hood. Each row gives x, inner and outer half-span,
# and the inner and outer edge heights. The surface is cambered across its span.
HOOD = [
    (.229,.103,.109,.901,.903),(.260,.070,.131,.900,.893),
    (.325,.047,.143,.892,.900),(.425,.020,.142,.906,.911),
    (.536,.009,.145,.892,.873),(.628,.003,.141,.827,.845),
    (.712,.002,.132,.752,.819),(.777,.002,.102,.725,.793),
    (.818,.004,.057,.720,.761),(.831,.008,.017,.727,.735)]
CHEEK = [
    (.313,.159,.163,.831,.834),(.426,.117,.190,.804,.845),
    (.510,.083,.205,.774,.842),(.595,.059,.194,.751,.832),
    (.663,.065,.171,.709,.801),(.720,.060,.121,.719,.769),
    (.760,.067,.073,.755,.759)]
# Variant centre plate.
CREST = dict(front=(0.800,0.602,0),length=.47,rise=15.,splay=0.,
             high=.085,wide=.038,thick=.017,edge=[(.20,.730),(.56,.640),(.83,.600)])
FUR=dict(limb_rows=15,limb_len=(.063,.166),chin_len=(.063,.114),clear=.094)
# Trace coordinates are mapped into rest axial position/side height by the standing calibration.
# Rings on the shoulder and back, solid lesser spots at the rump and tail.
COAT_TRACE=[(284,228,12,6),(336,245,10,0),(393,221,19,9),(402,247,7,0),
            (440,249,12,6),(473,238,7,0),(481,211,16,8),(514,234,16,7),
            (563,190,22,10),(587,211,12,0),(605,224,9,0),(303,261,10,0),
            (267,249,10,0),(205,245,10,0),(147,243,8,0),(61,235,4,0)]
POSES={"standing":pose_angles(False),"upright":pose_angles(True)}

def lerp(a, b, t):
    return a + (b - a) * t


class Body:
    def __init__(self, pose="standing", mane=0.0, gape=0.0, lobes=2):
        self.pose_name, self.mane, self.gape, self.lobes = pose, float(mane), float(gape), lobes
        self.names, self.parents, self.joints = skeleton(lobes)
        self.bi = {n: i for i, n in enumerate(self.names)}
        self.M = solve(self.names, self.parents, self.joints, POSES[pose])
        self.Minv = np.linalg.inv(self.M)
        self.lo = np.floor(np.array(BOX[0]) / VOX).astype(int)
        self.dims = np.ceil(np.array(BOX[1]) / VOX).astype(int) - self.lo
        self.g = np.zeros(self.dims, np.uint8)
        self.b = np.full(self.dims, 255, np.uint8)
        self.build()

    # --- the grid --------------------------------------------------------------------------
    def region(self, bone, lo, hi):
        """The cells that the rest box lo..hi of `bone` can reach in this pose: their slices and
        each cell centre's REST coordinates (so every part is tested where it was modelled)."""
        lo, hi = np.asarray(lo, float), np.asarray(hi, float)
        cs = np.array([[x, y, z, 1.0] for x in (lo[0], hi[0]) for y in (lo[1], hi[1]) for z in (lo[2], hi[2])])
        w = (cs @ self.M[bone].T)[:, :3]
        a = np.maximum(np.floor(w.min(0) / VOX).astype(int) - 1 - self.lo, 0)
        b = np.minimum(np.ceil(w.max(0) / VOX).astype(int) + 1 - self.lo, self.dims)
        if (b <= a).any():
            return None
        sl = tuple(slice(int(a[k]), int(b[k])) for k in range(3))
        ax = [((np.arange(a[k], b[k]) + self.lo[k] + 0.5) * VOX).astype(np.float32) for k in range(3)]
        X, Y, Z = ax[0][:, None, None], ax[1][None, :, None], ax[2][None, None, :]
        Mi = self.Minv[bone].astype(np.float32)
        out = [Mi[k, 0] * X + Mi[k, 1] * Y + Mi[k, 2] * Z + Mi[k, 3] for k in range(3)]
        return sl, out[0], out[1], out[2]

    def put(self, sl, mask, mat, bone):
        g, b = self.g[sl], self.b[sl]
        g[mask] = mat[mask] if isinstance(mat, np.ndarray) else mat
        b[mask] = bone[mask] if isinstance(bone, np.ndarray) else bone

    # --- shapes, in rest coordinates ---------------------------------------------------------
    @staticmethod
    def tube(x, y, z, a, b, ra, rb, thin=False):
        """A round tube from a to b, radius ra to rb: (inside, share along it)."""
        a, b = np.asarray(a, np.float32), np.asarray(b, np.float32)
        ab = b - a
        dx, dy, dz = x - a[0], y - a[1], z - a[2]
        t = np.clip((dx * ab[0] + dy * ab[1] + dz * ab[2]) / float(ab @ ab), 0.0, 1.0)
        r = ra + (rb - ra) * t
        if thin:
            r = np.maximum(r, THIN)
        return (dx - t * ab[0]) ** 2 + (dy - t * ab[1]) ** 2 + (dz - t * ab[2]) ** 2 <= r * r, t

    @staticmethod
    def ball(x, y, z, c, r, axes=None):
        dx, dy, dz = x - c[0], y - c[1], z - c[2]
        if axes is None:
            return (dx / r[0]) ** 2 + (dy / r[1]) ** 2 + (dz / r[2]) ** 2 <= 1.0
        s = 0.0
        for k in range(3):
            s = s + ((axes[k][0] * dx + axes[k][1] * dy + axes[k][2] * dz) / r[k]) ** 2
        return s <= 1.0

    def skin(self):
        """Loft circular sections normal to the articulated centreline. The radii,
        material coordinates and station owners are shared by the two poses."""
        stations=[('tail.6',*TAIL_TIP[0],TAIL_TIP[1],TAIL_TIP[1]*.85)]
        for name,(x,y),r in reversed(TAIL):
            stations.append((name,x,y,r,r*.88))
        stations.extend((name,x,y,ry,rz) for name,(x,y),ry,rz in SKIN)
        names=[p[0] for p in stations]
        rest=np.array([p[1:] for p in stations])
        points=np.array([(self.M[self.bi[n]]@[x,y,0,1])[:2] for n,x,y,_,_ in stations])
        # Cubic centreline interpolation prevents a notch at the neck/shoulder.
        slopes=np.gradient(points,rest[:,0],axis=0)
        score=np.full(self.dims,2.,np.float32)
        for k in range(len(stations)-1):
            ds=rest[k+1,0]-rest[k,0]
            t=np.linspace(0,1,max(3,round(ds/.029))+1)[:,None]
            curve=(2*t**3-3*t**2+1)*points[k]+(t**3-2*t**2+t)*ds*slopes[k]+(-2*t**3+3*t**2)*points[k+1]+(t**3-t**2)*ds*slopes[k+1]
            deriv=(6*t*t-6*t)*points[k]+(3*t*t-4*t+1)*ds*slopes[k]+(-6*t*t+6*t)*points[k+1]+(3*t*t-2*t)*ds*slopes[k+1]
            deriv/=np.linalg.norm(deriv,axis=1)[:,None]
            for j,(a,b) in enumerate(zip(curve,curve[1:])):
                f1=float(t[j,0]); f2=float(t[j+1,0])
                p,q=lerp(rest[k],rest[k+1],f1),lerp(rest[k],rest[k+1],f2)
                rr=max(p[2],q[2])+VOX
                zz=max(p[3],q[3])+VOX
                low=np.floor((np.r_[np.minimum(a,b)-rr,-zz])/VOX).astype(int)-self.lo
                high=np.ceil((np.r_[np.maximum(a,b)+rr,zz])/VOX).astype(int)-self.lo
                low=np.maximum(low,0);high=np.minimum(high,self.dims)
                sl=tuple(slice(u,v) for u,v in zip(low,high))
                x,y,z=np.ogrid[sl]; x=(x+self.lo[0]+.5)*VOX;y=(y+self.lo[1]+.5)*VOX;z=(z+self.lo[2]+.5)*VOX
                delta=b-a; tangent=K.unit(delta);dx=x-a[0];dy=y-a[1]
                d0=dx*deriv[j,0]+dy*deriv[j,1]
                d1=(x-b[0])*deriv[j+1,0]+(y-b[1])*deriv[j+1,1]
                section=(d0>=0)&(d1<=0)
                u=np.clip(d0/np.maximum(d0-d1,1e-7),0,1)
                offx=dx-u*delta[0];offy=dy-u*delta[1]
                ry=lerp(p[2],q[2],u);rz=lerp(p[3],q[3],u)
                norm=(offx**2+offy**2)/ry**2+(z/rz)**2
                hit=section&(norm<=1)&(norm<score[sl])
                if not hit.any():continue
                xx=lerp(p[0],q[0],u); yy=lerp(p[1],q[1],u)
                h=(-offx*tangent[1]+offy*tangent[0])/ry
                # Axial texture includes the rounded joint caps in its parameter.
                xx=xx+offx*tangent[0]+offy*tangent[1]
                phase=.045*np.sin(19*xx)+.035*np.sin(32*xx+.7)
                back=np.interp(xx,[-1.33,-.80,-.55,-.36,-.10,.12,.34,.55],[.15,.29,.46,.68,.56,.59,.67,.73])
                belly=np.interp(xx,[-1.33,-.76,-.48,-.29,-.21,-.05,.08,.18,.26,.47,.64],[-.11,-.08,-.27,-.39,-.22,-.37,-.45,-.27,-.19,-.37,-.20])
                mat=np.where(h>back+phase,np.where(h>.85+phase,MID['dark'],MID['dorsal']),
                    np.where(h<belly+phase,np.where(h<-.73,MID['pale'],MID['belly-light']),MID['main']))
                for px,py,ro,ri in COAT_TRACE:
                    cx=.87+(px-799)/362.
                    if cx<min(p[0],q[0])-rr-ro/362 or cx>max(p[0],q[0])+rr+ro/362:continue
                    cy=(454-py)/362.
                    # Place the spot on each flank by distance around the ellipse.
                    # Projecting its side height across z would carry ink over the spine.
                    xs=rest[:,0]
                    spot_y=np.interp(cx,xs,rest[:,1]);spot_r=np.interp(cx,xs,rest[:,2])
                    target_angle=np.arccos(np.clip((cy-spot_y)/spot_r,-.86,.87))
                    theta=np.arctan2(np.abs(z)/rz,h)
                    X=(xx-cx)*362;Y=(target_angle-theta)*ry*310
                    d=((X-.44*Y)/ro)**2+(Y/(.72*ro))**2
                    mat=np.where((d<=1)&(d>(ri/ro)**2 if ri else True),MID['mark'],mat)
                owner='tail.base' if k==6 else (names[k+1] if k<6 else names[k])
                if k>=7 and (f1+f2)/2>.50:
                    owner=SPINE[[s[0] for s in SPINE].index(names[k])+1][0]
                self.put(sl,hit,np.broadcast_to(mat,hit.shape),self.bi[owner])
                np.copyto(score[sl],norm,where=hit)

    def round(self, bone, a, b, ra, rb, mat, thin=False, sock=None, only_empty=False):
        """A round tube tied to `bone`; below rest height `sock` it takes the dark limb colour."""
        a, b = np.asarray(a, float), np.asarray(b, float)
        pad = max(ra, rb, THIN) + 2 * VOX
        reg = self.region(bone, np.minimum(a, b) - pad, np.maximum(a, b) + pad)
        if reg is None:
            return None
        sl, x, y, z = reg
        mask, t = self.tube(x, y, z, a, b, ra, rb, thin)
        if only_empty:
            mask = mask & (self.g[sl] == 0)
        m = MID[mat] if isinstance(mat, str) else mat
        if sock is not None:
            m = np.broadcast_to(np.where(y < sock, MID["limb"], m).astype(np.uint8), mask.shape)
        self.put(sl, mask, m, bone)
        return sl, x, y, z, mask

    def blob(self, bone, c, r, mat, axes=None):
        c, r = np.asarray(c, float), np.asarray(r, float)
        pad = float(max(r)) + 2 * VOX
        reg = self.region(bone, c - pad, c + pad)
        if reg is None:
            return None
        sl, x, y, z = reg
        mask = self.ball(x, y, z, c, np.maximum(r, THIN), axes)
        self.put(sl, mask, MID[mat] if isinstance(mat, str) else mat, bone)
        return sl, x, y, z, mask

    # --- the animal --------------------------------------------------------------------------
    def build(self):
        self.skin()
        self.limbs()
        self.head()
        if self.mane > 0:
            self.fur()
        self.finish()

    def limbs(self):
        for limb, d in LIMBS.items():
            J, R = d["joints"], d["radii"]
            body_mat = "main"
            for sz, side in ((1, "R"), (-1, "L")):
                j = [np.array((p[0], p[1], sz * p[2])) for p in J]
                bones = [self.bi[f"{limb}.{seg}.{side}"] for seg in SEGMENTS]
                socket=self.bi[f'{limb}.girdle.{side}']
                self.blob(socket,j[0],(R[0]*.92,R[0]*1.06,R[0]*.68),'main')
                for k in range(3):
                    a,b=j[k:k+2]
                    # Explicit muscle belly, tendon and joint widths from the side trace.
                    bulge={'front':(.010,.004,.001),'mid':(.012,.007,.002),'hind':(.021,.013,.001)}[limb][k]
                    for t0,t1 in ((0,.35),(.35,.67),(.67,1)):
                        c,e=lerp(a,b,t0),lerp(a,b,t1)
                        rad=lambda t: lerp(R[k],R[k+1],t)+bulge*math.sin(math.pi*t)
                        r0,r1=rad(t0),rad(t1)
                        pad=max(r0,r1)+VOX
                        sl,x,y,z=self.region(bones[k],np.minimum(c,e)-pad,np.maximum(c,e)+pad)
                        slim=.72 if limb=='front' else .81
                        mask,_=self.tube(x,y,z/slim,c/[1,1,slim],e/[1,1,slim],r0,r1)
                        tone=np.full(mask.shape,MID['main'],np.uint8)
                        if d['sock']:
                            edge=d['sock']+.012*np.cos((x-j[2][0])*27)-.012*((z-sz*j[2][2])/.10)**2
                            tone=np.where(y<edge,MID['limb'],tone)
                        if k==0:
                            dots={'front':[(.368,.593,.022),(.339,.612,.030)],'mid':[(-.054,.544,.018)],'hind':[(-.416,.582,.028),(-.501,.532,.025)]}
                            for cx,cy,rr in dots[limb]:
                                tone=np.where(((x-cx-.40*(y-cy))/rr)**2+((y-cy)/(.65*rr))**2<1,MID['mark'],tone)
                        self.put(sl,mask,tone,bones[k])
                        if k==0 and t0==0:
                            proximal=mask & (y>j[0][1]+.025)
                            self.put(sl,proximal,tone,socket)
                self.paw(bones[3], j[3], sz, d["paw"], d["claw"], "limb" if d["sock"] else "main")

    def paw(self, bone, j, sz, s, cs, mat):
        """A big paw ahead of its joint: a pad, four toes fanned forward, a curved claw on each."""
        c = np.array((j[0] + 0.040 * s, 0.047 * s, j[2]))
        self.blob(bone, c, (0.064 * s, 0.047 * s, 0.058 * s), mat)
        digits=self.bi.get(self.names[bone].replace("front.paw.","front.toes."),bone)
        for deg in (-40,-14,14,40):
            a=math.radians(deg);d=np.array((math.cos(a),0,math.sin(a)));side=np.array((-d[2],0,d[0]))
            t=c+.051*s*d; t[1]=.036*s
            self.blob(digits,t,(.046*s,.038*s,.031*s),mat,axes=[d,(0,1,0),side])
            k=s*cs
            p0=t+.027*s*d+np.array((0,.009*s,0))
            p1=p0+.020*k*d+np.array((0,-.006*k,0))
            p2=p1+.004*k*d+np.array((0,-.018*k,0))
            p3=p2-.013*k*d+np.array((0,-.010*k,0))
            p3[1]=max(p3[1],THIN)
            for start,end,r0,r1 in ((p0,p1,.015,.015),(p1,p2,.015,.010),(p2,p3,.010,.003)):
                self.round(digits,start,end,r0*k,r1*k,'claw',thin=True)

    def head(self):
        bi = self.bi
        hb = bi["head"]
        c, r = np.array(SKULL_C), np.array(SKULL_R)
        sl, x, y, z = self.region(hb, c - r - VOX, c + r + VOX)
        mask = self.ball(x, y, z, c, r)
        # The cheek narrows under the eye into the round muzzle.
        mask &= ((y>.618+.62*np.abs(z)) | ((x>.677)&(np.abs(z)<.084)))
        hood = (y - c[1]) > -0.050 - 0.55 * (x - c[0])
        mat = np.where(hood, MID["veil"], np.where(y < 0.450 + HEAD_UP, MID["pale"], MID["main"])).astype(np.uint8)
        self.put(sl, mask, np.broadcast_to(mat, mask.shape), hb)
        # the veil: a hood of two broad thin plates over the skull that sweep back past the neck, a
        # narrow gap down the middle, and a smaller petal under each
        three = self.lobes == 3
        for sz, side in ((1, "R"), (-1, "L")):
            self.plate(bi[f"veil.{side}"],sz,HOOD,three)
            self.plate(bi[f"veil.petal.{side}"],sz,CHEEK,three)
        if three:
            self.veil_lobe(bi["veil.crest"], 0, CREST)
        # Pale cheek and socket are visible below the swept rim in the portrait.
        # The pads lie lateral to the mouth funnel.
        for side in (-1,1):
            c=np.array((.650,.752,side*.076));r=np.array((.144,.076,.063))
            sl,x,y,z=self.region(hb,c-r-VOX,c+r+VOX)
            lens=((x-EYE_C[0])/.074)**2+((y-EYE_C[1])/.069)**2
            cheek=self.ball(x,y,z,c,r)&(side*z>.088)&(lens>1.0)
            tone=np.where(y>c[1]+.045,MID['veil'],MID['veil_lo'])
            self.put(sl,cheek,np.broadcast_to(tone,cheek.shape),hb)
        self.muzzle()
        # the eyes last, so nothing lies over them: one large round eye each side
        for sz in (1, -1):
            e = np.array((EYE_C[0], EYE_C[1], sz * EYE_C[2]))
            sl, x, y, z, mask = self.blob(hb, e, (EYE_R,) * 3, "eye")
            self.put(sl, mask & (y < e[1] - 0.66 * EYE_R), MID["eye_lo"], hb)
            rim=mask & (((x-e[0])/.062)**2+((y-e[1])/.062)**2>.87) & (sz*(z-e[2])>.008)
            self.put(sl,rim,MID['eye-rim'],hb)
            g = e + np.array((0.022, 0.024, sz * 0.040))
            self.put(sl, mask & ((x - g[0]) ** 2 + (y - g[1]) ** 2 + (z - g[2]) ** 2 <= max(0.016, 1.05 * VOX) ** 2), MID["eye_glint"], hb)

    def plate(self,bone,side,table,three):
        rows=np.array(table);xs=rows[:,0]
        sl,x,y,z=self.region(bone,(xs[0]-.01,.68,-.26),(xs[-1]+.01,1.02,.26))
        inner,outer,low,high=(np.interp(x,xs,col) for col in rows[:,1:].T)
        span=(side*z-(.023 if three else 0)-inner)/np.maximum(outer-inner,.001)
        t=np.clip(span,0,1)
        dome=np.sqrt(np.maximum(0.,4*t*(1-t)))
        center=low+(high-low)*t+.018*dome
        depth=(.006+(.024 if table is HOOD else .022)*dome)*np.clip((outer-inner)/.055,.22,1)
        mask=(x>=xs[0])&(x<=xs[-1])&(span>=0)&(span<=1)&(np.abs(y-center)<depth)
        mat=np.where(y<center-.001,MID['petal-shade'] if table is CHEEK else MID['veil_lo'],np.where(t>.82,MID['veil'],MID['veil_hi']))
        # The lavender brush-shaped flank of each plate separates its overlap
        # from the lighter crown at the oblique camera.
        streak=(t>.61+.27*np.clip((x-.32)/.29,0,1))&(x<.61)&(y>=center-.002)
        mat=np.where(streak,MID['petal-shade'],mat)
        # In the upright pose the two plates cross the midline. At their overlap
        # the plate rooted on this side owns the voxel on both sides equally.
        other = 'L' if side > 0 else 'R'
        opposite = [self.bi['veil.' + other], self.bi['veil.petal.' + other]]
        mid = (np.arange(sl[2].start, sl[2].stop) + self.lo[2] + .5) * VOX
        mask &= (side * mid > 0) | ~np.isin(self.b[sl], opposite)
        self.put(sl,mask,mat,bone)

    def veil_lobe(self, bone, sz, v):
        """One plate of the hood: the upper, outer part of a long egg-shaped shell (`thick` deep)
        whose front end sits over the brow and whose tip is `length` behind it, `rise` degrees
        higher and `splay` degrees out. It is kept above the rim line `edge` (x, y: over the eye,
        down the cheek behind it, then up to the tip) and outside the middle gap. Over the skull
        the space under the shell is filled, so the hood lies on the head."""
        a = 0.5 * v["length"]
        p, s = math.radians(v["rise"]), math.radians(v["splay"])
        d = K.unit((math.cos(p) * math.cos(s), -math.sin(p), -sz * math.sin(s) * math.cos(p)))    # from the tip toward the brow
        ew = K.unit(np.cross(d, (0.0, 1.0, 0.0)))
        ev = np.cross(ew, d)
        F = np.array((v["front"][0], v["front"][1] + HEAD_UP, sz * v["front"][2]))
        C = F - a * d
        sl, x, y, z = self.region(bone, C - a - VOX, C + a + VOX)
        rx, ry, rz = x - C[0], y - C[1], z - C[2]
        u = rx * d[0] + ry * d[1] + rz * d[2]
        hv = rx * ev[0] + ry * ev[1] + rz * ev[2]
        hw = rx * ew[0] + ry * ew[1] + rz * ew[2]
        k = np.clip(1.0 - (u / a) ** 2, 1e-6, 1.0) ** np.where(u < 0, 0.85, 0.5)     # round over the brow, drawn out to a point behind
        g = np.sqrt((hv / v["high"]) ** 2 + (hw / v["wide"]) ** 2) / k
        inside = (np.abs(u) < a) & (g <= 1.0)
        depth = (1.0 - g) * min(v["high"], v["wide"]) * k
        thick = max(v["thick"], 2.1 * VOX)
        ex, ey = zip(*v["edge"])
        keep = inside & (y >= np.interp(x, ex, np.array(ey) + HEAD_UP))
        if sz:
            keep = keep & (sz * z >= v["gap"] + v["gap_opens"] * np.maximum(0.0, SKULL_C[0] - SKULL_R[0] - x))
        mat = np.where(depth > 0.55 * thick, MID["veil_lo"], MID["veil_hi"]).astype(np.uint8)
        self.put(sl, keep & (depth <= thick), np.broadcast_to(mat, keep.shape), bone)
        near = self.ball(x, y, z, SKULL_C, 1.45 * np.array(SKULL_R))
        self.put(sl, keep & near & (self.g[sl] == 0), MID["veil_lo"], bone)

    def muzzle(self):
        """The short cyan muzzle and its round mouth. Closed (gape 0) it is a soft rounded
        snout with a small seam. Open, the lip ring's four bones move straight out from the
        mouth's middle by GAPE_R * gape and the muzzle's skin stretches after them into a
        trumpet; inside is a funnel whose teeth sit on one golden-angle spiral."""
        bi = self.bi
        hb = bi["head"]
        B, Lp = np.array((*MUZZLE_BASE, 0.0)), np.array((*MUZZLE_LIP, 0.0))
        ax = Lp - B
        L = float(np.linalg.norm(ax))
        ax = ax / L
        e1 = np.array((-ax[1], ax[0], 0.0))      # up, across the axis
        e2 = np.array((0.0, 0.0, 1.0))
        a = GAPE_R * self.gape
        reach = max(MUZZLE_R[0], a + 0.05 + 2 * VOX) + 2 * VOX
        sl, x, y, z = self.region(hb, [B[0] - THROAT_BACK - 0.03, B[1] - reach, -reach], [Lp[0] + 0.06, B[1] + reach, reach])
        dx, dy = x - B[0], y - B[1]
        u = dx * ax[0] + dy * ax[1]                         # along the muzzle from its base
        h, w = dx * e1[0] + dy * e1[1], z + 0.0 * u
        rho = np.sqrt(h * h + w * w)
        ang = np.arctan2(w, h)                              # 0 up, + toward the right side
        quad = (np.floor((ang + math.pi / 4) / (math.pi / 2)).astype(int) % 4)
        lip_bone = np.array([bi[n] for n in LIPS], np.uint8)[quad]
        bone = np.where(u > 0.5 * L, lip_bone, np.uint8(hb)).astype(np.uint8)
        bone = np.broadcast_to(bone, rho.shape)
        if self.gape <= 0:
            t = np.clip(u / L, 0.0, 1.0)
            r = lerp(MUZZLE_R[0], MUZZLE_R[1], t)
            du = u - t * L
            mask = du * du + rho * rho <= r * r
            self.put(sl, mask, MID["muzzle"], bone)
            tip = L + MUZZLE_R[1]
            # the closed mouth: a short seam on the snout's front, drawn on its frontmost cells
            # (the head is level in every pose here, so "in front" is the grid's +x)
            front = mask.copy()
            front[:-1] &= ~mask[1:]
            seam = front & (np.abs(h + 0.006 - 5.0 * w * w) <= max(0.0035, 0.5 * VOX)) & (np.abs(w) <= max(0.024, 1.5 * VOX))
            self.put(sl, seam, MID["muzzle_lo"], bone)
            return
        t = np.clip(u / L, 0.0, 1.0)
        wall = max(0.024, 2.3 * VOX)                      # the lip's thickness: never under two voxels
        outer = lerp(MUZZLE_R[0], a + wall, t ** 1.3)
        sleeve = (u >= -0.03) & (u <= L) & (rho <= outer)
        ring = (u - L) ** 2 + (rho - (a + 0.5 * wall)) ** 2 <= (0.7 * wall) ** 2
        mask = sleeve | ring
        self.put(sl, mask, MID["muzzle"], bone)
        # the funnel: from the lip down into the skull
        u0 = -THROAT_BACK
        s = np.clip((u - u0) / (L - u0), 0.0, 1.0)
        fr = THROAT_R + (a - THROAT_R) * s ** 0.8
        g = self.g[sl]
        solid = (g > 0) & ~np.isin(g, (MID["eye"], MID["eye_lo"], MID["eye_glint"]))
        inside = (u >= u0 - 0.02) & (u <= L + 0.004)
        lining = solid & inside & (rho <= fr + 1.15 * VOX)
        self.put(sl, lining, np.broadcast_to(np.where(u < u0 + 0.05, MID["throat"], MID["mouth"]).astype(np.uint8), rho.shape), bone)
        hollow = solid & (u > u0) & (u <= L + 0.02) & (rho < fr)
        g[hollow] = 0
        self.b[sl][hollow] = 255
        # teeth: tooth k at k golden angles round, at the funnel radius that grows as sqrt(k)
        # (the sunflower rule), its length growing steadily from the deepest to the rim
        self.teeth = []
        for k in range(1, TEETH + 1):
            f = k / TEETH
            rk = THROAT_R + (a - THROAT_R) * math.sqrt(f)
            uk = u0 + (L - u0) * math.sqrt(f) ** (1 / 0.8)
            th = k * GOLDEN
            radial = math.cos(th) * e1 + math.sin(th) * e2
            base = B + uk * ax + rk * radial
            length = (TOOTH_LEN[0] + TOOTH_LEN[1] * f ** TOOTH_LEN[2]) * (0.4 + 0.6 * self.gape)
            d = K.unit(-0.9 * radial + 0.45 * ax)
            p0, p1 = base - 0.35 * length * d, base + length * d
            mk, tt = self.tube(x, y, z, p0, p1, 0.40 * length, 0.05 * length, thin=f > RIM_TURN)   # the rim's turn always catches a voxel
            cur = self.g[sl]
            ok = mk & ((cur == 0) | (cur == MID["mouth"]) | (cur == MID["throat"]))
            self.put(sl, ok, MID["tooth"], bone)
            self.teeth.append({"k": k, "length_mm": round(length * 1000, 1), "cells": int(ok.sum())})

    def fur(self):
        """Mane and beard, one number: `mane` 0 (none) .. 1 (the full old animal). Each lock is
        rooted on the bone under it and hangs: it leaves the skin outward, then falls straight
        down in the standing frame (the rest locks turn with their attachment bone). On the front limbs a fringe runs from midway down the upper limb to the
        wrist, on the rear and outer side, longer toward the wrist; a ruff hangs under the chin,
        down the throat and on the upper chest. A lock is there once `mane` passes its own
        threshold (wrist and chin first), and all grow with it."""
        # The longer elder locks meet the original muzzle. Preserve every air
        # neighbour of its exposed cyan surface before growing the beard and ruff.
        muzzle = np.isin(self.g, (MID["muzzle"], MID["muzzle_lo"]))
        next_to_muzzle = np.zeros_like(muzzle)
        for axis in range(3):
            for step in (-1, 1):
                next_to_muzzle |= np.roll(muzzle, step, axis=axis)
        muzzle_air = next_to_muzzle & (self.g == 0)
        m = self.mane
        grow = m ** 0.8
        rng = np.random.default_rng(7)
        bi = self.bi
        locks = []          # bone, root, outward, length, root radius, threshold, sway
        d = LIMBS["front"]
        j0, j1, j2 = (np.array(p) for p in d["joints"][:3])
        r0, r1, r2 = d["radii"][:3]
        mid = 0.5 * (j0 + j1)
        l1, l2 = float(np.linalg.norm(j1 - mid)), float(np.linalg.norm(j2 - j1))
        n = FUR["limb_rows"]
        for i in range(n):
            f = i / (n - 1)
            at = f * (l1 + l2)
            if at <= l1:
                p, rad, seg = lerp(mid, j1, at / l1), lerp(0.5 * (r0 + r1), r1, at / l1), "upper"
            else:
                p, rad, seg = lerp(j1, j2, (at - l1) / l2), lerp(r1, r2, (at - l1) / l2), "lower"
            for q, (ox, oz) in enumerate(((-1.0, 0.05), (-0.75, 0.66), (-0.25, 0.97), (-0.93, -0.36))):   # rear, rear-outer, outer, rear-inner
                jit = rng.uniform(-1, 1, 4)
                off = K.unit((ox, 0.0, oz))
                length = lerp(FUR["limb_len"][0], FUR["limb_len"][1], f) * (1.0 + 0.22 * jit[3])
                locks.append((f"front.{seg}", p + off * rad * 0.8, off, length, 0.023, 0.70 * (1.0 - f) - 0.05 + 0.055 * q, jit[:2]))
        for sz, side in ((1, "R"), (-1, "L")):
            for name, root, out, length, rad, thr, sway in locks:
                self.lock(bi[f"{name}.{side}"], root * (1, 1, sz), out * (1, 1, sz), length * grow, rad, thr, rng, sway * (1, sz))
        # Keep the original random draws so the chest and limb locks keep their shapes.
        beard = []
        for i, x in enumerate(np.linspace(0.600, 0.750, 7)):
            for zz in (-0.048, -0.016, 0.016, 0.048):
                jit = rng.uniform(-1, 1, 3)
                f = 1.0 - abs(i - 2.5) / 4.0
                root = np.array((x, 0.445 + HEAD_UP + 0.012 * abs(zz) / 0.034, zz))
                tone = "fur_hi" if rng.random() < 0.5 else "fur"
                if zz > 0:
                    length = lerp(*FUR["chin_len"], f) * grow * (1 + 0.18 * jit[2])
                    beard.append((root, K.unit((-0.25, -1.0, 6.0 * zz)), length,
                                  0.016, 0.06 + 0.11 * (i % 2), jit[:2], tone))
        # Stagger locks around the ventral edge, with longer lower tiers.
        for i,(bone,x,y,ry,rz,length) in enumerate((
            ('neck.3',.614,.708,.117,.106,.094),('neck.3',.581,.690,.122,.111,.100),
            ('neck.1',.551,.678,.136,.123,.112),('neck.1',.520,.664,.144,.135,.123),
            ('neck.1',.493,.651,.147,.142,.135),('chest.1',.466,.637,.164,.155,.147),
            ('chest.1',.437,.622,.181,.168,.158),('chest.1',.404,.602,.201,.176,.163))):
            for j,offset in enumerate((-.91,-.73,-.44,-.14,.22,.54,.82,.94)):
                root=np.array((x+.012*(j%2),y-.91*ry*math.sqrt(1-offset**2),rz*offset))
                jitter=rng.uniform(-1,1,3)
                self.lock(bi[bone],root,K.unit((-.63,-.72,offset*.96)),
                          length*grow*(1+.16*jitter[2]),.022,
                          .10+.065*((i+2*j)%7),rng,jitter[:2],fall=(-1.0,-.22,.12*offset))

        for root, out, length, rad, threshold, sway, tone in beard:
            self.lock(bi["head"], root, out, length, rad, threshold, rng, sway, beard_tone=tone)

        self.g[muzzle_air] = 0
        self.b[muzzle_air] = 255

    def lock(self, bone, root, out, length, rad, thr, rng, sway=(0.0, 0.0), fall=(0,-1,0), beard_tone=None):
        """One hanging lock: from its root it leaves along `out` (carried by the bone), then
        falls. Shortened so it never reaches the ground."""
        tone = beard_tone or ("fur_hi" if rng.random() < 0.5 else "fur")
        if self.mane <= thr or length < 2.0 * VOX:
            return
        ow = np.asarray(out,float)
        down = K.unit(fall)
        wob = np.array((sway[0], 0.0, sway[1]))
        d1 = K.unit(0.85 * ow + 0.45 * down + 0.12 * wob)
        d2 = K.unit(0.36 * ow + 1.00 * down + 0.10 * wob)
        w0 = root
        drop = -(0.38 * d1[1] + 0.62 * d2[1]) * length
        if drop > 1e-6:
            length *= min(1.0, max(0.0, w0[1] - FUR["clear"]) / drop)
        if length < 2.0 * VOX:
            return
        p1 = root + d1 * 0.38 * length
        tip = p1 + d2 * 0.62 * length
        pts = np.array((root, p1, tip))
        low, high = pts.min(0) - rad - 2 * VOX, pts.max(0) + rad + 2 * VOX
        if beard_tone:
            low[2] = -high[2]
        reg = self.region(bone, low, high)
        if reg is None:
            return
        sl, x, y, z = reg
        if beard_tone:
            z = np.abs(z)
        mask = self.tube(x, y, z, root, p1, rad, 0.80 * rad, thin=True)[0] | self.tube(x, y, z, p1, tip, 0.80 * rad, 0.30 * rad, thin=True)[0]
        cur = self.g[sl]
        soft = np.isin(cur, (0, MID["main"], MID["dark"], MID["pale"], MID["mark"], MID["limb"], MID["fur"], MID["fur_hi"]))
        if beard_tone:
            # Keep neck-owned locks at the join. The head gets the same exposed
            # beard on both sides even where the staggered ruff touches it.
            ruff = np.isin(cur, (MID["fur"], MID["fur_hi"])) & (self.b[sl] != bone)
            soft &= ~ruff
            soft &= soft[:, :, ::-1].copy()
        else:
            soft &= self.b[sl] != self.bi["head"]
        self.put(sl, mask & soft, MID[tone], bone)

    def finish(self):
        """Keep the one piece joined to the pelvis (drop any floating cell), then crop."""
        occ = self.g > 0
        seed = np.floor(self.joints[0] / VOX).astype(int) - self.lo
        keep = K.main_piece(occ, seed)
        if self.mane:
            # A few beard-tip cells can touch the staggered ruff on only one side.
            # Cull both tips together and recheck the remaining connected piece.
            beard = (self.b == self.bi["head"]) & np.isin(self.g, (MID["fur"], MID["fur_hi"]))
            while True:
                one_sided = beard & keep & ~keep[:, :, ::-1]
                if not one_sided.any():
                    break
                keep = K.main_piece(keep & ~one_sided, seed)
        self.dropped = int(occ.sum() - keep.sum())
        self.g[~keep] = 0
        self.b[~keep] = 255
        idx = np.nonzero(self.g)
        a = np.array([int(i.min()) for i in idx])
        b = np.array([int(i.max()) + 1 for i in idx])
        self.g = np.ascontiguousarray(self.g[a[0]:b[0], a[1]:b[1], a[2]:b[2]])
        self.b = np.ascontiguousarray(self.b[a[0]:b[0], a[1]:b[1], a[2]:b[2]])
        self.lo = self.lo + a

    # --- reports -----------------------------------------------------------------------------
    def report(self):
        occ = self.g > 0
        pad = np.pad(occ, 1)
        inner = np.ones_like(occ)
        for axis in range(3):
            for step in (-1, 1):
                inner &= np.roll(pad, step, axis)[1:-1, 1:-1, 1:-1]
        counts = np.bincount(self.b[occ], minlength=len(self.names))
        mats = np.bincount(self.g.ravel(), minlength=len(MATERIALS) + 1)
        size = list(self.g.shape)
        out = {"pose": self.pose_name, "mane": self.mane, "gape": self.gape, "lobes": self.lobes,
               "lo_voxels": [int(v) for v in self.lo], "size_voxels_xyz": size,
               "size_m_xyz": [round(s * VOX, 3) for s in size], "size_world_voxels_xyz": [round(s / PER_WORLD, 2) for s in size],
               "voxels": int(occ.sum()), "surface_voxels": int((occ & ~inner).sum()), "dropped_floating": self.dropped,
               "bones": {n: int(counts[i]) for i, n in enumerate(self.names)},
               "materials": {m[0]: int(mats[i + 1]) for i, m in enumerate(MATERIALS)}}
        if getattr(self, "teeth", None):
            out["teeth"] = {"count": len(self.teeth), "drawn": sum(1 for t in self.teeth if t["cells"]),
                            "cells": sum(t["cells"] for t in self.teeth), "length_mm": [self.teeth[0]["length_mm"], self.teeth[-1]["length_mm"]]}
        return out

    def write(self, path, materials=None, bones=True):
        info = K.write_glb(path, self.g, self.lo, VOX, materials or MATERIALS, os.path.basename(path)[:-4])
        if bones:
            K.write_bones(path[:-4] + ".bones.npz", self.b, self.lo, VOX, self.names, self.parents, self.joints, self.M)
        return info


# --- today's coarse model (125 mm), for the game-size picture -------------------------------------
COARSE_COAT = {"a_main": "#6C55D4", "a_dark": "#2B2166", "a_pale": "#B9A8E2", "a_mark": "#261F5B", "a_limb": "#4E3DA2",
               "a_foot": "#2F246D", "a_head": "#D1C4EF", "a_eye": "#FD22FE", "a_glow": "#55C5FB"}


def coarse():
    cells = K.cvm_cells(os.path.join(REPO, "assets/voxel-models/125/chorister.cvm"))
    step = max(k[0] for k in cells)
    pts = [(k[3], k[4], k[5], v[0]) for k, v in cells.items() if k[:3] == (step, 0, "full")]
    lo = np.array([min(p[a] for p in pts) for a in range(3)])
    hi = np.array([max(p[a] for p in pts) for a in range(3)]) + 1
    names = list(COARSE_COAT)
    g = np.zeros(hi - lo, np.uint8)
    for x, y, z, mat in pts:
        g[x - lo[0], y - lo[1], z - lo[2]] = names.index(mat) + 1
    mats = [(n, COARSE_COAT[n], n in ("a_eye", "a_glow")) for n in names]
    return g, lo, mats, len(pts)


# name, pose, mane, gape, lobes, delivered
VARIANTS = [
    ("young-standing", "standing", 0.0, 0.0, 2, True),
    ("young-upright", "upright", 0.0, 0.0, 2, True),
    ("old-standing", "standing", 1.0, 0.0, 2, True),
    ("old-upright", "upright", 1.0, 0.0, 2, True),
    ("young-standing-mouth-open", "standing", 0.0, 1.0, 2, True),
    ("mane-033-standing", "standing", 0.33, 0.0, 2, False),
    ("mane-066-standing", "standing", 0.66, 0.0, 2, False),
    ("mane-033-upright", "upright", 0.33, 0.0, 2, False),
    ("mane-066-upright", "upright", 0.66, 0.0, 2, False),
    ("three-lobed-standing", "standing", 0.0, 0.0, 3, False),
]
# five individuals: name, mane, hue turn (degrees), saturation, brightness
INDIVIDUALS = [("a", 0.0, 0.0, 1.0, 1.0), ("b", 0.25, 9.0, 0.96, 0.95), ("c", 0.5, -8.0, 1.0, 1.06),
               ("d", 0.75, 5.0, 0.88, 1.04), ("e", 1.0, -4.0, 1.06, 0.92)]


def main(only=None):
    os.makedirs(WORK, exist_ok=True)
    stats = {"voxel_m": VOX, "per_world": PER_WORLD, "models": {}}
    names, parents, joints = skeleton(2)
    stats["bones"] = [{"name": n, "parent": (names[p] if p >= 0 else None), "joint_m": [round(float(v), 4) for v in j]}
                      for n, p, j in zip(names, parents, joints)]
    stats["poses"] = POSES
    mid = next(sp for sp in SPINE if sp[0] == "spine.4")
    stats["back_m"], stats["belly_m"] = round(mid[1][1] + mid[2], 3), round(mid[1][1] - mid[2], 3)
    for name, pose, mane, gape, lobes, deliver in VARIANTS:
        if only and name not in only:
            continue
        v = Body(pose, mane, gape, lobes)
        path = os.path.join(OUT if deliver else WORK, f"{LABEL}-{name}.glb")
        info = v.write(path, bones=deliver)
        stats["models"][name] = v.report() | {"glb": info, "path": path}
        r = stats["models"][name]
        print(name, r["size_voxels_xyz"], r["size_m_xyz"], "voxels", r["voxels"], "surface", r["surface_voxels"],
              "dropped", r["dropped_floating"], flush=True)
        if name in ("young-standing", "young-upright"):
            edge = PER_WORLD // 2          # the level whose voxel is 62.5 mm: 4 px at 8 px a game voxel
            g, lo = K.level(v.g, v.lo, edge)
            K.write_glb(os.path.join(WORK, f"{LABEL}-{name}-level-62mm.glb"), g, lo, edge * VOX, MATERIALS, f"{LABEL}-{name}-level")
            g1, lo1 = K.level(v.g, v.lo, PER_WORLD)
            stats["models"][name]["level_62mm_voxels"] = int((g > 0).sum())
            stats["models"][name]["level_125mm_size"] = list(g1.shape)
    if not only:
        for key, mane, hue, sat, val in INDIVIDUALS:
            v = Body("standing", mane, 0.0, 2)
            mats = coat(hue, sat, val)
            v.write(os.path.join(WORK, f"{LABEL}-individual-{key}.glb"), mats, bones=False)
            stats["models"][f"individual-{key}"] = {"mane": mane, "hue_deg": hue, "sat": sat, "val": val,
                                                    "main": mats[0][1], "dark": mats[1][1], "limb": mats[4][1]}
        g, lo, mats, n = coarse()
        K.write_glb(os.path.join(WORK, f"{LABEL}-coarse-125.glb"), g, lo, K.WORLD_M, mats, f"{LABEL}-coarse-125")
        stats["coarse"] = {"cells": n, "size_cells_xyz": list(g.shape), "lo": [int(v) for v in lo]}
    with open(os.path.join(WORK, "stats-only.json" if only else "stats.json"), "w") as fh:
        json.dump(stats, fh, indent=1)


if __name__ == "__main__":
    main(set(sys.argv[1:]) or None)
