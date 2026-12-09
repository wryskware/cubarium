"""Round 3 base bodies: anatomy judged per build, then pressed inside the dressed colonists where they are tight.

Coordinates: fine cells, forward x / up y / wearer's left z, in the build's own bind skeleton (rig.J).
Every number below is a full-size judgement in fine voxels (one is 3.90625 mm); radii are half-widths.
A body is a signed field (Volume, from round 1): torso sections, a neck, legs swept along hip-knee-ankle,
arms along their bones, round 2's hands and feet rescaled. Then `conform` (when given dressed models) poses
the field into each dressed colonist with the BODY-FIT solve and lifts it out wherever it would come within
MARGIN of the dressed surface in the open; loose clothing never reaches the anatomy, so it is untouched there.
"""
import numpy as np
from rig import J, NAMES, piv, handframe, DONOR
from sculpt import Volume

# Round 2's torso contours (cartographer frame), the reference the underwear rules were drawn on.
REF_MAN = [(104, 8), (110, 17), (117, 23), (124, 25), (132, 25.4), (141, 25.8), (149, 27.3), (158, 30.8),
           (168, 35.5), (177, 38.2), (184, 39.3), (188, 38.3), (191, 33), (194, 23), (197, 12.5)]
REF_WOMAN = [(102, 8), (107, 18), (112, 26.2), (117, 31.6), (123, 34.8), (128, 33.6), (133, 30.2), (139, 24.6),
             (145, 20.3), (150, 20.4), (155, 22), (161, 24.1), (166, 25.4), (171, 26.5), (175, 27.1), (180, 27.3),
             (185, 27.5), (189, 26.0), (192, 20), (195, 12), (197, 8)]
REF_LANDMARKS = [0, 36.6, 81.1, 104, 119.5, 145, 186.6, 197]  # ground ankle knee crotch hip waist shoulder neck-base

BUILDS = {
    # The man: round 3's broad man, now with no dressed colonist pressing on him (the cartographer's pack had
    # dented his shoulder caps and the top of his back), on the symmetric skeleton (skeleton4.py). A strong build:
    # deep chest, broad back, a clear V to the waist.
    'man': dict(
        donor='man', woman=False,
        landmarks=[0, 36.6, 79.8, 104, 119.5, 145, 186.4, 197],
        # height, fore centre, half-depth, half-width
        torso=[(103, -2.5, 5, 8), (108, -2.5, 11, 16), (114, -3, 14.5, 22), (121, -2.5, 15.5, 24.5),
               (128, -1.5, 14.5, 24.5), (136, -.8, 13.8, 24), (144, -.5, 13.8, 24.2), (152, -.5, 14.8, 25.8),
               (160, -1, 16.2, 28.2), (168, -1.5, 17.5, 30.5), (176, -2.2, 17.8, 32), (183, -2.8, 16.8, 31.5),
               (188, -3.2, 15.4, 31.5), (191, -2.8, 13.8, 29.5), (194, -1.9, 11.7, 24), (197, -.4, 9.8, 15.5),
               (199, .6, 8.6, 10)],   # top rows widened: the trapezius slopes straight into the deltoid cap
        torso_z=lambda y: 0 * y, power=2.25,
        neck=[(189, -.7, 0, 10.5, 11.8), (195, .2, 0, 9.8, 11.0), (201, 2.4, 0, 8.4, 10.3),
              (205, 2.8, 0, 7.6, 9.2), (208, 2.2, 0, 6.3, 7.1)],
        # thigh top, knee, calf, ankle (half-depths); thigh pulled in at the top
        leg=dict(t=14, k=9, c=10.3, a=5.5, thigh_in=0, knock=0),
        shoulder=(1.0, 0, 1.0),   # shoulder root moved (forward, up, out)
        arm=1.0, hand=.92, foot=dict(length=.98, breadth=1.0, out=2.0),
        # forearm: station, forward offset, half-depth (fore-aft), half-width; the wrist about 6.5 x 5.5
        lower=[(-.18, 0, 3.4, 4.0), (-.07, 0, 5.3, 5.5), (.1, .2, 6.0, 6.1), (.28, .4, 5.8, 5.6), (.5, .3, 4.9, 4.5),
               (.7, .1, 3.9, 3.4), (.86, 0, 3.1, 2.7), (.97, 0, 2.95, 2.45), (1.06, 0, 3.1, 2.6)],
    ),
    # The woman, on round 3's averaged botanist / redsun skeleton stood upright (skeleton4.py). Slim, a little
    # fuller than round 3 through the hips, seat, thighs, upper arms and bust.
    'woman': dict(
        donor='woman', woman=True,
        landmarks=[0, 26, 78.5, 115, 129.5, 150, 185, 198],
        # Round 3's rows moved 4 forward under the head, then: seat rounder (the back of 117-134 out 1.5-3, so
        # the small of the back curves in 7 cells from the seat), hips 2 wider each side, bust 1.2 further forward.
        torso=[(113, -.5, 5.5, 8.5), (117, -1.5, 11.5, 17.5), (122, -2.5, 15, 24.5), (128, -2.6, 15.2, 26),
               (134, -1.6, 13.8, 24), (140, -.3, 12, 21), (146, .4, 11.3, 18.6), (151, .6, 11.6, 18.8),
               (156, .9, 12.8, 19.8), (162, 1.6, 15.0, 21.6), (167, 2.2, 16.8, 23.2), (172, 2.0, 17.0, 23.9),
               (177, 1.0, 15.4, 24.4), (182, -.4, 13.2, 24.4), (187, -.8, 11.8, 24), (190, -.6, 10.4, 22.8),
               (193, .4, 9, 19.5), (196, 2, 7.6, 13.5), (198, 3.4, 7, 9)],   # trapezius into the cap, no saddle
        torso_z=lambda y: 0 * y, power=2.15,
        neck=[(190, 1.6, -.7, 8.1, 8.3), (195, 2.3, -.5, 7.0, 7.2), (202, 3.3, -.3, 6.4, 6.5),
              (207, 4.2, -.1, 5.1, 5.4)],
        leg=dict(t=14, k=7.9, c=8.8, a=4.8, thigh_in=2.5, knock=1.2),
        shoulder=(1.0, -1, .4),
        arm=.74, hand=.84, foot=dict(length=.82, breadth=.85, out=1.2),
        lower=[(-.18, 0, 2.6, 3.0), (-.07, 0, 4.1, 4.2), (.1, .15, 4.6, 4.7), (.28, .3, 4.5, 4.4), (.5, .2, 3.9, 3.6),
               (.7, .1, 3.2, 3.0), (.86, 0, 2.8, 2.6), (.97, 0, 2.7, 2.5), (1.06, 0, 2.85, 2.6)],
    ),
}

