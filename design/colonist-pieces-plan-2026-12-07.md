---
design_status: exploration
decision_refs: []
---

# Colonists as a base body plus worn and held pieces: architecture plan (2026-12-07)

A plan only: nothing here is built or decided. It follows Wrysk's words in `design/art-direction/standing-picks.md`, "Colonists"
(base body, clothes as generated layers, two builds, hair as pieces, faces both ways); Wrysk's open choices
are in section 8.

**What it plainly is.** A colonist is a person 1.00 m tall: a body on a skeleton, wearing clothes and hair,
sometimes holding a thing. An ordinary game stores the body, each garment, each hair style and each held
thing as separate models on one skeleton, lets clothes follow the body's shape, hides the body under
clothes, and sockets held things to a hand bone.

**This plan stores them exactly that way, with one departure in how they are drawn, said first.** Worn
pieces (head, hair, beard, clothes) are not drawn as separate models. When a colonist's look changes, the
game builds one combined voxel model from that colonist's body and pieces and draws that. Held things stay
separate models on the hand. The reason is the level chain: a colonist under about 180 pixels tall (1080
rows) is drawn 32 voxels tall or fewer (section 3), where a shirt one or two fine voxels thick shares each
coarse voxel with the skin under it. Two models would both draw that voxel; one model decides it once.
Ordinary games also merge a dressed character into one mesh; here the chain forces it.

Paths are from `/home/wrysk/wryskware/cubarium`. Short forms: `gpu/` is `crates/cubarium-gpu/src/`, `pass`
is `crates/cubarium-gpu/src/wgpu_backend/render_core/fine.rs`, `app/` is `crates/cubarium/src/`, `colony/`
is `crates/cubarium-voxel-colony/src/`, `registry` is `crates/cubarium-voxel/src/registry.rs`. Counts are
from `/build/scratch/WORN-PIECES-PLAN/count.py` on round 2's four dressed models, standing in for a dressed
colonist (`art/gen/runs/colonist-model-2026-12-07/round-2/`; round 1 is beside it).

## 0. The engine as it is

- **A rigged animal on disk** is a FRIG1 folder under `assets/fine-rigs/`: bones by name and parent, a mesh
  whose vertices carry a colour and up to four bone weights, and clips as skinning matrices
  (`gpu/frig.rs:1-13`). At load the mesh becomes voxels with colours and weights, the inside filled with
  the nearest surface colour (`gpu/fine_skin.rs:155-165`, `226-263`), then a level chain, each level half
  the last, a coarse voxel taking the colour that covers most of it (`gpu/fine.rs:194-196`, `224`). The
  chain builder takes voxels from any source (`model_from_voxels_in`, `gpu/fine_skin.rs:446`).
- **Only open faces are drawn**: a face with a drawn neighbour is left out, except just under the skin
  where neighbours' weights differ (`gpu/fine.rs:230-232`, `277-280`; `gpu/fine_skin.rs:480-481`). A face
  is 8 bytes plus 16 of skin (`gpu/fine.rs:344-348`). Limits: 512 voxels an axis, 4096 colours, 64 bones
  (`gpu/fine.rs:49-58`, `app/voxel/fine.rs:422`).
- **An instance** is one model, one place, one key (`pass:192-199`). An animal's instance follows its
  figure and brings its own skinning rows (`pass:66-75`); a model without skin moves each voxel rigidly by
  its face's bone (`pass:92-95`). The level is picked per key from on-screen size (`gpu/fine.rs:543-556`,
  `pass:2510`), aiming at 4 pixels a fine voxel on 1080 rows (`registry:1834`, `2165-2169`). A change of
  model cross-fades (`gpu/fine.rs:575-627`, `pass:2476`).
- **Models** load once at start, one per lineage (`app/sink/gpu/voxel.rs:1435-1467`); the one choice per
  individual today is the Veilhound's old-age model on the same skeleton (`app/voxel/fine.rs:494-501`,
  `app/sink/gpu/voxel.rs:3819-3834`). Models built later go into slots in place, as plants do
  (`app/sink/gpu/voxel.rs:1484-1491`, `1660-1661`), but a skinned model is refused there (`pass:1922-1926`).
