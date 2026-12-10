"""The picked drone, sculpted in 7.8125 mm cells. In this drawing frame x is
screen-right, y up, z aft. The exporter turns it to FRIG's +x nose, +y up."""
import numpy as np
from scipy.interpolate import PchipInterpolator
from scipy.spatial.transform import Rotation

PITCH = 0.125 / 16
BONES = ["body", "arm_l", "arm_r", "antenna_l", "antenna_r"]
# L/R belong to the drone; its left is on the viewer's right.
PARENTS = [-1, 0, 0, 0, 0]
SHOULDER = np.array([33.2, 0.5, -1.5])
ANTENNA = np.array([15.8, 21.8, -1.5])
MIRROR = np.array([-1, 1, 1])
JOINTS = np.array([[0, 0, 0], SHOULDER, SHOULDER*MIRROR, ANTENNA, ANTENNA*MIRROR])
FRAME = np.array([[0, 0, -1], [0, 1, 0], [1, 0, 0]])
FOLD = 94.0
# Lathe radii as fractions of the equator. The two small ledges at the base
# are the flush thruster gasket and its navy lips. Both ends use this profile.
HEIGHT = [-26,-25.5,-24.5,-23,-22.4,-22,-20,-19.6,-19,-18,-14,-9,-4,0,5,10,15,19,22,24,25,25.7,26]
RADII = [0,.20,.39,.58,.715,.728,.728,.738,.761,.794,.887,.956,.993,1,.988,.942,.848,.731,.565,.414,.292,.159,0]
PROFILE = PchipInterpolator(HEIGHT, RADII)
# The blue, cyan and magenta are separate emitters. White surfaces use a
# pearl-neutral finish; the resin gasket and bezels use the ship's deep navy.
COLOURS = {"porcelain":"f2f3f6", "rim":"fcfcff", "seam":"a6a9b6",
           "screen":"111724", "eye":"2a6cff", "socket":"20283c",
           "trim":"37435b", "cyan":"48ecff", "magenta":"ff3ae8"}
EMITTERS = {"eye", "cyan", "magenta"}
# A few pearl whites let the fine surface carry the hull curvature between
# voxel steps. The glass keeps one RGB throughout; it stays addressable.
PEARL = ["b9bfcb", "c4cad5", "cfd4de", "dadee6", "e4e7ed", "eceef3", "f2f3f6", "fafbfc"]
NAMES = list(COLOURS)


class Surface:
    """Closed swept surfaces, welded within each sweep and split at material boundaries."""
    def __init__(self):
        self.pieces = []

    def rings(self, rings, paint, bone=0, influence=None, eyes=False):
        rows, cols, _ = rings.shape
        i = np.arange((rows-1)*cols).reshape(rows-1, cols)
        j = np.roll(i, -1, axis=1)
        faces = np.stack([np.stack([i, i+cols, j], -1),
                          np.stack([j, i+cols, j+cols], -1)], axis=2).reshape(-1, 3)
        pts, inv = np.unique(rings.reshape(-1,3).round(7), axis=0, return_inverse=True)
        faces = inv[faces]
        tri = pts[faces]
        area = np.cross(tri[:,1]-tri[:,0], tri[:,2]-tri[:,0])
        if (area*tri[:,0]).sum() < 0:
            faces = faces[:, ::-1]
            area = -area
        valid = np.linalg.norm(area,axis=1) > 1e-8
        faces, area = faces[valid], area[valid]
        normal = np.zeros_like(pts)
        for k in range(3):
            np.add.at(normal, faces[:,k], area)
        normal /= np.maximum(np.linalg.norm(normal,axis=1,keepdims=True), 1e-15)
        centre = pts[faces].mean(axis=1)
        labels = paint(centre) if callable(paint) else np.full(len(faces), paint)
        w = np.ones(len(pts)) if influence is None else influence(pts)
        for label in np.unique(labels):
            selected = faces[labels == label]
            self.add(pts, normal, selected, label, bone, w)
        if eyes:
            # The same curved glass triangles continue under the LEDs. A named
            # GLB primitive lifts the pixel film 0.18 cells above that surface.
            led = eye_mask(centre)
            self.add(pts + normal*.18, normal, faces[led], "eye", bone, w)

    def add(self, p, n, t, label, bone, w):
        verts, ids = np.unique(t, return_inverse=True)
        weights = np.zeros((len(verts),4), np.uint8)
        weights[:,0] = np.rint(255*w[verts]).astype(np.uint8)
        weights[:,1] = 255-weights[:,0]
        joints = np.zeros_like(weights)
        joints[:,0] = bone
        rgba = [*bytes.fromhex(COLOURS[label]),255]
        colour = np.tile(rgba,(len(verts),1))
        if label == "porcelain":
            # Keep the pearl finish on the bent part too. Front and back share
            # the same soft light band and the undercut rolls toward silver.
            ny = n[verts,1]
            face = abs(n[verts,2])
            tone = np.clip(.44+.39*ny+.14*face,0,1)
            tone += .09*np.exp(-((ny-.67)/.16)**2)
            palette = np.array([list(bytes.fromhex(v)) for v in PEARL])
            colour[:,:3] = palette[np.rint(np.clip(tone,0,1)*(len(palette)-1)).astype(int)]
        self.pieces.append(dict(p=p[verts] @ FRAME.T * PITCH, n=n[verts] @ FRAME.T,
                                c=colour, j=joints, w=weights,
                                t=ids.reshape(-1,3), material=np.full(len(t), NAMES.index(label))))

    def mesh(self):
        offset = 0
        triangles = []
        for part in self.pieces:
            triangles.append(part['t']+offset)
            offset += len(part['p'])
        result = {k: np.concatenate([p[k] for p in self.pieces]) for k in self.pieces[0] if k != 't'}
        result['t'] = np.concatenate(triangles)
        return result


