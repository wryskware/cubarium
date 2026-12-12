---
design_status: leaning
last_reviewed: 2026-12-08
decision_refs: []
---

# Standing picks: species looks, models and fine models

Wrysk's picks for how the organisms and the colonists look and how they are modelled, moved from
`design/archive/direction-2026-12-08.md`; a leaning, like the rest of this page. Nothing here is decided by the ledger. How the game
looks is Wrysk's call: the art direction itself is `Cubarium_Art_Direction_v0.1.md` (summary in this folder's
`README.md`), and the older per-species designs are in the dossiers and design drafts beside this page. This page
holds the later picks, made on pictures and models.

## How picks are recorded and judged

- **The records**: the accepted pictures in `art/gen/artbook/`, the sign-off list `art/gen/SIGNOFF.md`, the
  colour source of truth `design/art-direction/species-colours-2026-09-24.md`, and the dossiers
  `design/art-direction/species-dossiers-2026-09-21.md`.
- **Image models only generate; Wrysk directs.**
- **Looks are judged at the game's own camera angle** (it opens at a 45 degree pitch), not from straight above:
  the game is almost never seen top-down.
- **Concept pictures have no outer glow and a transparent background.**

## Models in general

The picks on the coarse models (October 2026):

- **Size ladder A**, with the grazer 6 voxels long: `design/art-direction/organism-scale-and-roster-2026-09-21.md`.
- **Animals are rigged with bones and turned cubes**, for which Minecraft is the precedent.

## Fine models

The fine models are the detailed models drawn close up, on top of the coarse ones.

- **Fine models are demo assets.** Real 3D artists are likely needed in the end; until then these make demo
  assets.
- **Limbs articulate**: the pipeline takes rigged glTF, and a model is skinned to its rig, not re-voxelised live
  (the skinned look was better). Parts cannot be disjoint voxels moving any more.
- **Detail is a setting**, measured in 1080-reference pixels, and it is on by default in the app.
- **More organisms get fine models** (a leaning), by the frondgrazer route: the accepted artbook picture goes
  through a local image-to-mesh model, becomes fine voxels coloured from the art, and is rigged and skinned in the
  fine pass. Which generated mesh of each organism is used is Wrysk's pick from candidates
  (`art/gen/runs/org-fine-2026-11-27/`).
- **A drawn body is the simulation's body's size at every level of detail**, so the display represents the
  actual simulation. Small animals are harder to see this way: a known cost that may be revisited. Wrysk said it of the
  littershredder; the log read it as covering the frondgrazer, which had the same gap, and later animals.
- **One finest scale?** The fine models use 16, 32 and 64 fine voxels to a world voxel. Whether the game settles
  on one finest scale is open.

## The Veilhound

Its behaviour is in `design/veilhound.md`. The pictures are in `art/gen/runs/veilhound-art-2026-12-06/` (rounds
`r1`, `r2`, `r3`, `r3-elder`), the voxel models in `art/gen/runs/veilhound-model-2026-12-07/` (`round-1` to
`round-6`). The accepted artbook picture it started from: `art/gen/artbook/chorister.png`.

- **Appealing up close** (a leaning), the way big cats are: "omg lion tiger; is fren??". It came out of a little design
  rework of the artbook picture before the high-detail rigged model.