- **A colonist today** has a sim body of 0.25 x 0.25 x 1.00 m (`crates/cubarium-voxel-fauna/src/body.rs`
  lines 3434-3436) and no baked model, so it is drawn as a plain glyph body (`app/voxel/figure.rs:1176-1178`,
  `1311-1315`) and cannot enter the fine list, which asks for a baked coarse model
  (`app/sink/gpu/voxel.rs:3661-3667`). Dead ones are glyph bodies too (`app/voxel/figure.rs:1552-1554`):
  not covered here. Resizing a rig with its clips exists (`gpu/frig.rs:113-135`).

## 1. Storage

Everything the game reads is a tracked game file under `assets/colonists/` (nothing from `art/`):

```
assets/colonists/
  skeleton/            rig.json and clip files: one skeleton and one clip set for every colonist
  bodies/<build>/      a base body: a FRIG1 mesh on that skeleton (no clips), and skin.json
  heads/<name>.fvx     a head with its face, on the head bone
  hair/<name>.fvx      a hair style or a beard (optionally <name>-under.fvx, worn under a hat)
  worn/<name>.fvx      a garment, modelled on the build its entry names
  held/<name>.fvx      a held thing, its grip at the model's origin
  pieces.json          every piece: kind, layer number, the build it was made on, bone or socket, cover
  palette.json         material names to colours, as the buildings' file
```

- **Scale**: 32 fine voxels a world voxel, six levels, for every file (the registry's default,
  `registry:1965-1972`): a 1.00 m body is 256 voxels tall.
- **The skeleton**: round 1's 17 body bones (its `notes.md` line 13), sockets `hold.R`, `hold.L`, `back`,
  `belt`, and a few free cloth bones (skirt, cape): under 64. Round 2 reused four costume bones for a
  different thing on each person (its `notes.md` line 52); pieces need each name to mean one thing.
  `rig.json` gains the bones' rest positions (`joints`), which FRIG1 lacks (`gpu/frig.rs:5`, `24-28`) and
  fitting, sockets and height need; the reader takes named keys only (`gpu/frig.rs:226-290`).
- **A base body** is a FRIG1 folder like an animal's: smooth weights, and an artist's rigged model arrives
  the usual way (`design/art-direction/standing-picks.md`, "Fine models"). Its undergarments are colours on its own surface voxels
  (no volume). It ends in a neck stump. `skin.json` names its skin colours, so each person's tone goes in.
- **Every other piece is an FVX1 file**, the buildings' format: cells with a material name, a tag and one
  bone, colours from a `palette.json` (`app/voxel/fine.rs:89-130`, `app/voxel/buildings.rs:16-19`). The
  material name is the colour channel (`hair`, `cloth-a`), the tag says shell or free part, the bone holds
  a free part. Shell voxels take the weights of the skin under them (section 2).
- **Files a colonist needs**: one body folder (shared by everyone of that build), one head, one or two
  hair files, three to six garments, up to two held things: 6 to 11 small files, plus the shared skeleton.
  A person's look (build, height, skin, hair colour, piece names) is a record in the colony's saved state.

## 2. Fitting: one garment, any build and height

- **A garment is modelled once**, as voxels on one base body, of two kinds. **Shell**: cloth within a few
  layers of the skin, which follows the body. **Free parts**: a standing collar, a skirt, a hood, a pouch,
  a pack: rigid on one bone or socket.
- **The body address.** Every skin voxel of any body has an address: which bone owns it, how far along
  that bone, and which way round it from the skeleton's forward (from the body's weights and the
  skeleton's joints). The same address is the same spot of the person on every build and height.
- **Lifting** (once a garment): on the body it was made on, grow the skin outward a layer at a time, up to
  N layers (N up to 12: 4.7 cm), each new voxel remembering the skin voxel it grew from. Each cloth voxel
  is noted under that skin voxel's address and its layer: a table from address to a column of layers.
- **Generating** onto another body: grow that body's skin the same way. If the table has cloth at a new
  voxel's address and layer (the nearest column that reaches that layer answers), the voxel is cloth, with
  its skin voxel's weights. So thickness is in whole layers, every candidate voxel asks (nothing is pushed
  forward leaving gaps), and on the body it was made on a garment comes out voxel for voxel as modelled.