# Upper arm and forearm profiles at full (broad) size: station along the bone, forward offset, radii.
UPPER = [(-.16, 0, 2, 2), (-.11, 0, 6.5, 7), (-.03, 0, 9.4, 9.6), (.12, .3, 9.9, 9.8), (.26, .5, 9.0, 8.6),
         (.45, .9, 8.6, 8.0), (.65, .7, 7.6, 7.2), (.82, 0, 6.6, 6.2), (.97, -.3, 6.6, 6.4), (1.08, 0, 5.6, 5.4),
         (1.14, 0, 3.2, 3.6)]
LOWER = [(-.18, 0, 3.4, 4.2), (-.07, 0, 5.8, 5.8), (.1, .1, 6.6, 6.8), (.28, .4, 6.5, 6.4), (.5, .3, 5.8, 5.4),
         (.7, .1, 5.0, 4.6), (.9, 0, 4.2, 4.0), (1.08, 0, 4.0, 3.8)]


def landmark_maps(P):
    ref, own = REF_LANDMARKS, P['landmarks']
    return (lambda y: np.interp(y, ref, own)), (lambda y: np.interp(y, own, ref))


def trunk_splits():
    return J[NAMES.index('spine')][1] + 1, J[NAMES.index('chest')][1] - 4


def field(build, adj=None):
    """The anatomical body as a Volume (signed field and owner), before conforming.

    adj (from make3's refit) narrows rows (never by more than 40 % of a radius, 45 % on the arms) where the dressed colonists are tight, keeping each section smooth:
    torso {row: (front, back, side)}, leg {row: (fore, back, inner, outer)}, upper / lower {station: radial},
    all in cells taken off that side (arms per side: 'upper.R' etc). v.meta records the rows actually built."""
    P = BUILDS[build]
    adj = adj or {}
    v = Volume(hi=(68, 216, 70))
    v.meta = {'legs': {}, 'arms': {}}
    tz = P['torso_z']
    rows = []
    for i, (y, x, rx, rz) in enumerate(P['torso']):
        f, b, sd = [min(w, .4 * r) for w, r in zip(adj.get('torso', {}).get(i, (0, 0, 0)), (rx, rx, rz))]
        rows.append((y, x + (b - f) / 2, tz(y), max(rx - (f + b) / 2, 2), max(rz - sd, 2)))
    v.meta['torso'] = rows
    v.section(rows, 'chest', P['power'], 2.0)
    v.section(P['neck'], 'neck', 2.05, 2.1)
    L = P['leg']
    for s, sign in [('R', -1), ('L', 1)]:
        hip, knee, ankle = [piv('leg.' + part + '.' + s) for part in ('upper', 'lower', 'foot')]
        hy, ky = hip[1], knee[1]
        def centre(y):
            return [np.interp(y, [ankle[1], ky, hy], [ankle[i], knee[i], hip[i]]) for i in (0, 2)]
        t, k, c, a = L['t'], L['k'], L['c'], L['a']
        low = lambda f: 13 + f * (ky - 13)
        up = lambda f: ky + f * (hy - ky)
        # height, forward offset, half-depth, half-width
        rows = [(7, 0, a, a), (12, .5, a * 1.2, a * 1.1), (18, .3, a * 1.08, a * 1.02), (24, 0, a * 1.02, a * .98),
                (low(.3), -.5, c * .72, c * .7), (low(.5), -1.6, c * .9, c * .84), (low(.64), -2.2, c, c * .9),
                (low(.78), -1.6, c * .94, c * .84), (low(.9), -.2, c * .82, c * .78),
                (ky, 1.2, k, k * .97), (ky + 5, 1.6, k * 1.06, k * 1.03),
                (up(.3), 1.5, t * .76, t * .7), (up(.55), 1.1, t * .88, t * .8), (up(.8), .2, t * .97, t * .88),
                (hy - 3, -1, t, t * .9), (hy + 3, -2, t * .9, t * .8), (hy + 8, -2, t * .6, t * .6),
                (hy + 11, -1.6, t * .3, t * .36)]
        leg = []
        for i, (y, xf, rx, rz) in enumerate(rows):
            x, z = centre(y)
            # Pull the thigh top toward the midline (hip joints sit wide on these skeletons); knees slightly in.
            inward = L['thigh_in'] * np.clip((y - ky) / (hy - ky), 0, 1) + L['knock'] * np.exp(-((y - ky) / 18) ** 2)
            fo, ba, inn, out = [min(w, .4 * r) for w, r in zip(adj.get('leg', {}).get(i, (0, 0, 0, 0)), (rx, rx, rz, rz))]
            leg.append((y, x + xf + (ba - fo) / 2, z - sign * inward + sign * (inn - out) / 2,
                        max(rx - (fo + ba) / 2, 2), max(rz - (inn + out) / 2, 2)))
        v.meta['legs'][s] = leg
        v.section(leg, 'leg.upper.' + s, 2.05, 2.3)
        foot(v, s, sign, ankle, P['foot'])
        arm(v, s, sign, P, adj)
    return v


