"""Swappable head, hair and beard pieces. Local coordinates are forward, up from chin, left."""
from dataclasses import dataclass
import json
from pathlib import Path

import numpy as np

import cuts
from study import section

# One palette layout across all pieces. Complexion changes do not affect hair or clothing.
BASE = Path(__file__).resolve().parents[1] / 'colonist-body'
TONES = json.loads((BASE / 'skin-palette.json').read_text())['tones']
HAIR = {
    'umber': ('241c29', '3e2931', '604039', '91604a'),
    'chestnut': ('3b1e29', '653136', '914a36', 'c8784b'),
    'plum': ('1e1931', '302243', '56375a', '815064'),
    'copper': ('642939', 'a64131', 'd86534', 'f5904c'),
    'silver': ('514558', '8b8288', 'c6b9ad', 'f5dfc1'),
    'ink': ('121321', '1c1c2e', '303247', '535675'),
    'ash': ('322633', '56464a', '786966', 'a89281'),
    'honey': ('593238', '955434', 'c7823f', 'f7bf62'),
    'flax': ('704941', 'a97651', 'd7b174', 'ffe0a6'),
    'wine': ('351b31', '59223c', '8d3658', 'bd6176'),
}


def complexion(tone):
    colour = np.array(list(bytes.fromhex(TONES[tone]['hex'])), dtype=float)
    def tint(scale, delta):
        return np.clip(np.rint(colour*scale+delta), 0, 255).astype('B').tobytes().hex()
    return [TONES[tone]['hex'], tint(.88, [9, -2, -4]), tint(1., [12, 6, 2]),
            tint(.95, [14, -5, -5]), tint(.63, [14, -7, -4])]


@dataclass(frozen=True)
class Look:
    jaw: str
    style: str
    colour: str
    tone: int
    beard: str = 'none'
    carved: bool = True
    expression: str = 'bright'
    spectacles: bool = False
    nose: str = 'button'
    freckles: bool = False

    def palette(self):
        return complexion(self.tone) + ['251b29', 'fff0c9', '784138',
                                       *HAIR[self.colour], 'ffbb51', 'bc5441', '258683', 'f9ddaa', '833449', 'e87556']


