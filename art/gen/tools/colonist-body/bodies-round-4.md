# Colonist base bodies, round 4

Two bodies, built as anatomy alone. No dressed colonist narrows or dents them. Numbers are fine voxels
(3.90625 mm). A figure is 256 tall with the head; the body files end at the neck.

| Body | Shoulders | Chest | Waist | Hips | Chest depth | Crotch | Upper arm | Forearm | Wrist | Thigh | Calf | Hand (wrist to tip, palm) | Foot |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---|---:|---:|---|---|
| `colonist-body-man-4` | 86 | 64 | 48 | 54 | 36 | 103 | 18 | 12 | 6 x 6 | 27 | 20 | 22, 15 x 8 | 38 x 17 |
| `colonist-body-woman-4` | 64 | 48 | 38 | 54 | 34 | 113 | 13 | 10 | 6 x 5 | 26 | 17 | 20, 14 x 7 | 31 x 15 |
| round 3 broad man | 83 | 61 | 48 | 54 | 36 | 106 | 18 | 14 | 8 x 9 | 26 | 20 | 24 | 37 x 18 |
| round 3 woman | 60 | 43 | 34 | 50 | 33 | 113 | 10 | 10 | 4 x 3 | 21 | 17 | 18 | 28 x 15 |

The measures are the same as round 3's (`make4.py measure`, `work/measure-*.json`). Shoulders are taken over the
deltoids. Chest is the torso alone. Hips include the thighs. Limbs give the larger of depth and width at the
thickest section. Wrist is the narrowest forearm section in its last 40 %, given fore-aft x across.

## What I judged

- **One man, from the broad man.** Round 3's dents in his shoulder caps and the top of his back came from the
  refit pressing him into the cartographer's pack. Round 4 drops the refit entirely. The raw anatomy still had a
  3-cell saddle between the trapezius and the deltoid cap, and a 2-cell groove where the back of the arm met the
  back. Two changes remove them: the top torso rows (188-199) are widened so the trapezius slopes straight from
  the neck into the cap, and the upper arm joins the trunk with a wider blend (2.6). The top line now falls
  199.5 / 197.5 / 195.5 / 194.5 / 193.5 from the neck outward, with one 1-cell step at the acromion.
- **Symmetric skeleton** (`skeleton4.py`). The cartographer's rig was lopsided: the neck sat at z 2.4, the right
  knee 2.5 cells higher than the left, the feet splayed unevenly, and the left arm was raised for the slate. Both
  sides are now the mean of left and right, mirrored, and both arms are the right arm. The stand-in head moves
  2 cells to his right to match (`head_offset_cells` in the bone file; verify and studio carry it).
- **Forearms longer.** The man's goes from 23 to 28 and the woman's from 23 to 27; her upper arm goes from 42
  to 43. In the rest pose the wrists now hang a little above the crotch and the fingertips reach mid-thigh. In
  round 3 the hands hung at the hip, a stylisation the dressed colonists share and their clothes hid.
- **Wrists about 6.** The forearms taper from a 12 (man) or 10 (woman) muscle belly below the elbow to 6 at the
  wrist. Round 2's hands were 2.5 wrists across, mittens on a 6 wrist. Their breadth is now .78 of what it was
  and their thickness .85. The hand starts from the wrist's own section and widens into the palm, so the joint
  has no shelf or crease. The woman's hand scale goes from .74 to .84 (hers were small for an adult). The
  hand sockets are unchanged, and the socket-in-palm check passes.
- **Woman: her posture.** What was wrong: seen from the side, her trunk sat 4-5 cells behind the line through
  her ear and her arches. Her shoulder joints, hips and chest were back over her heels, and her neck came up
  from the front of her chest, so her head jutted forward of her shoulders. It was a sway posture: head
  forward, body back.
  What I changed: the trunk joints (pelvis, spine, chest, shoulders, hips) and the torso sections moved 4 cells
  forward and the knees 2. The ankles, feet, neck and head pivots stayed (the drawn head and hair sit on her
  unmoved). Ear (x about -0.5), shoulder joint (-1), hip joint (0) and knee (-1.5) now stack on one plumb line,
  5 cells ahead of the ankle pivot and 36 % of the foot's length from the heel. The neck rises from the top of
  her trunk, not from in front of it. The body's mass centre is at x -0.6; round 3's was -3.7.
- **Woman: a little fuller.** Seat: the back of rows 117-134 is out 1.5-3 cells, so the small of the back curves
  7 cells in from the seat (round 3's refit had flattened it). Hips: rows 117-140 are 1-2 wider each side, the
  thighs 14 (was 13), and the thigh tops pulled in less. Bust: 1.2 further forward. Upper arm: .74 of the man's
  (was .66). Her shoulder roots come in 0.8 so the shoulders (64) stay in proportion to the hips (54). The
  waist is 38 (34 before; round 3's cinch came from the dressed models).
- **Kept:** the 21 joint names, parents and hold sockets; the rest and walk clips (verify measures the planted
  foot at 1.000 m/s on both bodies); vest and shorts as paint; the Light / Medium / Deep palette; the stand-in
  head and crop; the drawn botanist head and hair.

Invented here: the symmetric man's skeleton, the longer forearms and the woman's moved trunk joints, every changed
torso, forearm and hand number above, the 2.6 shoulder blend, the hand breadth and thickness factors, and the
man's 2-cell head offset.

## Fit against the dressed colonists, as information only

This is round 3's BODY-FIT method (`fit3.py`). It counts body cells outside the dressed model's surface in the
open, then hands and cells hidden under a cape, coat or pack (`work/fit-*.json`, `work/fit-*.log`):
cartographer / man-4: 1,595 out in the open (upper arm 1,287, forearm 182, shin 73, torso 53), 582 at the hands,
9,828 under the coat or pack. Botanist / woman-4: 3,980 in the open (upper arm 1,950, thigh 1,274, torso 542,
foot 182), 1,237 at the hands. Redsun / woman-4: 2,756 in the open (upper arm 2,159, thigh 272, torso 174),
259 at the hands. The fitted sleeves, the botanist's mid-stride trousers and the shoes are now too tight for the
bodies; those clothes are to be remade over them. Round 3 had 0 out in the open on every model.

## Sheet

`colonist-bodies-sheet-4.png` shows, for each body, the front, side, back and three-quarter views with round 3
beside round 4, and round 3's and round 4's measures. Below that: the game camera at 4x and 8x (round 3 and
round 4), the skin palette on both bodies, and a close row. The close row shows the man's shoulders from behind
at three-quarter (round 3 and round 4) and the wrists from the front (round 3 and round 4) and from the side
(round 4), for both bodies.

## Rebuild

From this folder: `sh rebuild-4.sh`. Each step is a labd quick job through `q.sh`, about 3 minutes in all.
- `skeleton4.py` writes both skeletons.
- `stage-build.sh man woman` builds with `make4.py` (anatomy from `lib/sculpt4.py`, `BUILDS`), verifies with
  `lib/verify.py`, and measures the fit with `fit3.py`.
- `stage-render.sh ...` renders in background Blender with `lib/studio4.py`, including the `close` and `tones`
  modes; `r3-*` names render round 3's files.
- `sheet4.py` composes the sheet.

Round 3's views and game renders are copied into `work/renders` as `r3-*`.