def eye_mask(p):
    x,y,z = p.T
    # A 3-by-3 pixel matrix per eye at this scale, clipped to round corners.
    col, row = np.floor(abs(x)).astype(int), np.floor(y).astype(int)
    u,v = col+.5-11, row+.5-1.
    outline = (abs(u)/5.2)**3 + (abs(v)/6.15)**3 <= 1
    return (z < -12) & outline & (col != 9) & (col != 12) & (row != -2) & (row != 2)



def glass(x,y):
    return (abs(x)/23.15)**2.65 + (abs(y-2.9)/16.1)**2.65


def hull_paint(p):
    x,y,z = p.T
    g = glass(x,y)
    mat = np.full(len(p), "porcelain", dtype="U12")
    # Shallow service split across the rear, with a central drop on the hatch.
    rear_seam = .4-3.7*np.clip(1-(abs(x)/12.)**6,0,1)*(z > 0)
    mat[(abs(y-rear_seam) < .29) | ((abs(z+1.5)<.28) & (y > -19))] = "seam"
    mat[(y < -18.75) & (y > -23.0)] = "socket"
    mat[(y < -19.9) & (y > -22.0)] = "cyan"
    front = z < 0
    mat[front & (g < 1.19)] = "seam"
    mat[front & (g < 1.15)] = "rim"
    mat[front & (g < 1.0)] = "screen"
    mat[(x>0) & (((z+8.)/1.05)**2+((y+13.3)/.92)**2 < 1)] = "magenta"
    return mat


def angles(n):
    return np.linspace(0, 2*np.pi, n, endpoint=False)


def shell(s):
    a = angles(256)[None,:]
    ys = np.unique(np.r_[np.linspace(-26,26,137), HEIGHT])
    y = np.broadcast_to(ys[:,None], (len(ys),a.size))
    r = PROFILE(y)
    x,z = 30.11*r*np.sin(a), -32*r*np.cos(a)
    # Dish the hull under both shoulder bearings.
    d = np.hypot(y-SHOULDER[1], z-SHOULDER[2])
    x = x-np.sign(x)*1.8*np.clip((8-d)/2.4,0,1)
    s.rings(np.stack([x,y,z],-1), hull_paint, eyes=True)