- **Body plan** (Wrysk's pick, on round 2's `r2/veilhound-r2-weapon-sheet.png`): all six feet are big paws with
  claws, as in W3 (a)'s side view. It stands upright like a meerkat, as in W4 (a)'s left view, when alert, when
  looking into the distance, and while fighting or showing aggression. The back paws are a little smaller than the
  front ones (as in round 3's first sheet, `r3/veilhound-r3-turnaround-sheet.png`): they are not the fighting limbs.
- **For the standing pose, Wrysk preferred the (a) (left seed) version** of round 3's two variants. Read as
  "Right side A", `r3/veilhound-r3-side-a.png`; a reading, since `r3/` also holds the upright side variants.
- **Front limbs slimmer** than the first voxel model's, which were far too muscular.
- **As tall as the pictures draw it** (the back about 0.70 m at this length), not the simulation's present 0.6 m;
  the shorter body reads as a lizard.
- **Dark low on the legs.** On every limb the dark sits low, close to the paw, not far up the leg; the front paws
  are dark again like the others ("maybe"). This replaces front limbs violet all the way to the paw.
- **The mouth**: a round mouth on a muzzle, as in the artbook picture, with teeth in a Fibonacci spiral down the
  throat: small grinding teeth that grow larger and outward into slicing teeth at the rim, constantly replaced.
  The teeth as built on the first voxel model are good (`round-1/per-world-16/veilhound-face-sheet.png`); the
  spiral teeth picked are T2 on `r2/veilhound-r2-mouth-sheet.png`.
- **No fangs showing.**
- **The head is round 3's model head**: its muzzle showing as much as there, its smaller veil, and no dark outline
  round the eyes (`round-3/veilhound-round-3-compare-sheet.png`; preferred over round 4's, which seemed
  maybe lopsided, `round-4/veilhound-round-4-compare-sheet.png`). The veil has two lobes, a leaning.
- **The elder's fur.** Older individuals grow a flare of fur, the colour of the underbelly, on the outer sides of
  the front limbs, from midway between shoulder and wrist, floofy and slightly tapered so it is longer toward the
  wrist: a sign of health and dominance. It is like a beard or a mane: more pronounced through adulthood, and
  maybe absent in adolescence and young adulthood. Beard-like hair under the chin and on the upper chest grows the
  same way, and the neck and chest mane is to be fuller than on round 3's model (Wrysk called it too light there).
  The arm fur follows round 3's own elder pictures (`r3/veilhound-r3-upright-elder-sheet.png`), not the second flare sheet
  (`r3-elder/veilhound-r3-elder-flare-sheet.png`).
- **The fur is a thick coat against the body, but floofy at the edges.** It is unsolved and parked: the model
  stays round 5 (round 3's head on round 4's body, with round 4's fur) for now, not accepted, only left as it is.
  `design/veilhound-fur-parked-2026-12-07.md`.
- **Model detail**: voxels of about 7.8 mm (a sixteenth of the 125 mm world voxel), with the fine pass's size
  limit widened; one axis is enough if widening all three is costly, since many models are long in one direction.
- **The rig and its clips** (rest, walk, run, graze, asleep, lie-down, get-up, upright, rise, settle, display,
  howl) are accepted for the game as they are. The rigs are game files in `assets/fine-rigs/veilhound/` (young,
  old).
- The howl and the display are separate clips (howl standing, display reared); a hound howls first, then
  displays (a leaning): `design/veilhound.md`, "Meetings between packs and the chase".

Ideas, not picks:

- Subtle body-colour variation between individuals, as the second flare sheet drew it, so individuals are
  recognisable.
- How strong the mane grows could vary by inheritance.
- The mane could be a male trait if the Veilhound ever has sexes; Wrysk is not sure they are needed for now.

## The bellwing

Its life is in `design/fauna.md`, "The bellwing".

- **Drawn smaller.** At 33 cm wide its drawn size gave it far too low a density, even for a body mostly of
  membranes (`/build/scratch/BIRD/models/compare/bird-models-compare.png`). Wrysk gave no number; the
  high-detail model was built to a working target of a bell about 10 cm across with vanes spanning 22 to 25 cm.
- **The wings should read as iridescent.**
- **The palette is redone, not lightened.** Lightening the old palette only desaturates it and greys it out. The
  siphon was always a bit too pale: the palette is balanced around a stronger siphon colour. The palettes:
  `/build/scratch/BIRD/models/bellwing/bellwing-palette-sheet.png`.
- **The body is cobalt; the lip's colour comes from diet only**, the way flamingos turn pink from what they eat;
  there are no inherited colour lines. With no pigment the lip is cyan, and cyan is only the look of no pigment
  (as veins look blue), not a pigment of its own. Pigment is a property of each nectar plant, so each bellwing
  carries the pigment of the nectar it drinks:
  - **Magenta from the bloomcrown**: a scale from cobalt with a cyan lip (no pigment) to cobalt with a magenta lip
    (full pigment).
  - **Amber from the lanternberry**: the clear amber, lip `#FFB341` (row 2a of
    `/build/scratch/BIRD/models/bellwing/bellwing-amber-sheet.png`). A part-fed animal never passes through a third
    colour: the cyan pales almost to white, then gold builds to amber (row 3 of
    `/build/scratch/BIRD/models/bellwing/bellwing-amber-pale-sheet.png`).
  - More pigment colours are wanted later. Which ones, and how fast the colour fades, are open.
- **The pigment shows as a blush** (the first row of `/build/scratch/BIRD/models/bellwing/bellwing-blush-sheet.png`):
  the lip, the underside, the band above the lip and the vane edges shift from cyan to the pigment's colour; the
  bell stays cobalt.
- **A landed bellwing is folded**: vanes down along the bell, sitting on the surface, with a short fold and unfold
  (pose A of `/build/scratch/BELLWING-PERCH/perch-sheet.png`; `[render.fine] bellwing_perch = "folded"`).
- **The model's siphon is left as built**, longer than the picture's. Its length is not a look Wrysk cares about; it can unfurl when feeding if it is
  ever rigged.
- **The wings read a little flat, like paddles**: a noted weakness, not being fixed now.
- **Pose models for the coarse bellwing are paused**, waiting on Wrysk's picks:
  `design/handoffs/bellwing-poses-2026-10-07.md`.

## The new bird, the skewgaze

Its life is in `design/fauna.md`, "The new bird, the skewgaze". The working plan for its art:
`design/bird-art-and-eco-balance-plan-2026-12-08.md`, "Bird art".

- **It should be blue with a warm accent**, pretty and decorated the way birds are.
- **Four legs and wings are acceptable** (there are many hexapods already), but the head should read as a bird's.
- **A somewhat bigger bird** is a leaning: the 3 to 5 voxel wingspan was never Wrysk's number.
- **The candidates.** The first concepts (`/build/scratch/BIRD/gpt/gpt-bird-sheet.png`, where B Frillray,
  C Slat-throat and D Hooktail were cute, and `/build/scratch/BIRD/gemini/gemini-bird-sheet.png`, where only A was
  okay) and the ten written looks of round 2 (`/build/scratch/BIRD/r2-gpt/`, `/build/scratch/BIRD/r2-gemini/`,
  shortlist `/build/scratch/BIRD/bird-shortlist-2026-12-04.png`) led to five voxel models
  (`/build/scratch/BIRD/models/bird-models-all-sheet.png`). Out: Back-pocket, Folded neck, Medallion-tail,
  Pod-cloak, Spoon tips, and Flag-hands' hand pads (flag hands make no biological sense unless used as
  semaphores). Peephole went on as the tail-pad, a solid tail pad carrying the accent
  (`/build/scratch/BIRD/r3/gpt-r3-tail-pad-sheet.png`). Four jay-size models are kept as other potential bird
  candidates, maybe recoloured or slightly changed: the tail-pad, Flag-hands without the hand pads and with the
  accent at the wingtips, Frillray, and Slat-throat (`art/gen/runs/bird-candidates-2026-12-04/`, untracked).
- **Slat-throat is the favourite**, not a final pick, for being "so endearingly derpy": keep its offset pupils and
  its tongue hanging out. Its name is skewgaze, for now, after those pupils; the name lists are in
  `/home/wrysk/.cache/codex-lane/cx-mxabqiyz5c1w/last.md` and `/home/wrysk/.cache/codex-lane/ag-mxabqj1g8e2k/last.md`.
- **The throat** is reworked from a perfect ball stuck on the front, probably in concept art before the model. It is one
  oblong piece, not a throat and a separate bib: a pronounced bulb whose fluff runs down the chest like a bib and
  tapers to a point into the body (concept G's shape in `/build/scratch/BIRD/r4/gpt-r6-slat-throat-oblong-sheet.png`).
  Its surface is soft, feather-like scales in overlapping rows, like crocheted dragon-scale (Wrysk's reference:
  `art/gen/runs/bird-candidates-2026-12-04/concept/wrysk-scale-pattern-reference.png`); concept J is the pick,
  "probably" (`/build/scratch/BIRD/r4/gpt-r7-slat-throat-crochet-1.png`: pointed, shingle-like raised scales, the
  piece tapering to a sharp point).
- **The rough model is basically there** (`/build/scratch/BIRD/models/slat-throat/slat-throat-throat-closeup.png`).
  Work on it stops before an artist's own pass; the scales' uniformity, like a scripted pinecone cut into the
  body, is the known flaw to hand to that pass.

## The frondgrazer

- **The fine frondgrazer** is the route the other fine models follow (above).
- **The true-size far frondgrazer stands on legs**: its shield on a row of legs with gaps under it, so it keeps
  its silhouette and its sleeping young stay two voxels tall (option A of
  `art/gen/runs/size-true-2026-11-30/frondgrazer-far-options-sheet.png`).
- **Its model's data size is left as it is for now**: no further cuts (a coarser fine scale, merged faces, fewer
  distance meshes).

## The littershredder

- **The fine littershredder** is mesh seed A (`art/gen/runs/org-fine-2026-11-27/`): not perfect, but good enough
  to include before real assets are made. Its walk is B and its cropping A, from the reference sets in
  `art/gen/runs/capgnawer-art-2026-11-27/`.
- **Drawn at the simulation's size**: the far model is made smaller to match the close-up body (the 0.375 m
  adult), although the larger ones were easier to see; this may be readjusted later.