def foot(v, s, sign, ankle, F):
    # Round 2's heel, arch, metatarsal pad and grouped toes, rescaled to fit inside the shoe.
    x, z = ankle[[0, 2]]
    z = z + sign * F['out']
    length, breadth = F['length'], F['breadth']
    rows = [(-9, 0, 0, 3, 3), (-7, 0, 0, 6.2, 5.6), (-3, 1, 0, 7.3, 6.9), (2, 1, 0, 7.7, 7.1),
            (7, 1, 0, 6.5, 6.8), (12, .4, -.3, 5.1, 7.6), (17, 0, -.4, 4.25, 8.65),
            (20, -.05, -.7, 3.6, 8.2), (22, -.3, -.75, 3.05, 7.2), (24, -.5, -1.2, 2.5, 5.3)]
    frame = np.array([[0, 1, 0], [1, 0, 0], [0, 0, sign]])
    h = min(1, (length + 1) / 2)  # instep height follows foot size, a little
    v.tube(np.array([x, 3.4, z]), frame, [(t * length, hh * h, o * breadth, rh * h, rz * breadth)
                                          for t, hh, o, rh, rz in rows], 'leg.foot.' + s, 2.2, 2.25)
    for lateral, end, radius in [(-5.5, 29.5, 3.15), (-1.25, 29.0, 2.10), (2.0, 27.3, 1.85),
                                 (4.9, 25.6, 1.64), (7.1, 23.5, 1.42)]:
        v.tube(np.array([x, 2.8, z + sign * lateral * breadth]), frame,
               [(18 * length, 0, 0, 2.9 * h, radius * breadth), ((end - 3) * length, .2, 0, 2.9 * h, radius * breadth),
                ((end - 1) * length, -.15, 0, 2.3 * h, radius * .79 * breadth),
                (end * length, -.45, 0, 1.25 * h, radius * .49 * breadth)], 'leg.foot.' + s, .65)
    sl, (fx, fy, fz) = v.region([x - 6, 0, z - 11], [x + 18, 6, z + 11])
    arch = 3.6 * h * np.maximum(0, 1 - ((fx - x - 6 * length) / (11 * length)) ** 2) * np.clip((3.8 - sign * (fz - z)) / 7, 0, 1)
    v.field[sl] = np.maximum(v.field[sl], arch - fy)


