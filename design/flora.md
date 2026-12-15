---
design_status: leaning
last_reviewed: 2026-12-08
decision_refs: []
---

# Flora

Wrysk's direction for the plants, moved from `design/archive/direction-2026-12-08.md`; a leaning, like the rest of this page. Nothing
here is decided by the ledger.

Related plans: the succession proposal `design/plant-succession-2026-10-03.md`; ground cover as a density field, and
what the vines cost, `design/groundcover-field-plan-2026-10-18.md`; the latticevine's dossier
`design/art-direction/species-dossier-D15-latticevine-2026-09-23.md`. Open work: `design/tasks/ecology.md` and
`design/tasks/look-and-render.md`.

## Succession and the end state

- **Night stops photosynthesis.**
- **The order.** Velvetpad moss is the early colonizer. Springturf comes after it: like wild grasses (maybe
  wildflowers later), drought-resistant, with more foliage than moss. The world must not get leaner as it goes.
- **Woody plants beat grass by shading.** That is intended. Seedlings should not simply colonize the grass and kill
  it.
- **The end state.** Vault trees spread, and there are groves of lanternberries. It would be nice for grass to have
  a niche of its own, so that meadows are present too. The test is at least one continuous meadow patch, not a share
  number.

## How close plants stand

- **Plants stand too close** (Wrysk 2026-12-14): in Wrysk's grown world a Veilhound's kill could not be seen for
  the reeds and lanternberries, and the whole world was that dense. Plants should be fewer and spaced wider, in
  groves and beds with open moss and grass between: all the plants, not only bushes and reeds.
- **The spacing should emerge** (a wish, "ideally"): a general mechanism that makes plants spread out, not a
  rule tuned for each species. Why they crowd today, and a proposal: `design/handoffs/plant-spacing-2026-12-14.md`.