class Head:
    """The cap above the brows is common. The jaw and facial relief vary below it."""
    def __init__(self, scale):
        self.scale = scale
        # All pieces share a registration with the 76 x 256 x 128 study, in fine cells.
        self.box = (slice(None), slice(184, 256), slice(23, 105))
        x, y, z = [a.astype('f')+.5 for a in np.ogrid[-36:40,184:256,-41:41]]
        self.x, self.y, self.z = x/scale, 46+(y-256)/scale, z/scale
        self.shape = (76, 72, 82)

    def skull(self, look):
        x, y, z = self.x, self.y, abs(self.z)
        # Chin width, jaw width, cheek width and forward chin position.
        chin, jaw, cheek, tip = {'square': (8, 14.8, 16.4, 16.0),
                                 'oval': (5.8, 12.8, 16, 15.1),
                                 'broad': (7.5, 14.5, 17.4, 15.5)}[look.jaw]
        # Longitudinal sections. A flatter frontal plane keeps the marks together at distance.
        rows = [(0, 10, 0, tip-10, chin), (2, 7, 0, tip-6.5, chin+3),
                (6, 3, 0, 13.5, jaw), (11, 1, 0, 16, cheek-.4),
                (15, 0, 0, 17.5, cheek), (20, -.5, 0, 18, 16.3),
                (27, -.5, 0, 18, 16.5), (32, -1, 0, 17, 15.8),
                (37, -2, 0, 13, 13), (41, -2, 0, 7, 7), (42, -2, 0, 3, 4)]
        # Carve paired eye sockets and turn the cheek planes into the lower jaw.
        relief = np.zeros(self.shape, 'f')
        if look.carved:
            def mound(cy, cz, ry, rz):
                return np.maximum(0, 1-((y-cy)/ry)**2-((z-cz)/rz)**2)**2
            relief = (x > 8) * (.67*mound(12, 9, 5, 7) - .42*mound(17.5, 8, 4.6, 7)
                                + .55*mound(21.5, 7, 3.5, 8) + .55*mound(6, 0, 4, 7))
        # Interpolate only along y, then displace the front plane in the distance field.
        hull = section(x, y, z, rows, 3.1) - relief
        # The broad cheek widens the front plane. Ease it back to the common
        # nape behind the ears so every haircut still covers the skull.
        if look.jaw == 'broad':
            hull += 1.15*np.clip((-x-4)/5,0,1)*np.clip(1-((y-14)/7)**2,0,1)**2
        ear = section(x, y, z, [(9, 1, 16, 1.4, 1.5), (12, 1, 16, 2.6, 2.6),
                                 (17, .5, 16, 3.2, 3.1), (19, .5, 16, 2, 2)], 2.2)
        shape = (hull<=0) | (ear<=0)
        if look.carved:
            if look.nose == 'button':
                # A rounded tip just below the eyes. Return to the face before
                # reaching the eye sockets so there's no vertical ridge between them.
                nose = section(x, y, z, [(10.4, 16, 0, 1.8, 1.4), (11.4, 16.8, 0, 2.5, 2.5),
                                          (12.3, 17, 0, 2.85, 2.83), (13.5, 16.9, 0, 2.3, 2.45),
                                          (14.8, 16.6, 0, 1.05, 1.3)], 2.1)
            elif look.nose == 'bridge':
                nose = section(x, y, z, [(10.4, 16, 0, 2.2, 1.55), (12, 17, 0, 3.5, 2.6),
                                          (14, 16.5, 0, 3.15, 1.85), (20, 16, 0, 1.8, 1.4)], 2.6)
            else:
                raise ValueError(look.nose)
            shape |= nose<=0
        face = np.zeros(self.shape, 'B')
        face[shape] = 1
        front = shape & (x>10)
        face[shape & (ear<0) & (y<17)&(y>11)&(x>0)] = 2
        face[front & (y<4)] = 2
        face[front & (abs(z-11)<3.6) & (abs(y-12)<1.5)] = 4
        face[front & (z<2.5)&(y>=10)&(y<12)] = 2
        face[front & (z<2)&(y>=12)&(y<14)] = 3
        # Centre a block of dark colour in each eye to survive the four-cell reduction.
        width, high, tilt, arch, lift, curl = {
            'bright': (2.53, 3.45, .08, 1.45, .2, .47),
            'calm': (2.24, 2.54, -.11, 1.0, 0., .25),
            'steady': (2.53, 3.08, .14, .79, 0., .26),
            'wry': (2.42, 2.84, .04, .92, 1.35, .5),
        }[look.expression]
        wide = look.jaw == 'broad'
        eye = 8 if wide else 7.5
        eye_mask = front & ((abs(z-eye)/width)**3.6+(abs(y-17.42)/high)**3.6<=1)
        face[eye_mask] = 6
        face[eye_mask & (abs(self.z-np.sign(self.z)*eye+.72)<.84)&(abs(y-19.1)<.77)] = 7
        brow = 22.25 + tilt*(z-6) + arch*(1-((z-7)/4)**2) + lift*(self.z>0)
        thick = (1.5 if look.expression=='steady' else 1.14) - np.maximum(z-9,0)*.15
        face[front & (z>=3.4)&(z<12.1)&(abs(y-brow)<thick)] = 9
        smile = 6.22 + np.maximum(z-1.61, 0)*curl + (self.z*.12 if look.expression=='wry' else 0)
        face[front & (z<4.8)&(abs(y-smile)<.72)] = 5
        if look.freckles:
            face[self.spots(face)] = 5
        return face

    def spots(self, face):
        """One fine cell per cheek mark, even when the head scale changes."""
        mark = np.zeros(self.shape, bool)
        for across, high in ((-11.6, 13.25), (-9.6, 10.9), (-7, 12.4), (-4.1, 13.35),
                             (4.35, 12.35), (7.1, 13), (9.5, 10.6), (11.5, 12.2)):
            row = np.argmin(abs(self.y.ravel()-high))
            column = np.argmin(abs(self.z.ravel()-across))
            mark[:, row, column] = True
        return mark & (self.x>10) & (face>0)

    def strand(self, grid, ink, knots, aspect=(1, 1, 1)):
        """A tapered lock through (forward, up, left, radius) knots, in head space."""
        axes = [v.ravel() for v in (self.x, self.y, self.z)]
        stretch = np.array(aspect, 'f')
        points = np.array(knots, 'f')
        for start, end in zip(points[:-1], points[1:]):
            a, b = start[:3], end[:3]
            r0, r1 = start[3], end[3]
            pad = np.maximum(r0, r1)*stretch
            low = np.minimum(a, b)-pad
            high = np.maximum(a, b)+pad
            box = tuple(slice(*axis.searchsorted([l, h])) for axis, l, h in zip(axes, low, high))
            u = np.ix_(*(axis[s] for axis, s in zip(axes, box)))
            local = [(value-centre)/width for value, centre, width in zip(u, a, stretch)]
            v = (b-a)/stretch
            t = np.clip(sum(w*d for w,d in zip(local,v)) / np.dot(v,v), 0, 1)
            dist2 = sum((w-t*d)**2 for w,d in zip(local,v))
            grid[box][dist2 <= (r0+t*(r1-r0))**2] = ink

    def hair(self, style):
        x, y, z = self.x, self.y, self.z
        out = np.zeros(self.shape, 'B')
        if style == 'bare':
            return out
        # Short cut at the nape. A shallow V at the temples leaves room for the ears.
        crown = section(x, y, z, [
            (6,-10,0,4,9), (10,-8,0,10,15), (15,-5,0,15,17.5),
            (22,-2,0,19.1,18.7), (30,-1,0,20,19), (36,-1,0,18,17),
            (41,-2,0,13,13.8), (44,-1,0,8.5,9), (46,0,0,2,4)], 2.55)
        cut = np.interp(x, [-20,-8,-3,1,4,6,9,13,20], [8,7,14,20,20,14,23,27,29])
        roots = (crown<=0) & (y>=cut+.06*z)
        out[roots] = 9
        angle = np.arctan2(z,x+1)
        wave = 1.5*np.sin(6*angle-.18*y)+.7*np.sin(15*angle-.17*y)
        out[roots & (y>16+.12*x-.08*z+wave)] = 10
        out[roots & (y>33-.19*z+.9*wave)] = 11

        def lock(ink, *path, aspect=(1,1,1)):
            self.strand(out, ink, path, aspect)

        if style in cuts.STYLES:
            cuts.STYLES[style](out, x, y, z, lock)
            return out
        if style not in ('kerchief','curls'):
            # Swept side planes flow under the silhouette of the crown into the nape.
            for side in (-1, 1):
                lock(10, (3,30,16*side,3.7), (-5,27,17*side,3.7),
                     (-13,23,14*side,3.3), (-18,17,9*side,2.1))
                lock(11, (0,35,15*side,3.6), (-7,32,16*side,3.6),
                     (-13,28,14*side,3.1), (-17,24,10*side,1.8))
                lock(10, (-7,21,15*side,2), (-12,18,14*side,2.6),
                     (-16,14,9*side,2.3), (-16,10,5*side,1.5))
                lock(11, (-3,39,11*side,3.7), (-12,36,10*side,3.7),
                     (-17,31,8*side,2.7), (-20,29,4*side,1.1))
        if style == 'sweep':
            # An off-centre part. Stagger broad clumps along the sweep, then turn them
            # up over the smaller counter-sweep on the other temple.
            lock(10, (4,39,6,4), (13,37,4,6), (17,33,-4,5.9),
                 (17,27,-11,4.3), (13,20,-14,1.25))
            lock(11, (3,41,4,4.7), (12,39,1,5), (17,35,-6,4.8),
                 (14,31,-14,4), (8,24,-18,1.8))
            lock(11, (5,41,-1,4), (10,39,-9,4.8), (8,34,-15,4), (0,30,-18,2.5))
            lock(11, (-14,35,6,3.2), (-17,32,2,3.3),
                 (-19,31,-4,3), (-18,26,-10,2))
            lock(10, (-17,27,8,3.6), (-20,23,4,3.05),
                 (-20,21,-2,3), (-18,16,-8,1.5))
            lock(10, (0,39,10,3), (9,36,13,5), (11,30,15,4.8), (6,21,17,1.7))
            lock(11, (7,40,7,4.1), (14,37,10,4.5), (16,32,14,3.4), (12,26,16,2.2))
            lock(12, (9,43,2,1.1), (14,41,-2,1.4), (17,38,-7,1.4), (17,35,-11,.65))
            lock(12, (11,40,9,1.1), (16,39,11,1.5), (17,37,12,.85))
        elif style == 'gathered':
            # The botanist's gathered curls, with the knot high enough to see in profile.
            lock(10, (-10,30,3,7), (-18,35,8,7), (-21,33,12,7))
            lock(13, (-14,35,6,7.8), (-16,35,7,7.9), aspect=(.49,1,1))
            lock(10, (-18,35,8,7), (-21,36,12,8), (-23,30,16,6), (-22,24,17,3.7))
            lock(11, (-17,38,9,4.5), (-21,41,14,4.8), (-24,37,19,5),
                 (-22,31,20,4.5), (-19,28,18,2.2))
            lock(10, (-20,34,15,6), (-18,32,22,4.5), (-20,26,25,3.7),
                 (-21,21,22,2.5), (-18,17,22,1.1))
            lock(11, (-21,36,13,5), (-25,33,7,4.6), (-25,26,7,3.9),
                 (-21,22,8,2.6), (-23,18,10,1.3))
            lock(11, (-19,36,9,4), (-24,36,14,5), (-26,30,15,3.1), (-24,24,12,2))
            lock(11, (-20,33,21,4.6), (-16,29,25,3.9), (-17,25,26,3.1),
                 (-20,22,25,2.1), (-20,18,26,1.6), (-16,16,27,.78))
            lock(11, (-21,27,9,3.8), (-24,22,12,2.4), (-22,18,14,2.1),
                 (-23,15,16,1.4), (-25,14,14,.85))
            lock(12, (-16,41,12,1.3), (-20,44,14,1.6), (-24,42,17,.9))
            lock(10, (1,37,7,5), (12,34,8,5), (15,28,13,4), (12,25,17,3))
            lock(11, (7,39,1,5), (14,34,-5,5), (15,29,-11,4), (11,24,-16,2.3))
            lock(11, (3,42,0,3), (12,37,5,5), (12,33,14,4), (8,28,17,3.8))
            lock(12, (11,40,5,.9), (14,37,9,1.4), (14,34,15,.8))
            for sign in (-1, 1):
                lock(10, (11,29,15*sign,3), (14,25,17*sign,2.7),
                     (11,19,19*sign,2.35), (14,14,18*sign,1.8),
                     (14,11,17*sign,1.55), (11,8,18*sign,.86))
                lock(11, (12,27,17*sign,1.3), (13,24,19*sign,1.5), (11,20,20*sign,1))
        elif style == 'waves':
            # Push the mass away from the brow and turn the tips back into the side planes.
            lock(10, (11,31,-11,5), (17,32,-5,5.1), (16,36,1,5.9),
                 (13,40,6,4.9), (8,40,11,3))
            lock(11, (12,35,-12,4), (16,38,-7,4.9), (13,42,-2,3.9),
                 (7,43,1,2.7), (4,41,3,1.45))
            lock(11, (18,31,-1,2), (20,35,2,3.6), (17,39,8,4.4),
                 (12,40,12,3.7), (9,38,16,1.65))
            lock(11, (9,27,14,3.7), (15,32,13,4.95), (16,35,17,2.85),
                 (12,35,19,1.35))
            lock(10, (8,27,-15,3), (16,30,-13,4), (17,34,-16,3),
                 (13,36,-18,1.15))
            lock(12, (14,32,-16,1.4), (17,35,-18,1.2))
            lock(12, (21,37,3,1.5), (18,42,7,1.6), (13,43,10,.9))
            lock(12, (18,39,-7,1.45), (14,44,-4,1.5), (9,45,0,.76))
            lock(10, (11,38,4,3.7), (17,40,0,3.35), (18,43,-4,1.4))
        elif style == 'curls':
            # A close nape and a broad bank of cropped curls above the temples.
            # Stagger the rhythm and leave a notch at the parting.
            out[roots & (y<27)] = 9
            out[roots & (y>=27)] = 10
            lock(10, (10,31,-14,4.35), (17,33,-12,5.15), (19,31,-6,5.3),
                 (17,29,0,4.25), (14,31,7,3.9), (14,29,13,4.9), (9,27,16,3.9))
            lock(11, (12,34,-16,2.6), (16,35,-14,2.95), (19,34,-10,2.85),
                 (21,31,-11,2), (20,30,-13,1.2))
            lock(11, (7,38,-10,4.1), (13,40,-9,4.85), (18,39,-3,4.75),
                 (20,35,1,4), (19,31,-1,2.4), (19,32,-4,1.4))
            lock(11, (11,38,6,4.9), (15,36,11,4.6), (16,32,13,3.25),
                 (14,31,15,1.8))
            lock(11, (6,37,15,3.4), (9,34,17,3.15), (8,30,18,2.2))
            lock(11, (-2,41,10,4), (3,41,7,4.9), (7,40,11,4.55))
            lock(12, (8,43,-7,1.8), (13,43,-4,2), (16,42,-1,1))
            lock(12, (17,35,9,1.35), (18,34,11,1.35))
            for side in (-1,1):
                lock(10, (-13,30,12*side,4.35), (-9,32,16*side,3.95),
                     (-3,30,17*side,4.15), (3,31,17*side,4.5), (6,30,18*side,2.7))
                lock(11, (-15,32,11*side,3.6), (-11,35,15*side,3.35),
                     (-8,33,17*side,2.5), (-10,32,18*side,1.6))
                lock(11, (-7,38,11*side,4.45), (-1,39,14*side,4.6),
                     (2,35,17*side,3.8), (-1,32,19*side,1.7))
                lock(10, (-17,29,10*side,3.3), (-19,28,6*side,3.65),
                     (-19,31,1*side,3.5))
        elif style == 'coils':
            # Redsun. A split fringe curling away from the eyes, a high gathered
            # crown, and two longer corkscrews falling behind the ears.
            lock(10, (-9,33,0,7), (-12,37,3,8.5), (-9,39,8,6))
            for side in (-1,1):
                s = side
                low = 1 if s>0 else -1
                lock(10, (-15,21,10*s,5.4),(-13,25,15*s,5.8),
                     (-9,31,17*s,5.5),(-3,36,15*s,5),(3,37,11*s,4.3))
                lock(11, (-11,37,11*s,5.2),(-4,41,9*s,4.3),
                     (-2,40,13*s,4.2),(-6,36,18*s,4.2),(-11,33,17*s,2.6))
                lock(11, (-13,37,9*s,3.5),(-17,35,12*s,4),
                     (-20,31,10*s,4.3),(-22,30,4*s,3.2))
                lock(10, (-7,27,17*s,3.5),(-13,23,19*s,3.8),(-14,16,20*s,3.35),
                     (-10,12+low,21*s,2.6),(-9,9+low,24*s,2.4),
                     (-13,6+low,25*s,2),(-15,2+low,22*s,.86))
                lock(11, (-12,21,19*s,3),(-11,19,23*s,2.8),(-6,14,24*s,2.6),
                     (-7,11,22*s,1.8),(-10,9,22*s,.9))
                lock(10, (5,34,12*s,5), (10,32,13*s,5.3),
                     (9,27,17*s,5),(5,23,19*s,4.6), (8,19,19*s,3.2),
                     (6,15,21*s,2.7),(3,13,20*s,1.4))
                lock(11, (12,36,8*s,4.5),(15,33,12*s,4.2),
                     (13,27+low,17*s,3.4), (10,26,19*s,2.8))
                lock(10, (13,33,2,4.1),(17,30+low,5*s,4.5),
                     (17,27+low,12*s,4.1),(15,22,16*s,3.35),
                     (13,16+low,17*s,2.2),(14,13+low,15*s,1.1))
                lock(11, (17,34,3,2.4),(20,30+low,6*s,3.7),
                     (19,27+low,11*s,3.15),(15,23,16*s,2.1))
                lock(11, (1,40,6*s,4.8),(5,41,10*s,4.1),
                     (11,38,12*s,4.2),(13,34,14*s,2.3))
                lock(12, (6,43,8*s,1.4),(10,42,11*s,1.5),(12,39,14*s,.97))
                lock(12, (20,30+low,8*s,1.32),(21,29+low,11*s,1.5),(19,26+low,14*s,.83))
                lock(11, (-19,27,12*s,3.5),(-17,24,17*s,3.1),
                     (-19,20,18*s,3.2),(-21,18,15*s,2.4),(-22,13,16*s,1.2))
            lock(11, (-10,41,-2,4.6),(-5,41,-5,4.75),(-2,42,-2,3.9),(2,42,1,3.3))
            lock(11, (0,40,-5,4.9),(5,39,-6,5.6),(11,38,-3,5),
                 (15,35,1,4.2),(17,31,6,3.5))
            lock(12, (8,42,-5,1.6),(13,41,-2,1.8),(16,38,2,1.1))
            lock(12, (-10,44,3,1.4),(-8,44,8,1.42),(-6,42,11,.83))
            lock(12, (-11,38,-17,1.3),(-7,36,-21,1.45),(-8,33,-21,.86))
        elif style == 'forelock':
            # Lichenologist. Two low banks of waves and a single turned-down curl.
            for s in (-1,1):
                lock(10, (10,26,14*s,4.8),(5,27,17*s,5),(-4,25,19*s,4.2),
                     (-8,22,17*s,3.6),(-14,21,15*s,2.8))
                lock(11, (13,32,11*s,5.2),(9,31,17*s,4.85), (3,32,19*s,4.1),
                     (-3,30,20*s,3.8), (-9,28,17*s,2.5))
                lock(11, (11,36,9*s,5),(6,37,13*s,5.4), (0,35,17*s,4),
                     (-5,33,18*s,3.2),(-8,30,20*s,1.4))
                lock(12, (12,37,12*s,1.4),(8,36,17*s,1.6),(5,34,19*s,.9))
                lock(10, (13,29,12*s,4), (16,28,14*s,3.5),(11,26,18*s,3.45),
                     (6,22,17*s,2.1),(7,18,16*s,1.36))
            lock(11, (3,40,-1,5.5),(9,39,2,5.45),(15,38,-3,5.1),(16,35,-10,4.6),
                 (12,30,-16,4.6),(8,31,-18,2.3))
            lock(11, (7,40,4,4.7),(10,39,10,4.75),(13,36,13,4),(13,32,16,3.2))
            lock(11, (-12,38,-5,4),(-6,41,-7,4.1),(-2,41,-1,4.6),(0,41,5,4.1))
            lock(10, (9,37,9,5.6),(14,35,10,5.7),(18,33,6,5),
                 (19,32,0,4.4),(20,29,-2,3.4),(20,26,-2,2.3),(20,24,1,1.12))
            lock(11, (8,40,4,4.4),(13,39,7,4.7),(17,37,6,4.5),
                 (20,35,2,4.3),(21,32,-2,3.45),(20,28,-4,1.63))
            lock(12, (14,41,5,1.8),(18,40,5,2.1),(21,38,1,1.45),(22,35,-2,.8))
            lock(12, (-5,44,-6,1.3),(0,44,-3,1.48),(3,43,2,1.1))
        elif style == 'kerchief':
            # A turned red linen triangle, tucked around the crown and knotted on one side.
            cloth = section(x, y, z, [(14,-14,0,7,14), (22,-6,0,16,21), (29,-2,0,22,21),
                                      (36,-1,0,20,19), (43,-2,0,13,14), (46,-2,0,6,6)], 2.4)
            hem = y-.42*x+.17*z
            cover = (cloth<=0)&(hem>22)
            out[cover] = 14
            out[cover & (hem<24)] = 17
            out[cover & (hem>=24)&(hem<26)] = 18
            out[cover & (hem>33)&(hem<35)] = 18
            out[cover & (hem>26)&(hem<27.2)&(np.cos(18*angle)>.46)] = 16
            lock(17, (-11,22,-13,4), (-15,21,-18,5), (-17,18,-23,3.1))
            lock(14, (-15,21,-20,4.2), (-20,24,-24,3.7), (-19,26,-29,1.8),
                 aspect=(1,.65,1))
            lock(18, (-13,20,-19,3.5), (-16,16,-24,3.45), (-14,10,-26,2.5),
                 (-17,6,-27,1), aspect=(.6,1,1))
            lock(10, (15,28,7,2.7), (18,27,12,3), (14,21,17,2.5),
                 (16,16,18,1.9), (14,12,17,1.1))
            lock(11, (18,27,11,1.8), (18,25,14,1.3), (15,21,17,.86))
            lock(10, (11,25,-12,4), (13,20,-16,2), (11,15,-17,1.4))
        elif style == 'plait':
            # Side part and three overlapping loops. Choose a forward fall so the
            # braid clears the pack and the rolled blanket on either frame.
            lock(11, (2,40,4,4), (10,37,-4,5), (13,32,-12,4.7),
                 (7,27,-17,4), (-3,25,-17,3))
            lock(12, (4,43,3,2.4), (12,39,-5,2.5), (14,34,-12,2.1), (7,29,-18,1.5))
            lock(11, (9,39,8,3.9), (13,34,12,4), (9,28,17,3.5), (0,23,17,3.4))
            lock(12, (11,39,9,2), (14,35,13,2.3), (9,30,19,1.5))
            lock(10, (-13,14,7,5.5), (-10,12,14,5), (-6,10,18,4.5),
                 (6,5,21,4.5), (11,-2,22,3))
            for i in range(4):
                a, b = -6+4*i, 12-3.4*i
                sign = 1 if i % 2 else -1
                lock(11, (a-1,b+1,18+2*sign,3.7), (a+2,b,21,3.8),
                     (a+5,b-1,20-2*sign,3.4))
                lock(12, (a-1,b+2,20+2*sign,1.5), (a+3,b+1,24,1.7))
            lock(13, (10,-2,22,4), (11,-3,22,3.7))
            lock(11, (12,-4,22,2.9), (14,-7,23,3), (16,-9,22,1.3))
        else:
            raise ValueError(style)
        return out

    def frames(self, worn):
        """Round, open spectacles. The temples reach over the ears on any of the jaws."""
        out = np.zeros(self.shape, 'B')
        if not worn:
            return out
        x, y, z = self.x, self.y, abs(self.z)
        d = np.hypot(z-8, y-17)
        lens = (abs(x-21+.009*z*z)<1.13)&(d<7.1)&(d>5.65)
        out[lens] = 8
        out[lens & (x>=21-.009*z*z)&(y>19)] = 13
        out[(abs(y-18)<.9)&(z<2.1)&(abs(x-21)<1.1)] = 8
        for sign in (-1,1):
            self.strand(out, 8, [(19.1,18,14*sign,1.36), (17,18,16.5*sign,1.46),
                                 (12,18.6,17.6*sign,1.1), (4,18.6,17*sign,1.24),
                                 (1,17.5,16.8*sign,1.13)])
            self.strand(out, 13, [(18.7,18,15.5*sign,1.3), (17.7,18,16.7*sign,1.25)])
        return out

    def beard(self, style):
        out = np.zeros(self.shape, 'B')
        if style == 'none':
            return out
        x, y, z = self.x, self.y, abs(self.z)
        if style not in ('trim', 'full'):
            raise ValueError(style)
        full = style == 'full'
        # Keep the lip clear. The upper edge turns from a moustache into low cheek
        # coverage and rises towards the sideburns behind the cheekbone.
        chin = section(x, y, z, [
            (-5 if full else -2, 13,0, 4,6), (0, 10,0, 9,12),
            (5, 5,0, 14,16), (10,2,0,16.5,17.6), (18,1,0,17.5,18)], 2.85)
        top = 4.4+np.maximum(z-4,0)*.59 + np.maximum(10-x,0)*1.15
        beard = (chin<=0)&(y<top)&(x>1.5+.18*(18-y))&((x>10)|(z>9))
        out[beard] = 9
        out[beard & (y>=-.5)&(x>8)] = 10
        out[beard & (y>=2)&(y<5)&(z<3)] = 9
        out[beard & (y>2)&(y<8)&(z>10)&(z<13)] = 11
        for side in (-1, 1):
            self.strand(out, 10, [(18,9.3,side,1.6), (18.3,9,4*side,2.1),
                                   (17.7,8.6,7*side,2.3), (16,6,10*side,1.9)])
            self.strand(out, 11, [(20,10,1.8*side,.9), (20,9.6,5*side,1),
                                   (19.5,8,7.4*side,.68)])
            if full:
                self.strand(out, 10, [(16,2,side*6,3.3), (15,-1,4*side,3.6),
                                       (14,-4,side*3,1.8)])
                self.strand(out, 11, [(18,3,7*side,1.2), (18,-.6,5*side,1.1)])
        return out