def arm(v, s, sign, P, adj):
    a, b, c = [piv('arm.' + part + '.' + s) for part in ('upper', 'lower', 'hand')]
    fx, fy, fz = P['shoulder']
    a = a + np.array([fx, fy, sign * fz])
    b = b + np.array([.6, 0, sign * fz / 2])
    def rows(profile, scale, key, start, end):
        # Per station: (fore, back, inner, outer) cells taken off, each at most 45 % of its radius; the section
        # shrinks and its centre moves off the bone toward the room, so the arm follows a sleeve that does not
        # sit centred on the dressed skeleton's bone.
        fwd, side, out_sign = arm_frame(start, end, sign)
        d = adj.get(key + '.' + s, {})
        out = []
        for i, (u, x, rx, rz) in enumerate(profile):
            rx, rz = rx * scale, rz * scale
            fo, ba, inn, ou = [min(w, .45 * r) for w, r in zip(d.get(i, (0, 0, 0, 0)), (rx, rx, rz, rz))]
            out.append((u, x + (ba - fo) / 2, out_sign * (inn - ou) / 2, rx - (fo + ba) / 2, rz - (inn + ou) / 2))
        return out
    up, lowr = rows(UPPER, P['arm'], 'upper', a, b), rows([(u, x, rx, rz) for u, x, rx, rz in P['lower']], 1.0, 'lower', b, c)
    v.meta['arms'][s] = (a, b, c, up, lowr)
    for start, end, prof, bone in ((a, b, up, 'arm.upper.' + s), (b, c, lowr, 'arm.lower.' + s)):
        fwd, side, _ = arm_frame(start, end, sign)
        L = np.linalg.norm(end - start)
        frame = np.stack([fwd, (end - start) / L, side], axis=1)
        # Round 4: the upper arm joins the trunk with a wider blend (2.6), so the back of the shoulder and the
        # armpit fold run smoothly into the back and chest instead of meeting in a groove.
        v.tube(start, frame, [(u * L, x, z, rx, rz) for u, x, z, rx, rz in prof], bone,
               2.6 if bone.startswith('arm.upper') else 1.6)
    frame = handframe(s)
    owner = 'arm.hand.' + s
    hs = P['hand']
    # Round 4: the hand is round 2's, its breadth (fore-aft as it hangs) taken to .78 and its thickness to .85,
    # so the palm is about 1.6 wrists across with the thumb; its root starts at the wrist's own section.
    lx, wx, bf, tf = 1.10 * hs, 1.14 * hs, .78, .85
    def hand(rows, blend=1.2):
        v.tube(c, frame, [(t * lx, x * wx * bf, z * tf, rx * wx * bf, rz * wx * tf) for t, x, z, rx, rz in rows],
               owner, blend)
    wx_, wz_ = P['lower'][-1][2] / (wx * bf), P['lower'][-1][3] / (wx * tf)
    hand([(-2 / lx, 0, 0, wx_, wz_), (1.5 / lx, 0, 0, wx_ * 1.15, wz_ * 1.1), (4, .3, 0, 6.3, 4.15),
          (8, 0, 0, 7, 4), (11, -.3, -.3, 6.7, 3.5), (14, -.7, -.6, 6.15, 2.7),
          (16, -1, -.8, 4.8, 2.1)])
    for x, end in [(3.8, 20.2), (.7, 21.7), (-2.5, 20.3), (-5.3, 17.8)]:
        hand([(10, x, 0, 2.2, 2.8), (14, x, -.65, 2.25, 2.7),
              (end - 2.2, x + .2, -1.65, 1.95, 2.2), (end, x + .3, -2.15, 1.0, 1.3)], .7)
    hand([(3, 3.6, -1.2, 2.5, 2.7), (6, 5.7, -1.65, 3.3, 3.1), (9, 7.5, -2.35, 2.8, 2.8),
          (12, 8.65, -3.2, 2.35, 2.45), (14.1, 8.4, -3.7, 1.65, 1.7)], .8)


