---
design_status: exploration
last_reviewed: 2026-10-19
decision_refs: []
---

# Colony-sim prototype roadmap (2026-10-19)

Wrysk asked on 2026-10-19: "could we start a roadmap of what would need to be done to build a full
colony sim prototype? like i guess we'd need other units, and items/tech with tech-trees and all
sorts of things. could even take a terraforming angle too.."

This doc merges two independent drafts, both written against main at `c2a93eb2`:
[Astra's](7_Research/astra-colony-sim-roadmap-2026-10-19.md) (GPT) and
[Opus's](7_Research/opus-colony-sim-roadmap-2026-10-19.md) (Claude). The details, citations and genre
references are in those drafts.

It is exploration. Nothing here binds until §8 records Wrysk's call. "The colony-sim game" and
"colonists" are placeholders. The tree-guard *colony* (`design/colony-plan-2026-10-18.md`) is an
animal lineage, a different thing. This is path 2 from 2026-10-18: a colony sim on larger maps with
a movable camera, "where the hook is that taking materials from the environment affects the ecology
in a real way and taking too much will cause it to crash". The ambient displays stay free of
colonists and game UI.

## Summary

1. **Prove the hook before paying for scale.** A scripted harvester with no colonists tests whether
   taking from the world crashes it at rates a few colonists could reach, and whether it recovers.
2. **Then a thin slice** on today's wide world (80 × 12 m) with today's camera. A first group
   (Wrysk's target: 1–2 dozen) harvest, haul, eat and build. Every harvest is a booked transfer out of a stock the sim already
   conserves.
3. **Who owns what.** Colonists' bodies are a fauna lineage: they eat, sleep, flee, get hunted and
   die like the other animals. A new Rust colony layer owns items, stores, buildings, jobs and
   research. Godot sends commands and shows facts.
4. **Crashes come from gates the world already has:** canopy gaps, predators holding numbers,
   standing water and the mineral loop. Never from a meter.
5. **Phases.** P0 probes → P1 slice → P2 working economy → P3 tech by study. A scale lane earns the
   512² map and its camera (P4) in parallel. Terraforming is an optional local water branch. VR is a
   separate track.

## 1. Where the drafts agreed and differed

**Agreed:**
- Start small on today's world and camera.
- Three named colonists to begin with, commanded through designations and priorities.
- Harvests take real mass from real stocks. There is no health score and no hostility meter.
- The first consequence must be easy to read: stock here, recent harvest, regrowth, other eaters.
- A small tech tree that grows out of the world.
- Terraforming is an optional local water branch, not planetary engineering.
- VR stays off the critical path.
- Big maps come through measured scale work.
- Brains stay parked.
- A long list of things not to build (§9).

**Differed, and how this merge resolves it:**

| Topic | Astra | Opus | Merged |
|---|---|---|---|
| First step | build three colonists | scripted harvest probe, no colonists | probe first (cheap, answers the biggest risk), then the colonist slice |
| Colonist body | duties and equipment aren't a lineage config | a fauna lineage | body and needs are a lineage; jobs, carrying and items live in the colony layer |
| Tech vs big map | big map (P3) before tech (P4) | tech (P3) before big map (P4) | tech on the small map first (both say it can go there) |
| Tech size | 6–8 capabilities | 15–25 nodes | start at 6–8; grow only if play asks |
| First hook | colonists compete with wildlife for fruit | structural harvests (trees, water, predators, soil) dent a generous web more | the probe tests both |

Raised by only one draft:
- **Opus:** colonist size, the dig/build unit, whether lost species stay lost.
- **Astra:** who the player cares about, what colonists are, what happens when the player stops
  watching, experience budgets.

## 2. The core loop

**Minute to minute,** the player reads the land and gives orders: fell this vaulttree, strip that
lanternberry thicket, hunt a frondgrazer, dig into this bank for a shelter, draw water from that
pool. Colonists walk the real route graph, carry real mass at real motor cost, and eat and sleep on
the same gut and rhythm as every animal. The player checks why a colonist can't finish a job, and
reacts to the world: the pack nosing round the meat store, a storm, a dry spell, a colonist caught
out at dusk.

**Hour to hour,** the ecology answers late. One session at 3× is about a third of the 10 h year:
- a felled grove doesn't come back (vaulttrees take hold only in open gaps, slowly);
- the loftstriders that browse it thin out;
- the seedporters lose their roosts and fruit;
- hauled dead wood never feeds the glowcaps, so the capgnawers fade;
- killing the Veilhounds lets the grazers boom and strip the turf;
- killing the grazers turns the pack toward the colony;
- pumping through the dry season dries the wetland edge;
- harvests carry mineral away, so patches that nothing feeds back grow poorer.

A full store can hide a worsening landscape.

**The hook:** the colony's needs grow faster than any one patch regrows, and every efficiency
unlocked is also a faster way to empty a stock. The tension is a useful gain now against a specific
future dependency. Real stocks cross real thresholds. The player learns to rotate harvests, leave
refuges, keep some predators, return waste to the soil, cultivate instead of strip, and place water
works.

**Terraforming, as an option:** later tech reshapes the local hydrology (channels, dams, wells,
pumps, condensers), makes soil from compost and rock, and brings species back. Each device has a
real intake, outlet and cost. Cubarium already simulates the parts: free water, per-column soil
buckets, the aquifer and the closed atmosphere. The genre precedents are Timberborn (drought and
stored water) and Terra Nil (visible restoration).

### 2.1 Crash pathways the world already has

| Harvest | Stock it draws | Gate that turns it into a crash | What the player sees |
|---|---|---|---|
| Fell vaulttrees | `Stand::wood/foliage` (`cubarium-voxel-flora/src/lib.rs:299`) | establishes only in open gaps, slowly | loftstriders and seedporters decline over hours |
| Strip fruit | lanternberry stands | fruit is about half of seedporter intake (`ecology-roles-2026-10-09.md` §1) | seedporters starve |
| Haul dead wood | `Ground::dead_wood` | glowcaps eat dead wood; capgnawers eat caps | the decomposer chain fades |
| Hunt grazers | frondgrazer and loftstrider bodies | the pack switches prey | the pack comes for colonists |
| Kill Veilhounds | the pack | predators hold numbers | grazer and bellwing booms, then bare turf |
| Draw water | free water, soil buckets, aquifer (`cubarium-voxel/src/world.rs:60-115`) | siphonreed needs settled standing water; drought lock | the wetland edge dies in the dry season |
| Dig soil | `Material::Soil` with its mineral and seed bank | rock bears only stonecushion | scars that stay bare |
| Any export of biomass | `Ground::mineral` | closed mineral loop; inputs only from founding seed and seep | slow fertility decline unless waste returns (`Flora::deposit`) |

**These need checking, not assuming.** The October baselines found plants far too generous per
animal (frondgrazers ate 29× their upkeep). A few colonists eating may barely register, which makes
structural harvests the likelier hook. **Timing** is the other trap. Development and reproduction
run for hours, so a session can't wait for a new tree generation. Start from a mature world, make
immediate depletion the first consequence, and use fixed-step fast-forward for the slow effects.
Plant pace stays at the 10 h year. Never script a punishment, and never speed up one process on
the quiet.

## 3. System inventory

**Sizes:**
- **S:** a narrow feature (1–3 packages).
- **M:** a bounded subsystem (4–8).
- **L:** several coupled subsystems (8–20).
- **XL:** architectural work with open research.

| System | State | Reuse | Gap | Size |
|---|---|---|---|---|
| Terrain, water, ledger | exists | `cubarium-voxel`: SetMaterial, AddWater, WithdrawPore, ChargeAquifer, outlet, soil buckets | only Air/Bedrock/Rock/Soil; no built materials | M |
| Plants as stocks | exists | 9 species; `Stand` and `Ground` stocks; groundcover field in flight | harvest as a booked transfer to a colony owner | S per source |
| Animals | exists | 9 lineages: body, motor, gut, senses, sleep, rhythm, intents, temperament | ~30 founder match arms per new lineage | — |
| Colonist body and needs | partial | gut (hunger), sleep and rhythm (rest), flight (fear) | the lineage itself, diet, prey tables, carried stock, shelter | M |
| Jobs and assignment | missing | the intent-menu pattern | orders, priorities, reservations, interruption, retry, blocked reasons | L |
| Colonist pathing | partial | shared chunked route graph with per-lineage bits (S2); local rebuild on edits (S3, near merge) | a colonist bit, work positions, ladders and ramps, long-trip routing (S8) | M |
| Items, stores, hauling | missing | conserved stocks to draw from | items as named masses of real stocks; stores as a ledger owner | M–L |
| Crafting | missing | — | recipes as mass conversions with residue to litter; workstations | M |
| Building and digging | partial | SetMaterial, edit log (S1), console `m` command | blueprints, build work, built materials; four systems still rebuild whole on every edit (live grid, GPU snapshot, lend, sky cache) | L |
| Tech tree | missing | the 2026-09-16 branch ideas | node data, research work, unlocks, UI | M |
| Terraforming | partial | water and atmosphere commands, terrain edits | devices with intake and outlet, soil making, reintroduction | M–L local, XL planetary |
| Threats and events | partial | pack predation, wounds, storms, lightning, dry season, night | colonists as prey, alerts | S–M |
| UI and controls | partial | Godot shell: saves, speed, inspect, field guide, notices | designation brushes, build menu, colonist bar, work tab, stock and blocked-reason readouts | L |
| Camera | partial | elevated ortho, zoom, 2-D centre, pick (`cubarium-godot/src/renderer.rs`) | rotation, cutaway, perspective, GPU frame handoff | XL |
| VR | missing | — | stereo, head pose, frame handoff, interaction | XL, optional |
| Save/load | exists at today's size | slots, autosave, async write after a clone | colony state in the save; clone peaks at 512² | S now, L at 512² |
| Big maps | partial | water table, route S0–S3, nest index | square generator, chunk storage, chunked saves, regional groundwater, sleeping water, founding cost | XL |
| Tooling | partial | census, vitals, observatory, labd, params registry, scenario TOML | scripted colony managers, harvest sweeps, job and stock-flow inspectors | M |

**Stale sources to ignore:** `architecture.md` and `implementation-plan.md` describe the older
surface/CPU direction. The fidelity map predates the water table, so its memory figures are not
today's.

## 4. Where the colony layer lives

- **A new sim crate beside flora and fauna** owns items, stores, buildings, jobs and research. It
  steps inside the voxel-sim tick with mutable access. The session `LoopHook` only reads the world,
  so it can't host this.
- **Colonists live in `Fauna` as a lineage.** Their food, predators and corpses are then real ecology
  for free.
- **Godot talks to the layer through new session edit and query ops,** as it does today.
- **Headless runs.** The same layer runs in the census, so scripted colony managers can be balanced
  through labd.
- **One stock audit closes:** world + loose items + carried + stores + construction + colonists +
  waste, with named external inputs and outputs.
  - A harvest splits a stock once. It never does both "remove the plant to the ground" and "add wood
    to the store".
  - Meals pass through guts. Waste returns as litter, and corpses become carrion.
  - God tools such as `populate` create matter, so they never become gameplay.

## 5. Phases

**Every phase:**
- Fresh worlds; never migrate saves.
- Every colony number is a serde field and a registry row.
- Tests come from a separate `test-author` pass.
- Runs go through labd.
- The ambient display's defaults don't change.
- Each phase leaves something playable.

### P0: Probes (S–M)

- **Harvest probe.**
  - A scripted harvester uses existing edit ops (remove_plant, thin, clear, water withdrawal), each
    booked as an export.
  - It takes trees, fruit, grazers, predators or water at set rates on the wide world: 8 seeds, one
    year, fast-forward fidelity, through labd.
  - Write the whole-web budget and the predicted thresholds down before running it.
  - Output: harvest rate against outcome for each pathway in §2.1, crash threshold marked, and
    recovery under lighter harvesting.
- **Colonist body spike.** A placeholder lineage that walks, eats, sleeps and flees, and that the
  pack can hunt. It is placed with the god tools.
- **Edit and speed readout.** Per-edit cost across the route graph and its siblings for digging on
  the wide world, and ticks per second at 3×.

**Exit:** at least two pathways crash at rates 3–8 colonists could plausibly reach, and recover
under lighter harvesting. If none does, fix the world through roles first, never with a meter.

### P1: Vertical slice on the wide world (L)

**In:**
- As many colonists as the wide world comfortably carries, "enough to get a sense" (§8 Q1, Q3), plus a placeholder look
  Wrysk approves. Needs come from gut, sleep and flight.
- Jobs: fell, gather, hunt, dig, haul, build, craft, eat and sleep. A claim flag stops two colonists
  taking the same target.
- About 4–6 items, each a mass of a real stock: fruit, wood, meat, stone, a meal. Water is a volume.
- A store, a workbench and a shelter. The shelter's walls are a new voxel material with real
  porosity, light and route effects.
- Godot: click or drag designations, blueprints, a colonist bar, a selected patch's stock and the
  blocked reasons.
- Notices computed from observatory counts ("no loftstrider at the east grove for two hours").
- 1× and 3× speeds. Colony state goes into the save.

**Faked or left out:**
- no research (a dev menu grants unlocks);
- nearest job first, no work tab;
- no moods, temperature, camera rotation or new organisms.

**Exit (a player feels it):**
- In 90 minutes at 3×, a player who strips the grove watches the loftstriders and seedporters
  decline, and can say why.
- A careful player keeps them.
- Ignoring the pack costs a colonist.
- Reloading mid-haul neither duplicates nor loses the load.

**Depends on:** P0, PATH-S3 merged, and edits batched per period.

### P2: A working economy (L)

- **Logistics:** stockpile zones, reservations, a work tab, repeat orders to a stock target, and
  carry capacity that costs motor energy.
- **Building:** construction and deconstruction, plus digging as paid work.
- **Agriculture:** plant and tend stands from seed items. Growth stays the flora model's.
- **Recovery:** compost and latrines through `Flora::deposit` close the mineral loop. Players can
  rotate or reserve harvest areas.
- **Water:** wells on the soil buckets.
- **Decay:** food rots and wood walls decay at the real decomposition rates.
- **Colonists:** 5–8 of them, each with a temperament personality. Newcomers arrive at a real cost.
- **A disturbance:** the dry season.

**Exit:**
- A production chain runs while the player looks elsewhere.
- A careful colony lasts a full year (about 3.3 h at 3×). A careless one crashes, and the player can
  say which dependency failed.
- Recovery takes time.

**Depends on:** P1 and SC1, the edit dependency footprint.

### P3: Tech by study (M)

- **Discovery by study.** Colonists study a species or place, which fills its field-guide entry and
  reveals a project.
  - Lanternberry → orchards; Veilhound → scent fences; siphonreed → filters; glowcap → cave
    cultivation.
- **Projects cost labour and material.** They unlock methods, never free resources. Points never
  enter food or fluid equations.
- **Size:** 6–8 capabilities to begin with.

**Exit:** two different answers to the next scarcity. At least one unlock creates a new sustainable
relationship, such as glowcaps grown on hauled dead wood in a dug cave.

### Scale lane (parallel from P1; tracked in `.claude/ledgers/scale.md`)

- **SC1, edit footprint (M):** local revisions for the live occupancy grid, GPU snapshot, lend and
  sky cache (pathfinding plan §10). Today S3 patches route graphs in about 50 ms on the terrarium
  and 100 ms on the wide world. On 512², export dominates: about 0.6 s per dig, against 9 s for a
  whole rebuild. Chunk-local export is S5 and S8.
  - *Must be true:* dig cost flat in map area.
- **SC2, square-map generator (L):** 256² first (the wide world's area, so today's balance holds),
  then 512². The landform rule ("terrain never occludes terrain, peaks at the far edge") was written
  for a strip under a fixed camera, so a movable camera needs new terrain rules. That is an art call.
- **SC3, 512² infrastructure (L–XL):** chunk storage, coherent compressed chunk saves, regional
  groundwater for separate catchments, sleeping water, the groundcover field, long-trip routing.
- **SC5, colonist count (M–L):** Wrysk wants ~100 colonists, each a full sim animal. Today roughly
  250 animals cost ~23 ms of fauna per tick on 2 threads (sensing 18 ms), about 0.09 ms each, so 100
  colonists at today's rate add ~9 ms a tick. Levers: colonists read shared colony knowledge
  (designations, stores, claims) instead of scanning; job search indexed by area; shared route
  fields per job target; more fauna threads.
  - *Must be true:* 100 colonists plus the wild web inside the 1× and 3× budgets (§6).
- **SC4, camera (XL, research):** rotation and cutaway first, then a perspective study in the pixel
  look, then a GPU frame handoff (needed for VR).

### P4: The big map (L, after SC1–SC3 and SC4's rotation)

- The colony moves to 512², which is 64 × 64 m, about 4.3× the wide world's floor.
- Settling becomes a choice of site.
- Catchments are separate, so overcutting one valley doesn't crash the next.
- Travel creates outposts and carried-load decisions.
- Toward ~100 colonists (Wrysk's goal; needs SC5).

**Exit:** where you settle changes how you play. A crash stays local and spreads only along real
connections.

### P5: Terraforming (optional, M–L; its water parts can follow P2)

- **Water works:** channels and dams as terrain edits; wells and pumps on WithdrawPore and
  ChargeAquifer; a condenser drawing on the atmosphere store.
- **Soil making.**
- **A plant nursery.**
- **Costed animal reintroduction.**

**Exit:** a dry terrace becomes a wetland that feeds the colony, or a crashed web is nursed back.

### P6: Other units and threats (M)

- Tamed frondgrazers, whose fodder puts pressure on the turf.
- The tree-guard colony, once built.
- The pack hunting herds.
- Drafting colonists for defence.

New organisms only where a role is missing; they are alien.

### P7: Polish (M)

- One scenario start and light onboarding.
- Balance with scripted greedy, careful and random managers, run headless through labd.
- Save robustness.

**Exit:** someone new plays for two hours and can explain a crash they caused.

**Two finishing lines:**
- **On today's world:** P0–P3 plus a light P7.
- **On the big map:** add the scale lane and P4.

## 6. Experience budgets (planning targets, not test pins)

- **1×:** 20 ticks/s, with tick p95 inside the 50 ms interval.
- **3×:** ≤ 17 ms a tick, with fast-forward fidelity allowed. Today a late wide-world tick is 27.9
  ms on 2 threads (23 ms of it fauna).
- **Commands:** visible feedback within 100 ms.
- **Edits:** an edit batch hitches at most ~100 ms, at most once a second.
- **Saves:** under 2 s of sim-thread pause.
- **Camera:** at least 30 fps while it moves.
- **Fast-forward** advertised only at a measured speed. It runs more fixed steps, never a bigger
  step.

## 7. Questions for Wrysk, in blocking order

Asked one at a time; recommendations are provisional.

1. **Whose lives does the player care about?** A few named colonists (3 → 6–12) / a large
   settlement run through labour and services / machines tending the land. *Recommend: a few named
   colonists.*
2. **What are colonists, and how big?**
   - What: native alien people living off the local web / visitors needing life support /
     artificial workers.
   - Size: small, about seedporter size (~0.5 m), so 512² feels big and today's animals are giants
     and real dangers / about human size, so 64 m is a homestead and a big map needs a coarser grid.
   - *Recommend: native, small, built as a fauna lineage. The species and look are his.*
3. **Where does the first slice run?** Today's wide world and camera / a new 256² square map / wait
   for 512² and a movable camera. *Recommend: today's wide world.*
4. **How harsh is the world?**
   - Readable local damage with costly recovery / frequent irreversible loss / forgiving.
   - Is a lost species gone (unless tech brings it back), or does slow edge immigration exist
     behind an off-by-default knob?
   - *Recommend: readable local damage; lost means lost, with immigration as an off knob.*
5. **What drives progress?** Study species and places, then pay labour and material / a research
   bench and points / ecological milestones. *Recommend: study.*
6. **What is the dig/build unit?** Single 0.125 m voxels / 2×2×2 blocks (0.25 m) / 0.5 m blocks.
   *Recommend: 0.25 m blocks.* They keep the 0.125 m look and need 8× fewer edits.
7. **What is the first complete experience, and what happens when the player stops watching?**
   - A finite scenario: settle and get through one scarcity, then keep playing / an open sandbox /
     restore a damaged place.
   - When the player leaves: pause on close / keep running.
   - *Recommend: a finite scenario that pauses on close.*
8. **Where does terraforming sit?** An optional local water branch after the core loop / its own
   barren-to-biome mode (closer to path 1) / not at all. *Recommend: the local branch.*
9. **Which camera does the big map use, and where does VR sit?** Elevated ortho with rotation and
   cutaway, then a perspective study / free perspective from the start / VR first. *Recommend: ortho
   with rotation first; VR as its own track after the frame handoff.* The look is his.

**Defaults taken unless he vetoes:**
- Indirect control (designations and priorities), with emergency orders and drafting later.
- No eco-health score or forecast meter. The world, field-guide trends and notices carry the
  warning.

## 8. Decisions (Wrysk's calls)

- **Q1, whose lives (2026-10-19): a few named colonists, each a real animal in the sim, with a jobs
  system.** Wrysk: "lets go with (A) for colonists being real animals that are part of the sim plus a
  jobs system. however, i would really like to see if we could get this number to scale up to 100 or
  so. but 1-2 dozen for the first spike works as an initial target". So: the first slice targets 1–2
  dozen colonists; the count should scale toward ~100 (scale lane SC5). Option A as put to him:
  colonists eat from the same web as the wildlife, can be taken by the pack, sleep and die like
  everything else; a job system per colonist.
- **Lore (Wrysk, 2026-10-19, "fyi for lore"):** "this is gonna be like a weird astroid belt around a
  red dwarf so we can think of each asteroid as its own micro world. and somehow theres gravity and
  atmosphere.. lol". Each map is one asteroid, a world of its own.
- **Q2, size (2026-10-19): about 1 m, 8 voxels tall.** He'd pictured humans, but sees that smaller fits
  this world and keeps the animals dangerous: "like if frondgraders are kinda cow sized.. and veilhounds
  liek saberteeth... loftstriders as mammoths. where would 1m, or 8 vox tall land them?" Then, on the
  drawn models: "seedporter models are more than 2 voxels high? liek their heads alone are 2 voxels. 1m
  seems about right to me then." Drawn model heights (0.125 m voxels): frondgrazer 4, Veilhound 6,
  lanternjaw 5, perched seedporter 9 (incl. tail), loftstrider 28; the sim's body boxes are smaller
  (seedporter 0.2 m). Colonists are humanoid settlers by his picture; the look is his (a rough model and
  lineup were requested, COLONIST-ROUGH). At ~13 kg, 100 colonists eat roughly what 30 people would.
- **Q3, where the first slice runs (2026-10-19): today's wide world and camera.** Wrysk: "sure that
  works. we dont need to fit all 2 dozen on the wide map but enough to get a sense." So P1 holds as
  many colonists as the strip comfortably carries, not the full 1–2 dozen.
- **Resources (Wrysk, same message):** "plant food isnt the only resource they need tho. also like
  wood and stone, and meat.. then maybe others depending on how the tech tree shapes out. we dont
  currently have anything for ore deposits on the map for example, which would be a later thing."
  P1's items (fruit, wood, stone, meat, a meal; water as a volume) match. Ore deposits are a later
  map feature (a generator-placed rock material), shaped by the tech tree (P3).
- **Q4, harshness (2026-10-19): readable local damage with costly recovery; a lost species stays lost.**
  Put to him as option A: damage stays near where the colony harvested and shows over tens of minutes;
  easing off lets it recover (plants from seed, animals from survivors); a species that dies out
  entirely is gone unless a later tech (costed reintroduction, P5) brings it back. Plus a switch, built
  but off by default, that lets a lost species slowly return by itself (in the lore, eggs or seeds
  drifting over from neighbouring asteroids). Wrysk: "yup sounds about right".
- **Q5, what drives progress (2026-10-19): study.** Colonists study a species or place, which fills its
  field-guide entry and reveals a project that then costs labour and material (P3 as written). Wrysk:
  "yes on A. C works if we end up having a mode where its like a bare ateroid and the colonists are
  terraforming it". So ecological milestones (C) are kept for a possible bare-asteroid terraforming
  mode; that bears on Q8 (terraforming's place) but doesn't settle it.
- **Q6, dig/build unit (2026-10-19): single 0.125 m voxels if the engine can take it.** Wrysk: "block
  size id prefer stay .125 if possible but we'll see what our engine is able to handle. 25cm stair is
  kinda tall for a 1m person.." So P0's edit and speed readout measures a dig order's cost at 0.125 m
  (batched, below); 0.25 m blocks are the fallback only if that fails.
- **Engine lessons (2026-10-19, from design/7_Research/voxel-engines-2026-10-19.md, Minecraft and
  Veloren):** Wrysk agreed to the first three ("agree with 1,2, 3 probably unless you disagree"):
  1. one terrain change record (old→new material diffs, grouped by chunk) read by every system built
     from terrain, with a whole dig order applied as one batch (SC1);
  2. chunked terrain storage before 512² maps, and free water stored sparsely (only where water is);
  3. built walls, floors and doors as new terrain materials (each declaring its water behaviour);
     workstations and stores as entities pinned to a cell, with a per-chunk points-of-interest index.
  The ECS (bevy, already running the tick) holds the colony layer: colonists' colony data, jobs,
  claims, items, stores, buildings. Plants and animals stay in their stores, referred to by their
  stable ids, with a lifecycle feed (born, died, removed, eaten) and a spatial index for job search.
- **Lore, the Core (2026-10-19):** asked whether the high spring's pumped groundwater is natural or a
  progenitor machine that also explains the gravity and atmosphere; suggested the machine, revealed
  slowly (reads as natural until colonists dig deep). Wrysk: "yeah that works", calling it the Core.
  Game hooks: find it, study it, damage it (the stream fails: a crash pathway); in a bare-asteroid
  terraforming mode, waking it could be the first goal. He then asked to rethink the water cycle.
- **Water on big maps (2026-10-19):** the spring stays as a correction to a rain-led cycle (flows tuned
  later; design/backlog.md §17). Wrysk: "the new large colony maps might want to have more than one
  spring and with different or smaller volumes that trickle into a larger river/ lake system." A
  leaning for the 512²+ generator.
- **Q7, first experience (2026-10-19): a finite scenario ("get the colony through its first dry
  season, then keep playing"), pausing on close, as the demo.** Wrysk: "yeah that sounds fine. its not
  enough for a real game but its enough for a demo. i would try to make the scenario more complex. in
  particular i like timberborn's progression but would be cool if we can find a way to keep engagement
  after the scenario without just becoming a sandbox. and id tune the default difficulty more towards
  playing timberborn on hard more. even something like frostpunk could be a good influence to draw from
  with the psychological and societal aspect later." So: the demo scenario is richer than one squeeze;
  Timberborn's progression is the model; engagement after the scenario must not collapse into a sandbox;
  default difficulty like Timberborn on hard; Frostpunk's psychological and societal layer later.
- **Lore, the seasons (2026-10-19):** Wrysk: "the core is doing a maintenance cycle and circulates less
  water? this actually could fit into progression so like eventually it will just break and you have to
  rebuild it to bring back wetness". The dry season is the Core's maintenance cycle; a broken Core (stuck
  dry) is a progression beat, and rebuilding it restores the wet. Dry-season skies should read clear, not
  overcast ("being overcast all the time in the dry season will feel weird").
- **The long game (2026-10-19): the Core wearing out.** From the genre research
  (design/7_Research/colony-progression-2026-10-19.md, options 1 + 2): each dry season (the Core's
  maintenance cycle) runs longer and harsher as the Core wears out, warned by real signs in the world,
  until it breaks; studying the Core is the long thread and rebuilding it the big project. Wrysk: "yeah
  sounds like a plan". Next: needs that grow with the colony, with wildlife drawn to stores and middens by
  its own senses (no wealth counter). After the prototype: an asteroid chain, and Frostpunk-style society
  shown through what colonists do (no hope bar). Safeguard (Timberborn's failure): a P0 probe shows one big
  water store can't beat every dry season, since the wild web still has to survive it.
- **Q8, terraforming (2026-10-19): local water works in the main game; the bare-asteroid terraforming
  mode is its own later mode, unlocked by beating the main game.** Wrysk: "yah A for first mode. beating
  it would unlock terraform mode". Water works (channels, dams, wells, pumps, a condenser, soil making, a
  nursery, costed reintroduction; P5) cost real labour and can't beat a dry season alone; the terraform
  mode reuses them with milestone progress and waking a dormant Core.
- **Q9, camera and look (2026-10-19): a Timberborn-style free camera, drawn smooth and antialiased,
  with today's voxel edge rules.** He turned down quarter turns on a map that's tall in the middle and low
  at the edges: "its like just keep it a regular single facing world then. doesnt add much and makes it
  feel liek there are four separate worlds now linked on the edges. this is probably how we'll set up a
  world if we ever do run it on my led cube.. but this isnt the game for me. what would it take if we
  basically did timberborn style map and camera?" A render study (free-cam branch, dff702ee; sheets in
  art/gen/runs/free-cam-2026-10-19/quick/) drew one world in a smooth supersampled look and a low-res pixel
  look, with the edge rules on and off. Wrysk: "i cant tell you which edge effect i like.. do the one that
  we currently use. but smooth is a lot better look than the pixel version. pixel version would only work
  with like a crt post processing or screendoor effect". So our own wgpu renderer gets a free-camera core:
  orbit, tilt, zoom, pan, perspective and a max-visible-level slicer, smooth antialiased edges, and today's
  edge rules. The pixel look is dropped unless a CRT or screen-door pass is tried later. VR stays its own
  later track. Terrain rules for the free camera (SC2) are still his call.
  Falling water (2026-10-20): today's rule reads as glassy boxes from any side; asked for "a softer look", then
  from three candidates (no box edges / smoothed ribbon / soft sheet): "i guess C is okay. i dont love it though. might
  wanna keep the RC-WATER still and put it under a toggle or revisit later." So the soft sheet is the default, the
  original rule stays one toggle away, and the look is open to revisit (the smoothed ribbon gets cheap on meshed water).
- **Animals move into the ECS (2026-10-19), revising the engine lessons' "plants and animals stay in their
  stores" for animals.** The animals' ~30 override rules ran one after another only because each took
  write access to the whole animal store. Wrysk: "once again why i kept suggesting ecs, cuz it woulda
  forced us to better organize write access", and then: "we should try to get animals moved over the next
  couple days though". Plants stay in their store. The FAUNA-PAR cleanup (rules read a frozen view and
  their own body; shared writes go through claims) comes first, then the port.
- **Landing party and provisions (2026-10-22).** Asked how colonists should eat after the landing runs found them
  idle and hungry (a stone shelter stalled when every colonist went hungry with no food store), Wrysk: "shouldnt
  colonists land with enough provisions to get them through the first day or so? and id start with 3 tbh, but that
  can vary and depend on map size or adjust later." So a landing brings about a day and a half of meals for the party
  (a world day is 2 h of sim time) and the party is 3 colonists by default, both knobs. He also noted that landing
  needs a matured world, which the app's New world does not give yet: an open topic.

## 9. Risks, and what not to build

**Risks:**
- **The hook is absent, too slow or too opaque.** Covered by the P0 probe, a mature start, notices
  and fast-forward.
- **It's too harsh.** One mistake kills a save. Covered by refuges and reintroduction tech.
- **The baseline declines without the player.** Compare against no-harvest arms from the same
  saves.
- **Edits at gameplay rates.** Covered by batching, then SC1.
- **3× is unproven.** Measured in P0.
- **Ledger integrity.** Covered by booked transfers and the stock audit.
- **Lineage blast radius.** About 30 match arms per lineage, and colonists as prey upset the pack's
  balance.
- **Worker bugs that look like scarcity:** idle colonists, stale claims, permanent retries. Show
  blocked reasons.
- **Big maps:** memory and save peaks, founding cost, occlusion, and perspective in the pixel look.
- **Genre gravity** toward moods, raids and trade.

**Not for the prototype:**
- moods, relationships, social sim;
- raids, factions, trade, a wealth-scaled threat director;
- combat beyond today's wounds;
- clothing, temperature, disease, fire;
- power grids, metals, belts, industrial chains;
- gas or heat sims, or planetary atmosphere;
- learned brains;
- far-field animal cohorts;
- infinite streaming worlds;
- multiplayer, mods, campaigns, metaprogression;
- any eco-health score;
- new organisms without a missing role;
- VR or perspective before the hook is fun;
- 512² before the slice works.

## 10. Reuse from the 2026-09-16 game roadmap

**Keep:**
- interventions as explicit world commands;
- a separate game layer that authorises commands;
- points never in food or fluid equations;
- progress, budget and resources kept apart;
- devices with real intake, outlet and capacity;
- fast-forward by more fixed steps;
- sim time and display lighting kept separate;
- branches of ecological possibility rather than "+10 % yield".

**Leave for path 1:**
- genome points and gene editing;
- the barren-terrace opening;
- neural creatures as a feature;
- the naturalist assistant.