- **Decided (Wrysk 2026-12-14): the light rule at its natural values.** A plant pays upkeep at the rate it earns
  (upkeep derived at the world's productivity, as income is), a crown shades with its whole leaf area, and two
  crowns cannot hold leaves in the same space. Predicted on a grown copy of "World 6 kept": 5.2k upright plants
  where today's rule grows 16.9k (1,706 lanternberries for 5,689), crowns still touching, half the land open as
  before (`art/gen/runs/plant-spacing-2026-12-14/plant-density-four-ways.png`). Wrysk: "even on the strongest rule
  it looks crowded still"; they will play it before any new plan. Next, already agreed: root water really shared
  (income follows the water a plant got, roots grow with the plant, the bigger drinks first), which is what should
  open ground on dry soil. Wrysk likes roots that grow; track what the larger root zones cost the plant step.

## Springturf

- **How it spreads**: seeds on the wind, burrs carried by animals, and runners.
- **Drought.** Grass should go dormant in drought, not starve.
- **Green between rains.** Turf should stay green through an ordinary gap between rains; the straw state is for a
  real dry spell, not for the hours after a rain. What counts as a real dry spell is not settled. The dry season is
  still expected to turn the meadow straw.
- **What turf drinks.** Turf drinks per area of ground, at about a tenth of its earlier rate, and straw turf drinks
  nothing. The reason: the turf's own drinking was nearly all of the root zone's loss, many times what a real meadow
  drinks, so a whole meadow woken by an afternoon rain was straw again by midnight.

## Glowcap and other fungi

- **Where it grows**: caves and dark overhangs, which Wrysk really loves. It lives alongside the plants, as ordinary
  mushrooms grow under trees as their symbiotes.
- **It gets eaten.** Its stands are eaten; Wrysk's complaint was that they grew too fast and nobody ate them.
- **Its light** is a candle-like flicker, not near-IR.
- **Most of the fungus is mycelium** (Wrysk: "mushroom plan sounds good"). The mycelium lives in the litter and the
  soil and grows with the food in its reach; drying hurts it, not light. The caps are a small share of the body, and
  they can pop up at night, fast, the way real fungi fruit after a wet spell. Behind it, a red dwarf's light is
  shifted far to the red, which probably changes how much light fungi can tolerate, so they may need dampness more
  than shade, or some kinds of fungi may not need shade. The test that started this: `runs/rot-eco-2026-10-26/why/report.md`.
- **Troops, not fields** (Wrysk 2026-12-14). In Wrysk's grown world mushrooms covered an open field in their
  thousands and lasted the dry season there; they should stand in troops.
  **The form** (Wrysk 2026-12-14): the mycelium is a hidden amount kept on each patch of ground, as the glassfilm
  is. A network spreads through litter and dead wood until it meets its neighbour, and puts up one troop, sized
  by its health. Troops stand along logs and under trees, come up after rain, last about a day, and shrink back
  to the shade when it is dry. Not chosen: one stand per network with a round reach.
  **The food** (Wrysk 2026-12-14, "more realistic"): any dead plant matter, the meadow's turf litter included.
  The meadow's litter is about 70 % of the forest floor's, so the meadow grows mycelium too; drying and sun keep
  its troops down, so a few come up there after a long wet spell and go when it dries. Caves, which hold no
  litter or wood, feed theirs on drip water. Not chosen: only wood and tree litter. Idea (Wrysk): the meadow
  may want a different fungus species of its own.
  **The troop's shape** (Wrysk 2026-12-14): a scattered troop. Its caps spread over about half a metre, the
  biggest in the middle and the smallest at the edges, each mushroom reading on its own; a healthier network
  spreads wider. Not chosen: a clump from one spot, an arc at the network's edge. Mock-up:
  `art/gen/runs/glowcap-troops-2026-12-14/troop-shapes-sheet.png`.
  **The sizes** (Wrysk 2026-12-14): a healthy troop has a centrepiece about 45 cm tall, knee-high to a
  colonist, standing out at a distance; around it today's 23 cm and 16 cm caps and small buttons at the edges.
  A healthy troop of 11 caps spans about 1.2 m. Not chosen: 23 cm as the largest, or a 90 cm landmark (closer
  to the idea of large fungal stands below). Mock-up: `art/gen/runs/glowcap-troops-2026-12-14/troop-sizes-sheet.png`.
  The build plan: `design/glowcap-troops-plan-2026-12-14.md`; measurements: `design/handoffs/glowcap-troops-2026-12-14.md`.
- **Idea, to come back to: more fungi.** Less UV should let fungi grow far more abundantly on this planet: large
  fungal stands like primitive Earth's, partly edible or even dangerous, depending on the route taken. Glowcaps
  should be edible by colonists too, Wrysk thinks.

## Latticevine

- **What it is**: rock-face ivy. It takes the tallest walls, grows up walls and down from overhangs, spreads by
  runners, and goes dormant in drought. It must be easy to see; Wrysk once could not tell where any was.
- **Not the tile sheet.** The fixed view's vine tile sheet looks too lattice-like, not organic, and is not to be
  carried into the free camera as it is (`runs/vine-check-2026-12-01/vine-close-sheet.png`).
- **The fine vine**, drawn with sub-voxel cubes, is on by default (`light.vine_fine`). Its shape is the "soft
  billow" mix: the leafless vine is candidate 2's tree of runners; quarter-voxel leaf clumps with their corners
  knocked off at 1/8 voxel grow on it, full blue at any leafiness, and the full mat arrives by about half leafiness.
  Wrysk liked the billow mat a lot; a shingle mat of leaf scales would be acceptable in a mix; the hanging curtain
  was not picked. Pictures: `art/gen/runs/vine-fine-2026-12-01/vine-candidates-sheet.png`,
  `art/gen/runs/vine-fine-2026-12-01/round-2/vine-mix-sheet.png`, and the in-world films and stills
  `art/gen/runs/vine-fine-2-2026-12-02/`.
- **Colours stay as they are**: stems `#2A0E4A` / `#3A1A7A` / `#510B6D`, leaves `#1E2798` / `#2B6AD0`. Wrysk did not
  like the lilac stems and lighter leaf blues that were tried.
- **Weak points left as they are for now**: the leafed mat reads as a flat plate face-on; dark runners nearly vanish
  in purple recesses; at mid distance a cliff becomes scattered magenta and cyan dots.
- **Variation at a large scale, like the new moss.** Wrysk's complaint that the fine vine repeats the same square
  everywhere stands. Wrysk's guess at the cause: vines mostly grow on rounded surfaces, in small patches of one to
  three faces a side, and the pattern may restart on each face. The fix: a moss-style field over the world drives
  the leaves' colour and density, and the pattern runs on across faces and planes, with no bevel at each step. In
  the pictures of that change Wrysk objected to stripey, blocky sections.
- **Not on the steps of a grassy slope** (Wrysk 2026-12-14). Vines grow on the vertical faces between the grassy
  levels of a rolling slope, which makes little sense: that face is "kinda more of an artifact of the simulation
  resolution rather than intentionally a vertical step". How to handle it is open, and Wrysk does not want hard
  rules made to fix it. Letting the grass in front of such a face shade the vine out still felt hacky to Wrysk.
  Why it happens, and two ways: `design/handoffs/vines-on-slope-steps-2026-12-14.md`.
  **Decided (Wrysk 2026-12-14): the ground knows its real slope.** Each face of the ground reads the slope of the
  land it belongs to (the voxel ground smoothed over a few voxels). Soil holds on ground gentler than its holding
  angle (45° to start) and slides off steeper ground; a vine takes only ground too steep for soil, so a gentle
  slope's steps are the grass's and walls keep their vines. On "World 6 kept" this takes 51,665 of 182,937 vine
  faces, 13 % of the vine's leaf (`art/gen/runs/plant-spacing-2026-12-14/vine-steps-today-vs-soil-holds.png`).
  Grass draped over a gentle step's edge, so the steps stop reading as stripes: **Wrysk chose "hang"** (2026-12-14),
  the tread's blades bent over the lip and hanging down the step, over "fold" and bare steps
  (`art/gen/runs/plant-spacing-2026-12-14/drape/`). Drawing only; `[render.meadow] cover_drape`.
- **Flowers and fruit in bunches.** Flowers and berries on a grid ruin the effect. They come in fewer, bigger
  bunches, about two per 4x4 voxels, and the simulation pools fruit per bloom to match. Scattered clusters would be
  more detail than needed, and too many single berries to simulate. The simulation changes to match the look, which
  is probably better anyway: clustered fruit means animals walk less to eat and get bigger handfuls.

## Flowers, fruit and pollination

- **Flowers reflect near-IR from the red dwarf sun; they do not emit it.** So flowers go dark at night. Nectar is
  near-IR reflective, so a drained flower dims. Only the lanternjaw's lure emits, mimicking a full flower.
- **Fruit needs a pollinator.** Lanternberries set fruit only where a bellwing visited. The chain is lanternjaw →
  bellwing → berries → seedporter → seed spread.
- **The bloomcrown's nectar** is cut to a quarter. Its fruit, the "swelling heart", feeds seedporters and colonists.
- **Ripe fruit falls in days** (Wrysk 2026-12-11, card 20261211-awd8e): a bloomcrown's fruit hangs about three world
  days, not most of a year, so crowns show a fraction of the old crop and little carries into a dry season. The
  year's fruit is unchanged: smaller crops come more often. Fruit is also set only while the plant's root water is
  above half (FRUIT-RAIN), so it thins as the rain does.
- **Vine flowers grow in clusters.**

## Glassfilm

- **Light sets its depth.** Water takes the red dwarf's light fast (about 2 per metre, against 0.8 for Earth-like
  red light), and the film's growth levels off in bright light (half speed at about 15 % of full light). So the
  film's lower edge is set by light, not by a fixed depth: about 2 m in open water and shallower under cover. The
  deep middle of a lake stays bare.