def assemble(body, head, look):
    """Mount the head parts on an undisturbed neck. Hat, hair, face and beard share one pivot."""
    import study
    template, template_bones, joints = body
    base, bones = template.copy(), template_bones.copy()
    face = head.skull(look)
    hair = head.hair(look.style)
    beard = head.beard(look.beard)
    glasses = head.frames(look.spectacles)
    glasses[face>0] = 0
    hair[(face>0)|(glasses>0)] = 0
    beard[(face>0)|(hair>0)|(glasses>0)] = 0
    # Preserve labels for the fitted skin, hair, beard and underclothes in the saved grid.
    colours = look.palette()
    base[base>1] += len(colours)-1
    palette = colours + study.PALETTE[1:4]
    pieces = dict(template=template, template_bones=template_bones,
                  base=base, bone=bones, joints=joints, lo=study.LO, names=study.rig.NAMES,
                  palette=np.asarray(palette), skin=np.array([complexion(i) for i in range(len(TONES))]))
    used = (face>0)|(hair>0)|(beard>0)|(glasses>0)
    base[head.box][used] = 0
    bones[head.box][used] = 4
    for key, local in [('face',face), ('hair',hair), ('beard',beard), ('glasses',glasses)]:
        part = np.zeros_like(base)
        part[head.box] = local
        pieces[key] = part
    return pieces