- **Free parts** carry an anchor address: each is moved so its anchor sits on the new body's skin there,
  outside the shell under it. A part that wraps the body (belt, skirt) is scaled about its bone by the new
  girth over the old; others (pack, pouch) keep their size.
- **A hand-made fit overrides**: `worn/<name>@<build>.fvx`, when it exists, is used as it is. That keeps
  Wrysk's fallback (hand-fitted outfits) open one garment at a time.
- **Where it runs**: in the game, when a look is built, not once per build at art time: heights are meant
  to vary by person and builds to change (`design/art-direction/standing-picks.md`, "Colonists"), which files per build cannot
  cover. The first version is still an art-time script (package 3), before any engine work.
- **Cost**: lattice work only. Eight layers round the cartographer are 807,574 candidate voxels (4.65 s
  as a whole-array script; a walk of only those voxels should take tens of milliseconds, unmeasured), then
  one chain build a look, the work of loading one animal rig (`app/voxel/fine.rs:448`). It runs on builder
  threads, never on the frame, as the plants' models do (`registry:1788-1789`), results kept by garment.

## 3. Drawing

**One combined model per look**, not several models sharing a pose. Separate models fail four ways: (1)
each model's chain is made alone, so from level 2 on cloth and skin claim the same coarse voxel and draw
the same faces; (2) skinned voxels turn and widen one by one (`gpu/fine_skin.rs:17-24`), so two shells
bending apart open cracks at joints; (3) levels are picked per key, so pieces can sit at different levels
during a fade; (4) every piece is another instance, and the body is drawn under the clothes.

**Building a look**, in order:
1. The body's voxels for this build and height, skin colours set to this person's.
2. The head, rigid on the head bone; a drawn face's picture, if faces are drawn (section 6).
3. Shells by layer number (hair and beards are shells too). A voxel two pieces claim goes to the higher
   layer. Inside an outer piece's cover, nothing of an inner piece shows outside it: it is cut.
4. Free parts and hair shapes, against whatever is now outermost.
5. **Colours spread inward**: every voxel now inside takes the nearest outside voxel's colour, as the mesh
   route does. This is the one trap: a body's inside is skin-coloured and a coarse voxel takes the colour
   covering most of it, so unspread, a one-layer shirt loses that vote and the colonist turns skin-coloured
   as the camera pulls back.
6. The chain, by the builder animals use. Covered voxels have no open face, so they are never sent:
   culling the hidden body needs nothing more.

**Levels and distance** (1080 rows; double the pixel heights at 4K, since the aim scales with rows):

| Colonist's height on screen | Level | Voxels tall | Faces drawn (four reference models) |
| --- | --- | --- | --- |
| over 724 px | 0 | 256 | 134,000 to 167,000 |
| 362 to 724 px | 1 | 128 | 32,000 to 40,000 |
| 181 to 362 px | 2 | 64 | 7,800 to 9,600 |
| 90 to 181 px | 3 | 32 | 1,900 to 2,300 |
| 45 to 90 px | 4 | 16 | 500 to 550 |
| under 45 px | 5 | 8 | 130 to 150 |

