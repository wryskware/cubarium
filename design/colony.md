---
design_status: leaning
last_reviewed: 2026-12-08
decision_refs: []
---

# Colony

Wrysk's direction for the colony and for the first demo, moved from `design/direction.md`; a leaning, like the
rest of this page. Nothing here is decided by the ledger.

The colony sim is the active line. It supersedes the September 2026 order "ambient first, game later"; the
ambient piece stays a mode. Roadmap: `design/colony-sim-roadmap-2026-10-19.md`. Wrysk's calls for the first
phase: `design/colony-p1-plan-2026-10-21.md`.

## The game

- **Progress by study.** Study is what drives progress. Losses are harsh. Timberborn's progression is the model,
  and the default difficulty is like Timberborn on hard; a societal layer like Frostpunk's comes later.
  Ecological milestones belong to a terraforming mode on a bare asteroid, unlocked by beating the main game.
- **The first experience** is a finite scenario through the first dry season, enough for a demo (see "The first
  demo" below).
- **The long game.** The Core wears out until it breaks; rebuilding it is the big goal.
- **Wood depletion pushes the colony underground** (a leaning). A colony that builds only with wood depletes the
  ecosystem too quickly and dies, so the world pushes it into digging and mining; this is to be tuned for. As
  the colonists dig they find artifacts, and studying them reveals clues about the Core and explains the dry
  seasons. The hope is that this, written well, guides the player toward the end goal: dig down to the Core and
  cap the tech tree to repair it.
- **The animals' sentiment toward the colonists** is a line to explore: how the animals in general feel about
  the colony, changing over time with the player's choices. It grew out of the party-mode idea, where friendly
  social animals join in.
- **Prelanding** (exploration): the AI and its drones scope the planet before the landing. Wrysk's worry is that
  it is a short loop. `design/handoffs/prelanding-gameplay-2026-10-26.md`.

## Colonists

- **Colonists are real sim animals, plus jobs.** They eat, get hunted, sleep and die, and keep real bodies and
  upkeep.
- **Numbers.** One to two dozen is enough for the first spike; Wrysk would like to see the number scale up to
  about 100.
- **Size.** About 1 m tall (8 voxels), humanoid. The dig unit is 0.125 m if the engine can take it, because a
  25 cm stair is tall for a 1 m person.
- **Climbing** (a leaning, not needed now): an able-bodied colonist climbs at least half its body height.
- **Thirst.** Colonists get thirst (see "Water" below).
- **Human colonists, for now.** The demo uses the human colonist variants, not the furry ones; later some of the
  better furry models might be mixed in as additional body types, so the colony need not be one or the other.
  This answers the anthropomorphic-colonist idea for the demo only.

## Arrival and population

- **No colonists on a fresh world.** Colonists cannot come in on a fresh world with only the founders. Summoning
  unlocks on a grown world that passes a readiness check.
- **The landing party is three**, with about 1.5 game days of food. Arrival age is a start setting.
- **Renewal** trends, in the end, fully toward new births. Later, more colonists might come from the ship every
  season or once a year (a "might", not a rule).
- *Idea:* settling all the colonists from the mothership might be a metagame the player follows.
- Open: births and repeat summons need a design pass with Wrysk.

## Food and cooking

- **For now, meat is the staple and fruit the side**; farming comes later. Most of the meat colonists eat comes
  from hunting (or from livestock, later), not from carrion.
- **Agriculture is meant to be central** to the colony's food (a leaning, not yet fleshed out). Crops have to
  survive the dry season and not be eaten by pests, so having enough food is maybe less an early gate than
  keeping crops alive through it. There are domesticated grazers too, and potentially other livestock.
  Introduced invasive species are a potential later pressure on the ecosystem. When clocks are sized, keep in
  mind that crops and pasture must come through a dry season, and that wild herbivores and larvae act as early
  pests.
  - *Idea (nothing about the crops is decided):* the crops might be invasive, non-native plants the pests love,
    or GMO plants that are very efficient to grow but clearly hurt the environment unless planted with care
    (greenhouses, hydroponics). Naive farming making plants more attractive to pests is a trade-off Wrysk likes;
    the rimling side of it is in `design/fauna.md`.
- **Cooking.** Colonists probably should not eat raw meat. Meat is cooked at a grill the colonists build, its own
  station, separate from the workbench; cooking is a job from the grill as hunting is from the hunter's rack. A
  stove can replace the grill later in the tech line. Cooking takes water at the grill.
- **Raw meat** is eaten when a colonist is hungry enough, and feeds less than cooked meat.
- **Later, cooking without an order** (a plan; two forms floated, neither chosen): cooking jobs that start by
  themselves, or an option on each grill recipe, "allow autonomous selection", that lets colonists take it up
  unasked.

## Jobs and orders

- **Jobs come from stations.** A hunter's rack makes hunting an open job role: someone takes it, preferably
  whoever has the most hunting or fighting skill. The rack stands in for equipment; upgrades add posts. The same
  pattern comes later for cooking, study and the workbench.
- **Job odds.** A colonist has a sense of how likely it is to manage a job against how safe it is. A strong
  weapon tips those odds, and danger falls when several go together. None of this is hard-coded; temperament
  sets the risk a colonist accepts.
- **Orders** (`design/handoffs/colony-orders-2026-10-22.md`). The player is the colonists' AI, with drones.
  - A paintbrush that infers the job (preferred).
  - Beacons.
  - A plan layer, which is how building and digging should work, drawn as a glowing cyber model
    (`design/art-direction/cyber-model.md`). The model shows only what the colony knows.
  - Orders are offers, with priority dots, which colonists weigh against fear, hunger and temperament.
  - No crew chiefs.
- **All building and every beacon is placed from the plan view** (the AI's cyber view), not from the normal world
  view: the store, shelter, rack, latrine, piles, walls and digs alike.

## Buildings and materials

- **Buildings stand in the world as 3D voxel models**, not as text glyph marks (a leaning). This goes for the
  things the colony builds and for designations. Which things get a model beyond the demo's buildings, and how
  the models are made, are open; each model's look is Wrysk's.
- **The material picks the model.** The round 1 candidates (`art/gen/runs/build-models-2026-11-26/`) are good,
  and which model a building shows is set by what it was built from, not by a pick between rival designs. The
  colony's first storage is the ship's own tech containers; what the colonists build themselves is wood or stone,
  until later in the tech tree they can make the fancier ones again. Other objects go the same way. The tech
  progression is roughly wood and stone, then metals, then plastics and computers: a sketch, not to be taken
  literally yet. Higher fidelity with levels of detail, as started for the frondgrazers, is possible. The store,
  bench, rack and latrine have wood, stone and tech models as game files (`assets/building-models/`).
- **Overhang is fine, for now.** Sim footprints keep their size, and a model may overhang its footprint a little.
- **Walls.** Every option is a valid building material. Stone is the most durable but takes much longer to build;
  wood is maybe the most comfortable, but costs a lot of the world's ecology; a neon door is acceptable.
  Durability and comfort come from the world (decay, erosion), not from scores.
- **Dirt.** Dug dirt goes to a dirt pile, which the colonists cover so nothing grows on it and it does not get
  soggy, or to a dump, which is uncovered; soil in a dump can grow plants.
- **Ore conserves mass.** Mass is conserved, so ore comes from deposits that are unnaturally rich compared to
  anything natural. Ores come with the tech tree.
- **Sanitation.** Colonists have to relieve themselves, at least once a day, and it can be more often, or vary at
  random or with age; it probably changes later if they get sick. They use latrines, or else a spot away from
  camp. The pit feeds the soil; composting comes later. Animals are unchanged.
- **Organic matter takes volume.** Nutrients run in a closed loop with mass conserved, but that mass should also
  show in the terrain. A face holding a voxel's worth of dung, compost or rot grows a real voxel of that decaying
  material, which shrinks as it decomposes; smaller amounts show as thin layers. Carcasses become mounds and
  latrine pits fill. The numbers: `runs/muck-numbers-2026-10-26/report.md`. The new materials' look is Wrysk's.

## Water

- **Water use** is drinking, about 3 l a colonist a game day, plus cooking, which takes water at the grill. Only
  the drinking share is lethal to miss. Washing waits until sickness exists.
- **The water store is its own building, a big cistern**, not the general store. Its water is real world water
  held by its walls (rain adds to it, the sun evaporates it, it is drawn as water), not a count kept apart from
  the world's water.
- **The cistern is a covered, lined pit**, perhaps sunk into the ground, because an open stone tank above ground
  looks wrong; sunk on or below the water table, it might also reverse seepage (a thought). It is lined with
  the ship's plastic film or liner (maybe as a construction ingredient). Its lid is planks with an open draw
  hatch that shows the water.
- **Filling.** Water comes in both ways: colonists haul it, and collectors feed it; which ways a store takes may
  depend on the store (a maybe). Colonists carry water in large jugs.
- **Collectors** are built as additions: rain collection on rooftops, fog collection screens, or other
  solarpunk ideas (examples, not a list).
- **A filter may be required** (a "might"): a component installed in the cistern and replaced periodically, with
  a stock of filters from the ship until the colony has the crafting tech to make them.
- Open: whether a filter is required, what an unfiltered or spent-filter cistern does, how long a filter lasts,
  how many the ship brings, and how water travels from a collector to the cistern (to be settled before any
  collector).
- **Wells** are separate from cisterns (pinned, not in the demo).
  - A well reaches the water table, and might be built outside camp, on lower ground. The colony has no fixed
    starting place, so where a well works is a property of the whole map.
  - It takes a rope and bucket, as construction ingredients or as attached equipment (as the cistern takes its
    filter, and likely a pump later), and has a pump slot. Hoses come later, over the virtual pipes
    (`design/water.md`).
  - How it is built: a wide pit with steps cut into its side; the stone lining is built up from the bottom as a
    column, and the pit is backfilled round it. This could be satisfying to watch a colonist work on over one or
    two game days.
  - *Idea, for later:* surveying, with instruments and records of high and low water marks.
  - Wells, the soil's seepage rate (which seems very high) and more porous ground layers are one pinned plan:
    `design/wells-ground-plan-2026-12-08.md`.

## The first demo

- **What it is for.** A very minimal tech and core demo: it showcases the game and tests the core loop, and
  gives videos and screen grabs for marketing. Scope calls for the demo are weighed against that. After the
  render push, the work centres on gameplay and mechanics toward this first playable loop (a direction for the
  work, not a plan or a scope).
- **The scenario** runs through the first dry season. The colony comes through if at least one colonist is alive
  when the first dry season ends, and is lost when the last colonist dies. There is no second dry season.
- **No ending is shown**: no win screen and no loss screen. Surviving or dying out is how the core loop is
  judged, not something the game announces.
- **More than one squeeze.** The demo has both:
  - the dry season made harder or easier by what the colony took from the world (felling too many trees,
    hunting out the grazers, killing off the Veilhounds), and
  - a short list of staged goals leading up to it.
- **The first dry season is a gate the player must prepare for: everything comes to the water.** Once animals
  must drink, the lake is the only water left, so prey gathers at its edge and the Veilhound pack drinks there
  too; fruit stops as the rain thins. The cistern is safe water in camp, the food store covers the missing
  fruit, and the spear is for the gathered prey. The pressure comes from the world, not from a meter. Beside a
  full lake the water itself never runs short, so the cistern's goal is not worded as running out.
- **The goals**, each shown once the one before is done (the list works for now):
  1. build a store and a cistern;
  2. build a grill;
  3. make spears at the workbench;
  4. fill the store and the cistern to a set amount;
  5. get through the dry season with at least one colonist alive.
- **How the goals are shown**: one line in a corner with only the current goal, ticked when done and replaced by
  the next, with no count or timer.
- **Preparing for the dry season is stocking up, for now**: filling a food store and a water store before it
  comes. Water works (a well, or a channel to a source that lasts) are not part of it for now; this is a working
  choice for the demo, not a ruling on wells or channels later.
- **The set amount** is about half the dry season's needs, so the colony still forages and hunts during it. The
  player reads the reserve by looking: the store and the cistern show their fill on their models (visible piles,
  a water level), with no number on screen.
- **The dry season's coming has no read-out**: the world shows it, subtly, by rain thinning into the season.
- **Colonists.** Three is probably enough (a leaning). No arrivals and no births in the demo.
- **Farming is a maybe** for the demo, neither in nor out. If it is in, the pests and the pesticide's poisoning
  come with it.
- **Cooking leans in**, at the grill the colonists build (see "Food and cooking"), and crafting leans toward
  being part of the demo. The grill is a ring of stones with a metal grate from the ship's stock over the fire,
  burning wood; the fire shows through the bars from the game's camera. A colonist with only raw meat eats it
  when hungry enough and gets less from it; there is no sickness in the demo. Open: the grill's numbers and its look.
- **The workbench makes both a water carrier and a spear** (a leaning, "maybe"). The spear is a wooden shaft with
  a rock attached: a poor weapon, but better than none.
- **Bare hands are a weak strike.** Wrysk doubts that an unarmed colonist could really hunt much at all. What a
  colonist will hunt follows from the job-odds estimate, not from a list of allowed prey. (Today colonists hunt
  with bare hands: `crates/cubarium-voxel-colony/src/quarry.rs`, `weapon_of`.)
- **A spear is required** to get enough food, unless the colony finds another efficient way to gather. This is a
  pressure of the demo's opening, not a side bonus. The summoning readiness check's criterion does not change:
  weaker hands must not make worlds harder to pass (read as: the check keeps counting the prey a colony with
  spears can take). Open: the spear's numbers, and the spear's and carrier's looks.
- **No study in the demo**, and no unlocks: every demo building can be built from the start.
- **Water in the demo.** The first build is the cistern, filled by hauling. Collectors and the filter come
  together or not at all (no collector without the filter), if there is time. The cistern holds about 70 l
  (3 by 3 cells inside, 50 cm deep, sunk), and colonists carry water in 5 l jugs from the ship's stock. The demo
  may need no well at all: large jugs or a smaller cistern may do.
- **Buildings.** Every demo building stands in the world as a voxel model, chosen by the material it is built
  from (see "Buildings and materials"). Open: models for the buildings that have none yet, the grill and the
  cistern.

### The demo's colonist models

- **The demo needs colonist 3D models**, made from the human variants of the concept art, for now. The reference
  set is round 3 of the colonist looks (`art/gen/runs/colonist-look-2026-10-22/r3`: ten settler looks, each
  drawn as a man and a woman, in `sheet-1-to-5.png` and `sheet-6-to-10.png`, originals under `gpt/`).
- **Four colonists are modelled**: the cartographer (man), the botanist (woman), the redsun (woman) and the
  lichenologist (man). They are picked for their outfits and characters, not their callings: the names label
  the looks, not jobs. The cast should vary in how people look (skin, hair, features). The lichenologist is built
  as round 3 drew him (a leaning); the other three as round 4 drew them
  (`art/gen/runs/colonist-look-2026-12-07/r4/colonist-r4-sheet.png`), whose pictures are all good. A further
  ChatGPT round is welcome for refinements, other angles or new characters.
- **Scale.** Colonists match the other fine models in detail, at 32 fine voxels to a world voxel (3.9 mm, 256
  tall), like the frondgrazer. Whether the game settles on one finest scale is open: the fine models use 16, 32
  and 64.
- **The base model holds nothing and wears only baseline undergarments** that add little or no volume. Held
  things are separate, and clothes are probably separate models attached onto the body. The round 2 models
  (`art/gen/runs/colonist-model-2026-12-07/round-2/`), built dressed and holding their props, stay as references
  for the looks, not as base models; their faces came out wrong.
- **Builds.** Two to start, a man's and a woman's. Later (a leaning): more builds, such as scrawny, fat and
  muscular; a colonist's build may change with diet and activity, and heights may vary.
- **Clothes** are layers generated over the body: each piece made once as a shell a few voxels thick that follows
  the body, plus its own shapes (a collar, pockets, a hem), fitted to whatever build and height wears it; unless
  that turns out to look bad.
- **Hair is its own piece**, worn like clothing, so a hat can swap in a flattened version and hair can be cut or
  grow. Beards too.
- **Faces.** One head is to be built both ways, a smooth head with the face drawn on as pixel art and a head
  sculpted in voxels, for Wrysk to compare. In the end, sculpted faces are meant to come from a 3D artist, so
  what agents make stands in until then.

## Pointers to direction that lives elsewhere

- The Core: `design/direction.md`, Setting, "The Core" (to move to `design/game-pillars.md`).
- The subtlety principle behind the dry season's quiet arrival: `design/direction.md`, "Subtlety is a central
  motif: the game rewards watching the world" (to move to `design/game-pillars.md`).
- How the dry season arrives: `design/direction.md`, "The dry season is not announced; rain thins into it, on
  three time scales" (to move to `design/weather-and-year.md`).
- The pest and pesticide loop (pest swarms eat crops; pesticide harms the birds, and the bellwings too):
  `design/rimling-bird-bellwing-2026-12-03.md`, and `design/direction.md`, "Pest review, first answers" (to
  move to that document).
- The party-mode idea: `design/direction.md`, "Colonist party mode" (to move to `design/backlog.md`).
- The anthropomorphic-colonist idea: `design/direction.md`, "Anthropomorphic colonist species" (to move to
  `design/backlog.md`).
- The colonist look and the earlier calls on colonist models: `design/direction.md`, "Colonist look" and
  "Colonist models" (to move to `design/art-direction/standing-picks.md`).