def arm(s, sign, bone):
    # Annular bearing, recessed behind the white ball. The inner rubber collar
    # transfers a small part of the arm rotation into the flexible joint.
    a = angles(64)
    y0,z0 = SHOULDER[1:]
    profile = [(25.9,0), (25.9,6.15), (27.5,6.95), (28.9,6.85), (29.2,6.35),
               (29.85,6.18), (30.5,5.95), (30.65,5.55), (30.2,5.12),
               (28.3,4.65), (28.0,3.35), (28.0,0)]
    rings = np.array([np.stack([np.full_like(a,sign*x),y0+r*np.cos(a),z0+r*np.sin(a)],-1) for x,r in profile])
    def bearing_paint(p):
        x = abs(p[:,0])
        rad = np.hypot(p[:,1]-y0,p[:,2]-z0)
        return np.where((x>28.95) & (x<30.5) & (rad>5.8), "cyan",
                        np.where(rad>6.6, "trim","socket"))
    s.rings(rings, bearing_paint, bone, lambda p: np.clip((5.4-np.hypot(p[:,1]-y0,p[:,2]-z0))/2,0,.45))
    # A short, two-bone rubber spindle connects the ball to the bottom of the
    # dish. Its narrow neck stays inside the bearing in every pose.
    spindle = [(27.0,0),(27.0,1.6),(28.7,1.65),(30.2,1.45),(32.5,1.35),(32.7,0)]
    rings = np.array([np.stack([np.full_like(a,sign*x),y0+r*np.cos(a),z0+r*np.sin(a)],-1)
                      for x,r in spindle])
    s.rings(rings, "socket", bone, lambda p: np.clip((abs(p[:,0])-28.)/4.4,0,1))
    # Round back of the fin is the ball itself; the nose tapers to a round tip.
    station = np.array([-4.65,-4.3,-3.4,-2.1,0,2.5,5,9,13,16,18.5,19.8,20.2])
    radius = [0,1.8,3.25,4.35,4.85,5.35,5.45,5.05,4.3,3.45,2.35,1.1,0]
    u = np.unique(np.r_[station,np.linspace(station[0],station[-1],75)])[:,None]
    rad = PchipInterpolator(station,radius)(u)
    # A straight deployed taper. The small offset nests its round heel in
    # the cuff while the clipped inboard face follows the flank in bind pose.
    sweep = -.65*np.clip(u/4,0,1)
    local = np.stack(np.broadcast_arrays(np.where(u>0,u*.91,u), rad*np.cos(a), .88*rad*np.sin(a)+sweep),-1)
    folded = Rotation.from_euler('y',-FOLD,degrees=True).apply(local.reshape(-1,3)).reshape(local.shape)
    folded += SHOULDER
    # The inside of the folded blade is scalloped to clear the shell. Two
    # cells of air preserve both facing skins through the finest voxel bake.
    # At the joint the ball still nests inside the fixed bearing.
    yy,zz = folded[...,1],folded[...,2]
    flank = 30.11*np.sqrt(np.maximum(PROFILE(yy)**2-(zz/32)**2,0))
    distance = np.hypot(yy-SHOULDER[1], zz-SHOULDER[2])
    flank -= 1.8*np.clip((8-distance)/2.4,0,1)
    # Leave a voxel between the blade and the fixed bezel as well; otherwise
    # the bake omits the blade's inside face and it opens a hole when raised.
    bezel = 32.35-2.7*np.clip((distance-7)/2.8,0,1)
    clearance = np.maximum(flank+2.1,bezel)
    delta = folded[...,0]-clearance
    folded[...,0] = clearance+.5*(delta+np.sqrt(delta*delta+.35**2))
    folded[...,0] *= sign
    def arm_paint(p):
        v = p.copy()
        v[:,0] *= sign
        ext = Rotation.from_euler('y',FOLD,degrees=True).apply(v-SHOULDER)
        return np.where((abs(ext[:,0]-7.7) < .26) & (ext[:,1]>-1.6), "seam","porcelain")
    s.rings(folded, arm_paint, bone)


def antenna(s, sign, bone):
    # One continuous swept stalk from the flared foot, through the rearward
    # elbow, to the translucent cap. Weight fades into the hull at the foot.
    path = np.array([[0,-.95,0,0],[0,-.8,0,2.95],[.1,.1,.05,2.8],[.25,1.05,.2,2.1],
                     [.44,1.6,.3,1.12],[1.32,5.0,1.2,1.02],[1.9,6.6,2.1,1.04],
                     [2.4,7.5,3.5,1.05],[4.3,11.6,11.9,1.18],[4.45,11.95,12.6,1.0],
                     [4.55,12.2,13.1,.65],[4.62,12.4,13.45,0.]])
    at = ANTENNA.copy()
    at[0] *= sign
    points = path[:,:3]*[sign,1,1]+at
    tangent = np.gradient(points,axis=0)
    tangent /= np.linalg.norm(tangent,axis=1)[:,None]
    b = np.cross(tangent,[1,0,0])
    b /= np.linalg.norm(b,axis=1)[:,None]
    c = np.cross(tangent,b)
    a = angles(24)
    rings = points[:,None,:] + path[:,3,None,None]*(np.cos(a)[:,None]*b[:,None,:]+np.sin(a)[:,None]*c[:,None,:])
    s.rings(rings,lambda p: np.where(p[:,2]>at[2]+9,"cyan","porcelain"),
            bone, lambda p: np.clip((p[:,1]-at[1]+1)/2.8,0,1))


def sculpt():
    s = Surface()
    shell(s)
    for sign, bone in [(1,1),(-1,2)]:
        arm(s,sign,bone)
        antenna(s,sign,bone+2)
    return s.mesh()


def motion():
    clips = {}
    fps = 24
    for name, seconds in [('rest',2),('arms_out',2),('wave',1.5)]:
        frames = round(seconds*fps)
        mats = np.tile(np.eye(4), (frames,len(BONES),1,1))
        for i in range(frames):
            phase = np.sin(2*np.pi*i/frames)
            rise = np.array([0,.62*phase*PITCH,0])
            mats[i,0,:3,3] = rise
            for b in range(1,len(BONES)):
                sign = 1 if b in (1,3) else -1
                if b <= 2:
                    open_arm = name == 'arms_out' or (name == 'wave' and b == 1)
                    rot = Rotation.from_euler('y',sign*FOLD*open_arm,degrees=True)
                    if name == 'wave' and open_arm:
                        rot = Rotation.from_euler('z',sign*(36+25*phase),degrees=True)*rot
                else:
                    rot = Rotation.from_euler('x',2.5*phase,degrees=True)
                r = FRAME @ rot.as_matrix() @ FRAME.T
                pivot = FRAME @ JOINTS[b] * PITCH
                mats[i,b,:3,:3] = r
                mats[i,b,:3,3] = pivot-r@pivot+rise
        clips[name] = dict(matrices=mats,loop=True,fps=fps)
    return clips