def combined(parts):
    return np.maximum.reduce([parts[k] for k in ('base', 'face', 'hair', 'beard', 'glasses')])


# Looks are fittings for comparison. Any of the pieces can be used on either build.
EXAMPLES = {
    'Cartographer': Look('square', 'sweep', 'umber', 2, 'full', expression='steady'),
    'Botanist': Look('oval', 'gathered', 'plum', 1),
    'Tinkerer': Look('broad', 'kerchief', 'umber', 3, expression='wry'),
    'Archivist': Look('oval', 'plait', 'silver', 1, expression='calm', spectacles=True),
    'Surveyor': Look('broad', 'curls', 'copper', 0),
    'Traveller': Look('square', 'waves', 'silver', 4, 'trim', expression='calm'),
    'Redsun': Look('oval', 'coils', 'copper', 0, freckles=True),
    'Lichenologist': Look('square', 'forelock', 'chestnut', 1, 'trim', expression='steady'),
    'Apprentice': Look('oval', 'crest', 'honey', 2, expression='wry', freckles=True),
    'Steward': Look('broad', 'crop', 'ash', 4, 'trim', expression='steady', nose='bridge'),
    'Tender': Look('square', 'bob', 'ink', 0, expression='calm', nose='bridge'),
    'Naturalist': Look('broad', 'twists', 'wine', 3, expression='bright'),
}