- **It should definitely die when it dries out.**

## Siphonreed

- **A rootstock that outlives the water's coming and going** (Wrysk 2026-12-08, for the lake that falls in the dry
  season): under each reed is a rootstock that survives both dry mud and deep water. Shoots die back when the
  water leaves them and come up again wherever the water is right. Runners lay rootstock across the lake bed, so
  over a few cycles a green fringe follows the waterline down and back. Not built; the plan is
  `design/lake-drawdown-plan-2026-12-08.md`.

## Ground cover looks

- **In general.** Tufts are placed whole, by each face's own density, with no blending window over neighbouring
  faces, and the cover stays drawn under young trees. The pictures showed no visible difference from the costlier
  options, so the cheaper, already-built ones stand
  (`art/gen/runs/groundcover-2026-10-27/look-{density,young-tree}.png`).
- **The new grass and moss are on by default** in the game (`render.meadow.cover_looks`).
- **No seed marks.** Wrysk did not like the little markers all over the map
  (`art/gen/runs/cover-look-2026-12-02/grass2-seed-marks.png`), and at the first play with the new cover, with seed
  marks all over the walls, ruled that they go altogether ("get rid of seeds").
- **Grass: the dense family**, Wrysk thinks. What matters in it is the colour variation: a blanket of single-colour voxels with no
  texture was not a good look, and these read more as meadows. AG-4's sickle blades with AG-5's clumping work best,
  though Wrysk is not attached to the shape. The colour patches need more octaves or noise, Wrysk thinks. Wrysk does
  not like grazed grass leaving a flat green cover over the ground (AG-4's did): that is textureless again, and it
  leaves the real 3D shapes little contrast to be read by. The reference is Zelda: Breath of the Wild and Tears of
  the Kingdom, a cel-shaded, painterly look with many solids, and still room for animation and plenty of texture.
  There is reference art for springturf, though it is not voxel art and may not translate. Pictures:
  `art/gen/runs/cover-look-2026-12-02/pick/`.
- **A new grass and moss look goes with the carpet** (a leaning, "probably"): more texture and finer close-up
  models, working more like the latticevine. No look is chosen; pictures first. The carpet itself:
  `design/sim-speed.md`, "Plant and water stepping".
- **Litter at real density.** Litter's height comes from a real bulk density (a knob); 125 mm cubes will not read
  as litter, so drawing piles waits for litter artwork, drawn with levels of detail.
- **Grass at a distance.** At round 3 Wrysk found the far level of detail not good: up close it looked fine, but
  zoomed out it was flat paint on the surface with no 3D texture (`art/gen/runs/cover-look-2026-12-03/`).
- **Velvetpad moss: AM-4.** An uneven, blobby hummock mat, "like moss when a forrest floor is entirely covered in a
  moss", at full cover; Wrysk is not sure it needs to be thinner, so it keeps its full cover. An evenly dense
  version lost that unevenness. Grazed, it should keep the same shape. Blue speckles run through it, after the spore
  capsules of real moss (reference: the red-capsule moss photo, File:RedMoss.jpg, on Wikipedia's Moss page); they
  need not stand on stalks: maybe just one voxel above the base, in blue. Pictures:
  `art/gen/runs/cover-look-2026-12-02/pick/moss-velvetpad-*.png`,
  `art/gen/runs/cover-look-2026-12-03/am4-close.png`.
- **Stonecushion: an alien succulent, SC-4 at twice the size.** Stonecushion was always meant to be a succulent. The
  art can be looser than the concept art, with more "alien succulent" character: small organic tufts at several
  times the old density, stronger lilac, patchy colour, and more texture than round blobs scattered about. SC-4 at
  twice the size is accepted; one and a half times was not judged. Pictures:
  `art/gen/runs/cover-look-2026-12-02/pick/moss-stonecushion-*.png`,
  `art/gen/runs/cover-look-2026-12-03/sc4-large-close.png`.
- **Stonecushion's ground.** Its life as a succulent needs dry rock, which the terrain barely had, and Wrysk's call
  is to add exposed rock to the terrain. The rock's placement and look are terrain calls (see the pointers). The
  succulent's numbers in the rebalance: `design/tasks/ecology.md`.

## Grass wind

- **Real motion.** The grass's small cubes move relative to each other, smoothly, not snapped to small-cube steps
  and not a sub-pixel shimmer: a few pixels of movement reads as none. Wrysk does not want a lot of resources put
  into it. The earlier films that showed the problem: `art/gen/runs/cover-look-2026-12-03/ag8-*-scale-*`.
- **The wind follows the weather.** The ranges shown were fine, and AG-11's 0.4, 1 and 2 for calm, breezy and lively
  looked really good. The
  gusts drift in layers, so the motion is not uniform; uniform motion looks less like wind than a hallucination.
- **The sheen.** Each blade lightens by how far it bends, in its own colour, so the light sheen seen in Zelda falls
  out of the motion; it should definitely not be one uniform colour. Medium or strong, possibly set by the wind's
  strength; in middling weather Wrysk would probably take the highest gain shown (0.8).
- **Paused, the wind stops.** The grass holds its pose and carries on from it when the world resumes, with no jump
  after edits made while paused. While running, its pace is real time at every game speed.

## Pointers to direction that lives elsewhere

- The other faults of the first play with the new ground cover (moss changing level of
  detail at a hard border, grass and vines not drawn from some angles, plant changes with no easing):
  `design/renderer-look.md`, "Faults Wrysk named on the first play with the new ground cover".
- Exposed rock for the stonecushion (the crests-and-ledges trial, and the toned-down pale cap with some grain for
  bare rock, strata only if it stops being uniform stripes): `design/world-and-terrain.md`, "Exposed rock".
- Grass and moss as a simulated carpet, and glowcaps, reeds and algae as candidate cover: `design/sim-speed.md`,
  "Plant and water stepping".
- The vine as a rock-seep drinker, later: `design/world-and-terrain.md`, "Exposed rock".
- How strict pollination should be with few bellwings: `design/fauna.md`, "The bellwing".
- Plants on fine models with levels of detail, the piecewise vaulttree canopy, and lanternberries as groves of
  bushes: `design/art-direction/standing-picks.md`, "Plants on fine models".