- **It does not need the finest scale**: its fine model drops from 64 to 32 fine voxels to a world voxel, too much
  data for a small wormy thing.

## Other animals

- **The capgnawer keeps today's coarse model** and waits for an artist: no generated capgnawer art is accepted
  (the original picture's legs are wrong and no mesh found a decent rear view).
- **The lanternjaw** is the purple mantis-scorpid; its larva is the "leechfork".
- **The loftstrider** is the radial sixes, with mixed fronds.
- **The seedporter** has four poses on one rig (`design/animal-body-reimagining-2026-09-24.md`, Seedporter,
  "Poses").

## Plants on fine models

Plant looks and ground cover are in `design/flora.md`.

- **On the coarse models**: foliage states follow total foliage, with cross-fades; the vaulttree has the shelf
  crown (the 2S variant); drape cords are 2 px ("jitter, 24p looks best").
- **More plants go onto fine models with levels of detail**, in two steps: first today's Blender builders rebaked
  finer for every plant, every size step and state; then new designed models, species by species.
- **Growth and state changes stay smooth** at the fine scale, by the rule that everything is smoothed with no hard
  steps: today voxels animate growing in and out of existence. Wrysk asked whether the fine models can do the same
  on transitions and growth.
- **A signed-off model is a valid target** (a leaning): the vaulttree's model is signed off, as is the concept art
  it came from, and new concept pictures may be made from a model, in reverse.
- **Only the foreground-most plants should be fine.**
- **The vaulttree is split into pieces**, being too tall for one fine model, and its canopy is built from pieces
  laid out procedurally, as is the lanternberry's, so that lanternberries look like groves of bushes rather than
  the same stand repeated. Far away a tree is its own coarse cells, stamped from its pieces when it changes, so far
  and near are the same tree; this was accepted subject to its measured cost. The piecewise vaulttree, and the lanternberry after it, are **parked** until Wrysk gets decent
  models made for the pieces (the first piece set was much worse than the existing models); the vaulttree keeps
  its baked coarse model meanwhile. `design/parked-piecewise-vaulttree-2026-12-07.md`.

## Colonists

How many colonists there are, their size and the human-for-now call: `design/colony.md`, "Colonists". The
architecture plan for bodies, clothes, hair and held things (exploration):
`design/colonist-pieces-plan-2026-12-07.md`.

- **The look**: something a bit like Minecraft or Stardew Valley, with Veloren's models as a good balance, then
  eased off Minecraft's shapes toward natural, gently stylised proportions. No helmets or suits: naturalists,
  scientists and regular people, "scifi space solarpunk". The preferred concepts are more adult, with a real
  male and female distinction, and beards.
- **The demo needs colonist 3D models**, made from the human variants of the concept art, for now. The reference
  set is round 3 of the colonist looks (`art/gen/runs/colonist-look-2026-10-22/r3`: ten settler looks, each
  drawn as a man and a woman, in `sheet-1-to-5.png` and `sheet-6-to-10.png`, originals under `gpt/`).
- **Four reference looks** are the cartographer (man), the botanist (woman), the redsun (woman) and the
  lichenologist (man). They are picked for their outfits and characters, not their callings: the names label
  the looks, not jobs. The cast should vary in how people look (skin, hair, features). The lichenologist is built
  as round 3 drew him (a leaning); the other three as round 4 drew them
  (`art/gen/runs/colonist-look-2026-12-07/r4/colonist-r4-sheet.png`), whose pictures are all good. A further
  ChatGPT round is welcome for refinements, other angles or new characters.
- **Scale.** Colonists match the other fine models in detail, at 32 fine voxels to a world voxel (3.9 mm, 256
  tall), like the frondgrazer.
- **Adult proportions.** Wrysk picked B in the dressed walking comparison on 2026-12-12. Both builds use
  the compact frame, about 4.7 heads tall. The larger face fits the feel of the game in the terrarium.
  Build the shoulders without the pack and fit equipment over them.
- **In the game.** Wrysk chose the compact Cartographer and Botanist in the field kit on 2026-12-12.
  Both have button noses. Keep the five skin tones with regional colour and fine variation from
  `art/gen/tools/colonist-body/skin-palette.json` (Wrysk, 2026-12-08).
- **The base model is a bare body, built from references from several angles; it holds nothing and wears only
  baseline undergarments** that add little or no volume. Held things are separate, and clothes are probably
  separate models attached onto the body. The round 2 models (`art/gen/runs/colonist-model-2026-12-07/round-2/`),
  built dressed and holding their props, stay as references for the looks, not as base models; their faces came
  out wrong.
- **Builds.** Two to start, a man's and a woman's. Later (a leaning): more builds, such as scrawny, fat and
  muscular; a colonist's build may change with diet and activity, and heights may vary.
- **Clothes** are layers generated over the body: each piece made once as a shell a few voxels thick that follows
  the body, plus its own shapes (a collar, pockets, a hem), fitted to whatever build and height wears it; unless
  that turns out to look bad.
- **Hair is its own piece**, worn like clothing, so a hat can swap in a flattened version and hair can be cut or
  grow. Beards too.
- **Faces.** Wrysk chose sculpted voxel faces on 2026-12-12. Use the short, rounded button nose by default
  and keep the higher bridge as a variant. A 3D artist is still intended to make the final faces.
- **Interchangeable features.** Wrysk approved all twelve workshop looks on 2026-12-12. Both builds share
  the twelve hairstyles plus a shaved option, ten hair colours, three jaw shapes, four expressions, both
  noses, optional freckles, glasses and beard choices. The field goggles fit over any hairstyle.
  The presets in `art/gen/tools/colonist-study/portraits.py` are starting points for mixing these parts.

## Dead bodies

What a dead body is in the simulation: `design/fauna.md`, "Dead bodies".

- **A dead animal is drawn as its own model, lying on its side**, and fades as it decays, with no white cube at
  the end: the fade runs to the end. This replaces a flat slab swapped for a white cube once mostly gone.
- **The fade, for now**: the model desaturates and washes out to grey as it decays, maybe shrinking too. Actual
  models of decayed bodies would be better.

## Pointers to direction that lives elsewhere

- The rendering of fine models and plants, and the antialiasing the game ships: `design/renderer-look.md`.
- The fine-voxel idea for everything, voxels of a constant size on screen at any zoom: `design/backlog.md`,
  "Ideas from Wrysk's direction log (not decided)", "Drawing".
- The idea of colonists as a sentient Earth species rather than people, and the furry variants that might join as
  further body types: `design/backlog.md`, "Ideas from Wrysk's direction log (not decided)", "The colonists".