**GPU memory.** One dressed look is 4.2 to 5.3 MB for all levels, 3.2 to 4.0 MB of it level 0, plus the
faces kept under the skin where weights differ (about 1 MB at the reference models' rigid seams; with
smooth weights not measured). Three colonists: 13 to 19 MB. Thirty different looks: 130 to 190 MB with
every level on the device, or 30 to 40 MB plus 4 MB for each colonist near enough to show level 0, if
level 0 goes up only when needed (the plants' near rule, `app/sink/gpu/voxel.rs:1653-1657`). Colonists
with the same look share one model.

**Frame cost.** No new pass or shader: a colonist costs what a rigged animal with as many faces costs.
Thirty at level 2 are under 290,000 faces; three filling the view at level 0 under 500,000; bone rows are
about 28 a colonist of 32,768 a frame (`pass:359`). Whether that keeps 60 frames a second at 4K on the
RTX 5080 must be measured with the sim running (packages 4 and 9).

**Engine changes this needs**: colonists enter the fine list without a baked coarse model; each names its
own model, as old Veilhounds do; and, for looks that change while the game runs, skinned models go into
slots in place. Worn parts cannot glow yet: the skinned palette has no glow (`gpu/fine_skin.rs:287`).

## 4. Held items

- **A held thing is its own small model** (FVX1, no skin), every cell on one socket bone, `hold.R` or
  `hold.L`, its grip at that socket. Its palette may glow, as a building's can (`gpu/fine.rs:321-326`).
- **Drawn as one more instance** that follows the same figure and takes the colonist's own skinning rows,
  under its own key, only while held. The pass reads figure and rows per instance (`pass:2493-2521`), so
  this should work; it is untried and package 6's first check. Same scale and levels as the body.
- **What the sim must report**, per colonist: what is in each hand, from when it is taken until it is put
  down. Today the sim knows a stock is in a colonist's hands (`Owner::Carry`, `colony/stock.rs:166-169`)
  and that a colonist holds a post's kit, an abstract state described as "its gear and outfit"
  (`colony/stations.rs:158-161`, `393-395`). Neither names a model. Needed: a table from kit and carried
  stock to a held model's name, reported in the presenter's per-animal record beside eating and asleep
  (`app/sink/gpu/voxel.rs:3601-3638`).
- **Holding postures** are whole-body clips on the shared skeleton, picked by state as an animal's are
  (`registry:1886-1943`); the pose driver has no arm-only layer (`gpu/fine_pose.rs:6-14`).

## 5. Builds and height

- **Each named build is its own base body model**: the man's and the woman's now, each a sculpt. More
  builds (scrawny, fat, muscular) are more folders under `bodies/`. Clothes need nothing new for them.
- **All builds share the skeleton's joint positions**, so one clip set drives every body, as one pose
  drives the young and old Veilhound. A build needing other joints would need its clips worked out again.
- **A build that changes** (diet, activity): the person's record changes, their look is built again on the
  new body with its clothes generated afresh, and the model cross-fades (`gpu/fine.rs:575-627`).
- **In-between bodies** can be generated later: the address gives each sculpt a distance from the bone at
  every spot, and an in-between body takes in-between distances. That is the "one body with a per-voxel
  displacement" option: not recommended as the only form, since a second sculpt needs those addresses
  to be written as a displacement at all. Nothing else depends on it.
- **Height** is a factor per person. The skeleton, clips and walk speed scale by the existing resize; the
  body mesh is scaled, then made into voxels of the same size (a taller colonist has more voxels, never
  bigger ones); rigid pieces keep their size and move with their joint; shells are generated afresh.

## 6. Faces and hair

- **A head is a piece on the head bone.** The body's neck stump runs up inside it, so a tilt opens no gap.
- **Either face method is the same kind of file.** A drawn face is a plain head whose front surface voxels
  carry the picture; a sculpted face is a head with relief; a 3D artist's head later is one more file in
  `heads/`. Nothing else here changes with the pick between `/build/scratch/COLONIST-HEAD/`'s two heads.
- **If faces are drawn**, a face can also be a small picture laid on a plain head when the look is built,
  so one head shape carries many faces. Heads keep their size under height scaling, so it stays exact.
- **Hair and beards** are shells on the head (short hair, stubble) plus free shapes (a bun, a braid). All
  heads of a build share one skull above the brow, so every hair piece fits every head.
- **Under a hat or hood**: the hat's entry names a cover. Inside it hair is cut to what fits under the hat
  and hair shapes are dropped. Where that looks wrong, an authored `<name>-under.fvx` takes its place.

## 7. Build order

Engine packages get tests from a separate test-author pass on small made-up bodies (a two-bone cylinder,
a one-layer sleeve): layers, no holes on a fatter body, exactness on the made-on body, colour at far levels.

1. **BODY-ART** (art lane; `design/archive/direction-2026-12-08.md` says who models): the skeleton with sockets and
   joints, the two base bodies, rest and walk clips, in `assets/colonists/`. Shows: sheets, `.glb`s, a film.
2. **BODY-DRAW** (engine): colonists drawn as base bodies: a rig entry per build, colonists in the fine
   list, a body each by a stand-in rule. Shows: the three walking in a world at four zooms. **The first
   thing to look at in the game.**
3. **FIT-LOOK** (art lane, beside 2): the generator as a script; a shirt, trousers and a coat with collar
   and hem made on the man's body, generated onto the woman's, onto shorter and taller bodies and onto a
   heavier test body. Shows: generated beside hand-fitted. **The gate on "unless it turns out to look bad".**
4. **LOOK-BUILD** (engine): the look builder (readers, body address, generator, layers, colour spread,
   chain), looks fixed at load. Shows: dressed colonists in the game, each level side by side, with
   measured memory, build time and frame time at 4K.
5. **HEADS-HAIR** (art lane, a little engine): heads by Wrysk's face pick, hair, beards, a hat with a cover.
6. **HELD** (engine and sim): held models on the sockets, the sim's report, spear and water carrier, clips.
7. **LOOK-CHANGE** (engine and sim): skinned models put in place, look slots, builds off the frame, the
   cross-fade; the colony's saved state holds each person's look.
8. **BUILDS-HEIGHT**: the height factor, more builds, a build changing with diet.
9. **THIRTY**: level 0 only when needed, shared looks; measured with 30 colonists.

## 8. Choices for Wrysk (all answered 2026-12-08)

1. **Dressed colonists drawn as one combined model?** A: yes, rebuilt when the look changes (recommended).
   B: each piece its own model: simpler swaps, but flicker at far levels and cracks at joints (section 3).
   **Wrysk 2026-12-08: A ("join is fine"); revisit if it uses too much memory with many colonists.**
2. **What decides what a colonist wears?** A: each person's own look; a post's kit adds held things and at
   most one marked piece such as an apron (recommended). B: the kit sets the whole outfit. C: fixed looks.
   **Wrysk 2026-12-08: A.** Wanted: some outfit pieces change with what the colonist is doing at the moment.
   Likely later: equipment slots, with crafted items assigned to colonists. An idea for later, not a plan:
   in a large colony, handing out items (instead of letting colonists choose or trade) could be resented,
   more so when the sharing looks unfair, up to a small revolt. Not settled: whether a colonist's job is
   fixed at arrival, assigned and changeable, or follows their current activity.
3. **How does a body change with diet and activity?** A: in steps through a few bodies, each change a
   cross-fade (recommended: the sculpts stay the truth). B: smoothly, through generated in-between bodies.
   **Wrysk 2026-12-08: A.**
4. **Height: what scales?** A: the body; heads, hair and held things keep their size (recommended: faces
   stay exact). B: everything. And the range: plus or minus 8 % is 20 voxels in 256.
   **Wrysk 2026-12-08: A, heights within 8 % either way.**
5. **Hair under a hat.** A: cut automatically, an authored variant only where that looks wrong
   (recommended). B: every hair style gets an authored under-hat variant.
   **Wrysk 2026-12-08: A.**
6. **Do garments stack?** A: each is measured from the skin and the outer one wins (slimmer; recommended).
   B: a coat sits on top of the shirt's thickness. Package 3's sheet shows both.
   **Wrysk 2026-12-08: A.**
7. **Far levels.** A pack or a staff makes a colonist wider than the sim's 0.25 m body (the size rule is
   `design/art-direction/standing-picks.md`, "Fine models"). A: draw what they wear and hold at every level (recommended). B: drop gear.
   **Wrysk 2026-12-08: A.**
8. **Who gives a colonist their build and look?** A: the colony's state, set at arrival with variety
   (recommended, from package 7; package 2 uses a stand-in by id, display only). B: the player picks.
   **Wrysk 2026-12-08: A.** Later maybe: a customisation panel, both before arrival and for colonists
   already in the colony.

## Not known yet

- Whether the generated fit looks right where bone addresses meet: armpits, shoulders, the crotch (package 3).
- A look's build time, and how many under-skin faces smooth weights keep (package 4 measures both).
- Two instances following one figure with one pose (package 6's first check).
