"""Round 4 bind skeletons, in fine cells (forward x, up y, wearer's left z): how skeleton-man.json and
skeleton-woman.json were made, from round 1's cartographer rig and round 3's woman (workshop files, RUNS and R3
below; run it only to remake them). The joint names, parents and the four prop bones are kept as they were.

Man: the cartographer's (round 1) skeleton made left-right symmetric about z = 0. His right arm is used for both
(the left was raised to hold the slate); hips, knees and ankles are the mean of the two sides (his right knee sat
2.5 higher and his feet were splayed unevenly). Neck and head pivots move from z = 2.4 to 0, so the stand-in head
is moved 2 cells to his right (verify.py and studio4.py carry the offset). The forearm is lengthened from 23 to 28:
in the rest pose the wrist then hangs at 111, about crotch height (106) plus a little, and the fingertips reach
mid-thigh, as on an adult; at 23 the hands hung high, a stylisation the coat hid.

Woman: round 3's (the botanist's and redsun's joints averaged and made symmetric), standing upright. Round 3 had
her trunk 4 to 5 cells behind the line through her ear (x about 0, the drawn head's ear) and her arches: from the
side her head and neck jutted forward of her shoulders while her hips and chest sat back over her heels. The trunk
joints (pelvis, spine, chest, shoulders, hips) move 4 cells forward and the knees 2, so ear, shoulder joint, hip
joint and the front of the ankle stack on one plumb line about 5 cells ahead of the ankle pivot (40 % of the foot's
length from the heel). Neck and head pivots stay the botanist's, so the drawn head and hair sit on her unmoved.
The forearm goes from 23 to 27 and the upper arm from 42 to 43 for the same reason as the man's.
"""
import json
from pathlib import Path
import numpy as np
HERE = Path(__file__).resolve().parent
RUNS = Path('/home/wrysk/wryskware/cubarium/art/gen/runs/colonist-model-2026-12-07')
R3 = Path('/build/scratch/BODY-ART/round-3/work/woman-skeleton.npz')


def unit(v):
    v = np.asarray(v, float); return v / np.linalg.norm(v)


def save(stem, src, J):
    names = [str(n) for n in src['names']]
    doc = dict(about=f"The {stem}'s bind skeleton (skeleton.py, round 4): joint positions in metres, forward x, up y, "
                     "wearer's left z.",
               voxel_m=float(src['voxel_m']), names=names, parents=[int(p) for p in src['parents']],
               joints_m=[[float(v) for v in j] for j in J / 256])
    (HERE / f'skeleton-{stem}.json').write_text(json.dumps(doc, indent=1) + '\n')
    print(stem)
    for n in names:
        print(f'  {n:12s}', np.round(J[names.index(n)], 1))


def man():
    src = np.load(RUNS / 'round-1/cartographer-x32.bones.npz')
    names = [str(n) for n in src['names']]
    J = src['joints_m'] * 256
    g = lambda n: J[names.index(n)].copy()
    W = {}
    for n in ('pelvis', 'spine', 'chest', 'neck', 'head'):
        W[n] = g(n) * [1, 1, 0]
    sh = g('arm.upper.R'); el = g('arm.lower.R'); wr = g('arm.hand.R')
    sh = (sh + g('arm.upper.L') * [1, 1, -1]) / 2          # both shoulders sit level and mirrored
    el = sh + (el - g('arm.upper.R'))
    wr = el + 28 * unit(wr - g('arm.lower.R'))
    for s, k in (('R', 1), ('L', -1)):
        m = np.array([1, 1, k])
        W['arm.upper.' + s] = sh * m; W['arm.lower.' + s] = el * m; W['arm.hand.' + s] = wr * m
        for part in ('upper', 'lower', 'foot'):
            a, b = g(f'leg.{part}.R'), g(f'leg.{part}.L') * [1, 1, -1]
            W[f'leg.{part}.' + s] = (a + b) / 2 * m
    for n, v in W.items():
        J[names.index(n)] = v
    save('man', src, J)


def woman():
    src = np.load(R3)
    names = [str(n) for n in src['names']]
    J = src['joints_m'] * 256
    fwd = {'pelvis': 4, 'spine': 4, 'chest': 4, 'leg.upper': 4, 'leg.lower': 2}
    for n in names:
        key = n[:-2] if n[-2:] in ('.R', '.L') else n
        if key in fwd:
            J[names.index(n)] += [fwd[key], 0, 0]
    for s, k in (('R', -1), ('L', 1)):
        sh = np.array([-1, 187, 23 * k], float)
        el = sh + 43 * unit([-3, -40.4, 11.2 * k])
        wr = el + 27 * unit([1.0, -27.8, 8.1 * k])
        J[names.index('arm.upper.' + s)] = sh; J[names.index('arm.lower.' + s)] = el
        J[names.index('arm.hand.' + s)] = wr
    save('woman', src, J)


if __name__ == '__main__':
    man(); woman()