def arm_frame(start, end, sign):
    """Volume.segment's frame: forward, and sideways; out_sign makes +sideways point away from the body."""
    d = (end - start) / np.linalg.norm(end - start)
    fwd = np.array([1., 0, 0]) - d * d[0]; fwd /= np.linalg.norm(fwd)
    side = np.cross(d, fwd); side /= np.linalg.norm(side)
    return fwd, side, sign * np.sign(side[2])


def labels(owner, ys):
    """Final bone per cell from the primitive owner: trunk split by height, legs into shin and foot."""
    bone = owner.copy()
    s1, s2 = trunk_splits()
    trunk = bone == NAMES.index('chest')
    bone[trunk & (ys < s1)] = NAMES.index('pelvis')
    bone[trunk & (ys >= s1) & (ys < s2)] = NAMES.index('spine')
    for s in ('R', 'L'):
        h, k, f = [NAMES.index('leg.' + n + '.' + s) for n in ('upper', 'lower', 'foot')]
        leg = owner == h
        bone[leg & (ys < J[k][1])] = k
        bone[leg & (ys < 15.5)] = f
    return bone


def finish(build, v):
    """Threshold, label bones, paint underwear; returns material, bone, lo, surface count."""
    P = BUILDS[build]
    occ = v.field <= 0
    coords = np.ogrid[tuple(slice(a, b) for a, b in zip(v.lo, v.hi))]
    x, y, z = [n + .5 for n in coords]
    yy = np.broadcast_to(y, occ.shape)
    bone = np.where(occ, labels(v.owner, yy), 255).astype('u1')
    trunk = np.isin(bone, [NAMES.index(n) for n in ('pelvis', 'spine', 'chest')])
    legs = np.isin(bone, [NAMES.index('leg.' + n + '.' + s) for n in ('upper', 'lower') for s in 'RL'])
    padded = np.pad(occ, 1)
    interior = occ.copy()
    for axis in range(3):
        for side in (0, 2):
            sl = [slice(1, -1)] * 3
            sl[axis] = slice(side, side + occ.shape[axis])
            interior &= padded[tuple(sl)]
    skin = np.where(occ, 1, 0).astype('u1')
    # The underwear rules are round 2's, drawn on the reference contour: heights map landmark to landmark,
    # sideways distance by the ratio of this build's torso half-width to the reference's.
    Y, Yc = landmark_maps(P)
    yr = Yc(y)
    ref = np.array(REF_WOMAN if P['woman'] else REF_MAN)
    own = np.array([(r[0], r[3]) for r in P['torso']])
    ratio = np.interp(yr, ref[:, 0], ref[:, 1]) / np.interp(y, own[:, 0], own[:, 1])
    # Fore-aft distances are taken from this build's torso centre line (the reference's sat near x = 0).
    rel = x - np.interp(y, [r[0] for r in P['torso']], [r[1] for r in P['torso']])
    shade = ((yr > 195) & (rel < -.9)) | ((y < 5) & (x < 6 + 6.4 + J[NAMES.index('leg.foot.R')][0])) | \
            ((yr > 112) & (yr < 119) & (abs(z) < 7) & (rel < -5))
    skin[occ & shade] = 2
    outer = occ & ~interior
    lateral = abs(z - P['torso_z'](y)) * ratio
    neckline = 178.4 + np.clip((1 - rel / 12) * .5, 0, 1) * 6.1 + 16 * np.clip(lateral / 15.8, 0, 1) ** 2
    armhole = np.interp(yr, [157, 165, 171, 179, 188, 196], [44, 33.5, 28, 23.8, 22, 18])
    if not P['woman']:
        armhole = armhole + np.interp(yr, [158, 174, 190], [0, 7.5, 5.0])
    vest = (yr >= 137.5) & (yr < neckline) & (lateral < armhole)
    vest &= trunk | ((yr > 177) & (lateral < 25))
    shorts = (yr >= 99.5 + 1.6 * np.clip((abs(z) - 12) / 14, -1, 1)) & (yr < 134.5) & (trunk | legs)
    skin[outer & (vest | shorts)] = 3
    assert not np.any((skin == 3) & interior)
    at = np.nonzero(occ)
    box = tuple(slice(n.min(), n.max() + 1) for n in at)
    lo = v.lo + np.array([i.start for i in box])
    return skin[box].copy(), bone[box].copy(), lo, int(outer.sum())
