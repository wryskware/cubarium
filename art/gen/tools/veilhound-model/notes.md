# Veilhound · Round 5

The young standing head matches round 3 voxel for voxel, including material and bone. The cyan snout projects beyond the smaller, two-lobed veil. The round magenta eyes have their original highlight and no dark socket outline. The three-lobe switch also builds. Side, oblique, elevated and centered front panels show the restored head on the picture-A stance. The elder retains the long throat and chest locks, the forelimb fringe, low dark paws and pale claws.

## Mirror check
Each entry gives differing world positions for occupancy / material / material or mirrored bone. Both members of a mismatching pair count. The set includes every head, veil and lip bone, including head-owned beard. The middle plane is z = 0 m. At cell centers the mirror maps z index to −1−z. Opposite lip and veil owners exchange names.
| Veilhound model | Round 3 | Round 4 | Round 5 |
|---|---:|---:|---:|
| Young standing | 0 / 0 / 0 | 14,476 / 16,908 / 17,618 | 0 / 0 / 0 |
| Young upright | 0 / 26 / 74 | 19,236 / 20,992 / 22,556 | 0 / 0 / 0 |
| Old standing | 170 / 530 / 530 | 15,080 / 17,962 / 18,672 | 0 / 0 / 0 |
| Old upright | 98 / 462 / 510 | 19,630 / 21,762 / 23,326 | 0 / 0 / 0 |
| Young standing, mouth open | 162 / 300 / 300 | 14,458 / 16,850 / 17,474 | 162 / 300 / 300 |

Round 4 rotated the standing right main lobe +3° about Y and −3° about Z, and the left 0° and +1°. Leveling just those two bones gives zero occupancy and material differences. Four same-colour overlap positions retain a bone-only tie from draw order. The eyes and smaller petals had asymmetric coverage under the posed hood. The comparison front camera was centered. The face-sheet crop followed the head bounds 7.8125 mm to the right. All round 5 front renders use yaw 90°, elevation 2°, with camera and view direction exactly on the body’s middle plane.
The owner chose a single golden-angle tooth spiral. In round 5 it accounts for all 300 differing open-mouth material positions, including 162 positions where a tooth faces air. Tooth, lining and throat at the opposite positions account for the rest. Across all five models, every protected mouth voxel and bone matches round 3. The open sample has 176 tooth, 501 lining, 264 throat and 1,842 cyan cells, with 2,249 protected air cells clear. Closed cyan counts are 3,528 standing and 3,498 upright, plus six seam cells each.

## Fit to artwork
Each pair below gives silhouette IoU / mean projected landmark error in cm. All three rounds use the same registered camera, pixel scale and landmark set in each row. For the body alone, one shared rectangle covers the projected heads and painted head landmarks in all three rounds. The other 28 landmarks measure the torso, tail and limbs. Side A excludes the painted seventh limb.
| Registered view | Round 3 | Round 4 | Round 5 |
|---|---:|---:|---:|
| Standing A, body alone | .83211 / 4.32 | .86859 / 3.37 | .86859 / 3.37 |
| Upright, body alone | .83249 / 4.16 | .83249 / 4.16 | .83249 / 4.16 |
| Standing A, whole animal | .83918 / 4.74 | .87086 / 4.05 | .86843 / 3.93 |
| Upright, whole animal | .81246 / 4.60 | .80837 / 5.01 | .81246 / 4.60 |
| Head, seven-view mean | .60247 / 7.55 | .73995 / 5.53 | .60247 / 7.55 |

Round 5 equals round 3 in each head view. IoU / cm by view are side A .545 / 7.32, artbook .596 / 8.97, elevated A .596 / 7.27, elevated B .639 / 5.79, closed T2 .694 / 8.51, closed T1 .699 / 8.65 and upright A .448 / 6.33. The largest head residual is the central veil gap in elevated A, 27.28 cm. The far veil tip is the largest whole-animal residual standing and upright, 14.47 and 18.36 cm. The artwork carries the upright head on a longer neck. The front is derived from the accepted oblique views.

## Join, choices and verification
The original head sits on the shared skull pivot at (0.655, 0.723, 0) m. It touches the neck across 1,622 voxel faces standing and 1,006 upright in the young adult. Both poses form one face-connected piece. Outside the combined round 4 and 5 head region every model matches round 4 in material and owner, apart from 44 upright elder neck-fur cells cleared beside the cyan muzzle.
For bilateral ties, the veil plate rooted on the voxel’s side owns the overlap. This changes 37 upright young voxel assignments from round 3. The beard mirrors round 4’s right-side chin locks, including colour, with paired trimming where they meet the staggered ruff. The fur preserves the air immediately touching the bare cyan surface. Every previously exposed cyan face stays exposed. The elder shows 94 additional cyan faces standing and 42 upright. The young muzzle exposure matches round 3 exactly. The face-sheet game crop uses the inherited 38° turn and 45° elevation at 64 px/m, with an adjacent label and an ×8 pixel enlargement.
Pitch is 7.8125 mm (125 mm ÷ 16). Young standing spans 282 × 122 × 70 cells, or 2.203 × 0.953 × 0.547 m. Young upright spans 260 × 199 × 70, or 2.031 × 1.555 × 0.547 m. Axes are length, height, width. The midbody back is 0.70 m high. The young standing and upright models have 395,220 and 439,218 occupied voxels respectively.
All five models share round 4’s 62 names, parents and rest pivots. The optional third lobe uses bone 63. Bone grids, pitch, origins, joint coordinates and rigid transforms are in the five NPZ files. Counts per bone and both poses’ angles are in `fit/rig.json`. The read-only rig tool accepted both ages and built 12 clips per age. The young round trip preserved triangle topology, colours, joints and weights. The numerical checks are in `fit/veilhound-rig-check.json`.
Existing verifier output — “Five exact mesh/grid matches. Six planted paws standing, four upright. Protected mouth voxels match.”
From the live root beside the frozen rounds, run `timeout 270 ./run.sh`. Each build and headless render batch has its own timeout. The per-view overlays, scores, join counts and symmetry breakdowns are in `fit/`. The frozen round 5 handoff contains the five model pairs, seven sheets, build and measurement sources, and this record.
