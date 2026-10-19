---
design_status: exploration
last_reviewed: 2026-10-19
decision_refs: []
---

# Colony-sim prototype roadmap (Opus draft, 2026-10-19)

This is one of two independent drafts; the other is Astra's. It is exploration only and decides
nothing. It was written against main at `c2a93eb2`. Lore was down (its daemon was stale), so the
code pointers come from graft and direct reads. No code was changed and nothing was run. "The
colony-sim game" and "colonists" are placeholders. The tree-guard *colony* in
`design/colony-plan-2026-10-18.md` is an animal lineage, a different thing.

## Summary

1. **Prove the hook before paying for scale.** First test it with a scripted harvester and no
   colonists at all. Then build a thin slice on today's wide world (80 × 12 m) with today's camera.
2. **Colonists are animals with a job layer.** They are a new fauna lineage that eats, sleeps, flees
   and dies like the rest, so their food, their predators and their corpses are real ecology for free.
3. **Every harvest is a booked transfer out of a stock the sim already conserves** (wood, foliage,
   fruit, meat, water, soil, mineral). The crash comes from gates the world already has: canopy
   gaps, predators holding numbers, moisture and the mineral loop. Never from a meter.
4. **Phases.** P0 probes (S–M), P1 slice (L), P2 economy (L), P3 tech (M–L). A scale lane runs
   alongside (edit invalidation, square maps, 512² storage, camera; XL in total), and the two meet at
   P4, the big map (L). Terraforming (P5, M–L) is cheap here, because the hydrology commands
   already exist.
5. **Biggest risk:** the web may be too generous to dent (plants run about 10³× too large per animal),
   or the crash may be too slow or too opaque to feel. The P0 harvest probe answers this first.

---

## 1. Starting point

Wrysk's path 2 (2026-10-18): a colony sim "on much larger maps" with a movable perspective camera,
"where the hook is that taking materials from the environment affects the ecology in a real way and
taking too much will cause it to crash". It might also become a VR ambient version of the world.
The ambient piece came first ("ambient first, game later", 2026-09-17), and it keeps its own
display: colonists and game UI never appear in the ambient worlds.

**The scale facts that shape everything.** All are at `voxel_m = 0.125`.

| Map | Footprint | Floor vs wide | What today's balance puts on it |
|---|---|---|---|
| wide (640·128·96) | 80 × 12 m | 1× (960 m²) | one Veilhound pack, one loftstrider family (Wrysk, 2026-10-09) |
| 256² square | 32 × 32 m | ~1.1× | about the same |
| 512² square | 64 × 64 m | ~4.3× | ~4 packs, ~4 families; 33.5 M voxels (Astra §0) |
| 1024² square | 128 × 128 m | ~17× | 134 M voxels; memory roughly ×4 again |

A 512² map is not orders of magnitude bigger than today's world; it is about 4× the wide world.
For comparison, RimWorld's default map is 250 × 250 cells, each roughly one pawn wide (recall, not
verified). How "big" the map feels therefore depends mostly on **how big a colonist is** (§5, Q2).

**Settled calls this roadmap respects:**
- D-0005: Godot owns the app and the Rust renderer draws the world.
- D-0006: the neon pixel diorama UI.
- From memory and ledgers (not in the canon ledger): the camera decides drawing only, so ecology
  never depends on what is watched; every ecological number is a knob; eaters hold numbers; new
  organisms are alien; behaviour comes from shaping situations; the look is Wrysk's call; plant
  pace stays at the 10 h year; the fast-forward display mode may switch the training
  optimisations on (`fidelity-map-2026-10-18.md` §0).

---

## 2. The core loop

**Minute to minute**, the player reads the land and gives orders. They mark a vaulttree to fell,
a lanternberry thicket to strip, a frondgrazer to hunt, a bank to dig into for a shelter, and a
pool to draw water from. Colonists carry the orders out by walking the real route graph, carrying
real mass at real motor cost, and eating and sleeping on the same gut and rhythm as every animal.
The player also reacts to what the world does: the Veilhound pack sniffing around the meat store,
a storm, a dry spell, a colonist cornered at dusk.

**Hour to hour** (one session at 3×–6×, a third to half of a 10 h year), the ecology answers with a
lag:
- the felled grove doesn't come back, because vaulttrees establish only in open gaps, slowly;
- the loftstrider family, which browses 0.8–3.5 m up, thins out;
- seedporters lose their high roosts and their fruit;
- dead wood the colony hauled away never feeds the glowcaps, so the capgnawers fade;
- hunting the Veilhounds lets frondgrazers boom, and the turf meadow is grazed bare;
- hunting the frondgrazers instead turns the pack toward the colony;
- pumping through the dry season shrinks the lake, and the siphonreed fringe and the snails go;
- harvests carry mineral away, so patches that are never fed back grow poorer each year.

The player learns to read the world and manage it: rotate harvest zones, leave refuges, keep
some predators, return waste and compost to the soil, cultivate instead of strip, and place water
works.

**The hook** is that the colony's needs grow faster than any one patch regrows. Every
efficiency the player unlocks is also a faster way to empty a stock. The tension comes from real
stocks crossing real thresholds (§2.1). There is no hostility meter. Against the Storm's
woodcutter "Hostility" is the nearest genre example
([Steam discussion](https://steamcommunity.com/app/1336490/discussions/0/3592213151644236261)),
and its abstraction is exactly what Cubarium can do without. Eco (Strange Loop) is the closest
precedent for real over-harvesting with extinction
([PC Gamer](https://www.pcgamer.com/uk/eco-is-an-open-world-survival-game-that-will-let-you-destroy-the-planet)).

**Terraforming, as an option, not a given.** Later tech lets the player reshape the hydrology:
channels, dams, wells, pumps, condensers. They can also build soil from compost and rock, and bring
species back. The world can then hold more colony than its natural carrying capacity, or be
repaired after a crash. Cubarium already simulates the parts that make this real: free water,
per-column soil buckets, the aquifer and the closed atmosphere. Timberborn's droughts and stored
water ([wiki](https://timberborn.wiki.gg/wiki/Drought)) and Terra Nil's restoration phases
([80.lv](https://80.lv/articles/terra-nil-an-upcoming-reverse-city-builder)) are the references.

### 2.1 Crash pathways the world already has

| Harvest | Stock it draws (code) | Gate that turns it into a crash | Visible consequence, and lag |
|---|---|---|---|
| Fell vaulttrees | `Stand::wood/foliage` (`crates/cubarium-voxel-flora/src/lib.rs:299`) | establishes only in open gaps, slow, long-lived (`lib.rs:151-154`) | loftstriders and seedporters decline over hours; glowcaps lose future dead wood |
| Strip fruit | lanternberry stands | fruit is 54 % of seedporter intake (`ecology-roles-2026-10-09.md` §1) | seedporter starvation over hours |
| Haul dead wood | `Ground::dead_wood` (`lib.rs:623-632`) | the glowcap eats dead wood; the capgnawer eats caps | the decomposer chain fades |
| Hunt grazers | frondgrazer, loftstrider bodies | predators hold numbers; the Veilhound switches prey | the pack hunts colonists or livestock |
| Kill Veilhounds | the pack | its kills are 68 % bellwing, then frondgrazer (`ecology-roles` §1) | grazer and bellwing booms, then bare turf |
| Draw water | free water, soil buckets, aquifer (`crates/cubarium-voxel/src/world.rs:60-115`) | siphonreed needs settled standing water; drought lock | the wetland edge dies in the dry season |
| Dig soil | `Material::Soil` with its `Ground` mineral and seed bank | rock bears only stonecushion | bare scars that stay bare |
| Any biomass export | `Ground::mineral` (`lib.rs:602-612`) | closed mineral loop; inputs only from founding seed and seep (`lib.rs:3937-3990`) | slow fertility decline over years unless waste returns (`Flora::deposit`, `lib.rs:5335`) |

**These need checking, not assuming.** The 2026-10-09 baseline had frondgrazer intake at 29× upkeep
with 0.5–1.3 % leaf offtake, and the parameter audit found plants about 10³× too generous per
animal. A few colonists eating may barely register. Structural harvests (trees, soil, water,
predators) are the likelier hook. P0's probe measures this.

---

## 3. System inventory

Sizes: **S** = 1–3 worker packages (under a week); **M** = 4–8 (1–3 weeks); **L** = 8–20
(3–8 weeks); **XL** = 20+ packages, or open research.

| System | State | What exists (pointer) | Gap | Size |
|---|---|---|---|---|
| Voxel world, water, ledger | **exists** | `cubarium-voxel`: `SetMaterial` keeps water and displaces the excess (`world.rs:81`); `AddWater`, `WithdrawPore`, `ChargeAquifer`, `AddAtmosphere`, `SetOutlet`; per-column soil buckets (575b5958) | only 4 materials, `Air/Bedrock/Rock/Soil` (`material.rs:7-15`); no built materials | M |
| Plants as stocks | **exists** | 9 species, `Stand` wood/foliage/reserve, `Ground` mineral/litter/dead wood/carrion/seeds (`flora/src/lib.rs:299, 602`); groundcover field in flight | harvest as a booked transfer to a colony owner | S per source |
| Animals | **exists** | 9 lineages; body, motor, gut, senses, sleep, rhythm, calls, intent menus (`design/behaviour-ai-2026-10-11.md` §2.2); temperament dials (merged d9edf7b3) | nothing for a colonist; about 30 founder match arms per new lineage (`colony-plan` §1) | — |
| Colonists: body | **missing** | can reuse all of the above as a lineage | lineage, body plan, diet, the hunters' prey tables (`fauna/src/body.rs:1955-2004`) | M |
| Colonists: needs | **partial** | hunger (gut), rest (sleep, rhythm), fear (flight) | shelter, safety, maybe warmth (`WeatherView::temperature_c`, `voxel/src/weather.rs:55-76`) | S |
| Colonists: jobs and AI | **missing** | the intent-menu pattern; rules drive every animal (brains parked) | job queue, assignment, reservations, carrying, hauling, work priorities | L |
| Colonists: pathing | **partial** | shared chunked L0 route graph with per-lineage bits (S2 c2a93eb2); local rebuild on edits (S3 19b8ae41, near merge) | a colonist bit; climb edges for built ladders and ramps; HPA* (S8) for long trips | M |
| Other units | **missing** | populate/calve/lift/move god tools (`voxel-sim/src/edit.rs:1081-1114`) | livestock (taming state, pens), the tree-guard colony (planned, not built) | M each |
| Items and stores | **missing** | conserved stocks to draw from | items as named masses of real stocks; colony stores as a ledger owner | M |
| Crafting and production | **missing** | — | recipes as mass conversions with losses to litter; workstations | M |
| Building and digging | **partial** | `SetMaterial`; the edit log (S1); console `m x y z material` (`crates/cubarium/src/voxel/mod.rs:3847`) | designations, blueprints, build time, built materials, furniture as entities; whole-world invalidation still in the live grid, GPU snapshot, lend and sky cache (§4, SC1) | L |
| Tech tree | **missing** | the 2026-09-16 branch table (`design/game-roadmap-2026-09-16.md` §4) | node data, research loop, unlock gates | M–L |
| Terraforming | **partial** | water commands, aquifer, atmosphere, outlet, terrain edits | devices with real intake and outlet (pump, condenser), soil making, species reintroduction as tech | M–L |
| Threats and events | **partial** | Veilhound predation, kicks and wounds, storms, lightning strikes (`WeatherView::last_strike`), dry season, night | colonists as prey; alerts; livestock raids | S–M |
| UI and controls | **partial** | Godot shell: new world, saves, settings, pause, speed, inspect, live field guide, notices (`game/ui/`) | designation brushes, build menu, colonist bar, work tab, stock readout, alerts | L |
| Camera | **partial** | elevated orthographic view, zoom, 2-D centre (`crates/cubarium-godot/src/renderer.rs:148`), pick (`:211`) | rotation, cutaway for burrows and caves, perspective, VR | XL |
| Save and load | **exists** at today's size | slots, autosave, async write after a clone (`cubarium-session/src/session.rs:1632-1678`) | colony state in the save; at 512², a full clone and no compression (Astra §1.4) | S now, L at 512² |
| Big-map performance | **partial** | water table, route S0–S3, nest index, groundcover in flight | square terrain generator, chunk storage, coherent chunk saves, regional groundwater, sleeping water, founding cost | XL |
| Tooling | **partial** | census, vitals, life records, observatory, labd ab/batch, params registry, scenario TOML (`edit.rs:735-949`), dev view | scripted colony managers for headless runs, harvest-pressure sweeps, colonist and job inspectors | M |

**Where the colony layer lives.** The session's `LoopHook` gets the world read-only
(`cubarium-session/src/hook.rs`), so it cannot host the game logic. Proposal: a new sim layer (a
crate beside flora and fauna) that owns items, stores, buildings, jobs and research. It steps
inside the voxel-sim tick with mutable access. Colonists live in `Fauna` as a lineage. Godot talks
to the layer through new session `edit`/`query` ops, as it does today (`session.rs:931, 995`).
The same layer then runs headless in the census for balancing.

---

## 4. Phased roadmap

**Rules for every phase:**
- Fresh worlds only; never migrate saves.
- Every colony number is a serde field and a registry row.
- Tests come from a separate opus-high pass.
- Runs go through labd.
- No change to the ambient display's defaults.

### P0 — Probes and spikes (S–M)

**Goal:** know whether the hook exists before building colonists.
- **Harvest probe.** A scripted harvester uses the existing edit ops (`remove_plant`, `thin`,
  `clear`, plus water withdrawals), each booked as an export. It removes trees, fruit, grazers,
  predators or water at set rates on the wide world, 8 seeds over one year, through labd. The output
  is a curve of harvest rate against outcome per pathway in §2.1, with the crash threshold marked.
  Before running it, write the whole-web budget and predicted thresholds down
  (`budget-before-tuning`).
- **Colonist body spike.** A placeholder lineage. It walks, eats lanternberry and meat, sleeps, and
  flees. The Veilhound can hunt it. It is placed and moved with the existing god tools.
- **Edit-cost and speed readout.** Dig N voxels a second on the wide world and record the per-edit
  cost across the route graph and its siblings. Also measure ticks per second at 3× with the
  fast-forward fidelity mode.

**Exit (internal):** at least two pathways crash at harvest rates 3–8 colonists could plausibly
reach, and recover under lighter harvesting. If none does, the slice waits on world changes
through roles (`balance-through-roles`), not on a meter.
**Depends on:** nothing new.
**Scale:** today's wide world.

### P1 — Vertical slice on the wide world (L)

**In:**
- **Colonists:** 3, fixed. Hunger, rest and safety come from the existing gut, sleep and flight.
- **Jobs:** fell, gather, hunt, dig, haul, build, craft, eat and sleep, plus a simple claim flag so
  two colonists don't take the same tree.
- **Items:** about 6, each a mass of a real stock: wood, fruit, meat, stone, soil, a meal.
- **Buildings:** 3. A store, a shelter (walls as a new voxel material with real porosity, light and
  route effects) and one workbench.
- **Harvest bookings** into the colony's ledger owner. Meals pass through the colonists' guts,
  waste goes back as litter, and corpses become carrion.
- **Godot:** click to fell or hunt, drag to gather or dig, place a blueprint, a colonist bar, a stock
  readout.
- **Notices:** for example, "no loftstrider seen at the east grove for two hours". They are
  computed from counts the observatory already keeps.
- **Speeds** 1× and 3×. Colony state goes into the save.

**Faked or left out:** no research (a dev menu grants two unlocks), no work tab (nearest job
first), no spoilage, no moods or social, no temperature needs, no camera rotation, no new
organisms.

**Exit (felt by a player):**
- In a 90-minute session at 3×, a player who strips the grove watches the loftstriders and
  seedporters decline, and can say why from the world and the field guide.
- A careful player keeps them.
- Ignoring the pack costs a colonist.

**Depends on:** P0, PATH-S3 merged, and edit batching: all digs and builds in a period commit as one
batch.

**Scale must be true:**
- On the wide world, tick p95 ≤ 50 ms at 1× and ≤ 17 ms at 3× (fast-forward fidelity allowed).
- An edit batch causes a hitch of at most ~100 ms, at most once a second.
- A save of the wide world with colony state takes under 2 s of sim-thread pause.

### P2 — Economy and management (L)

- **Logistics:** stockpile zones, reservations, a per-colonist work tab, and carry capacity that
  costs motor energy.
- **Production:** about 20 items and 15 recipes, still mass conversions.
- **Agriculture:** planting and tending stands. Seed items come from stores; a stand's growth stays
  the flora model's.
- **Closing the mineral loop:** compost and latrines put matter back through `Flora::deposit`.
- **Water:** wells that draw on soil buckets (`WithdrawPore`).
- **Rot:** food spoils at the carrion and litter decomposition rates, and wood walls slowly decay
  into dead wood. Both rates are real.
- **Colonists:** temperament gives each one a personality. Newcomers arrive only at a real cost (Q7).

**Exit:** a colony of 5–8 runs a full 10 h year (~3.3 h at 3×) on purpose. A careless one crashes,
and the fertility trend shows in the field guide.
**Depends on:** P1 and SC1 (digging-heavy play).
**Scale:** as P1 with 8 colonists, and their job search stays under 1 ms a tick.

### P3 — Tech tree and research (M–L)

- **Research by study (Q6).** Colonists spend time watching a species or a place, which fills its
  field-guide entry and unlocks related tech. Studying lanternberry leads to an orchard; the
  Veilhound, to scent fences; siphonreed, to water filters; glowcaps, to cave cultivation.
- **The tree:** 15–25 nodes in about four branches: gathering and husbandry, building and digging,
  water works, cultivation. Nodes are data-driven.
- **Points never enter food or fluid equations** (the 2026-09-16 rule).

**Exit:** two maps lead to different unlock orders. At least one unlock creates a new sustainable
relationship (glowcaps grown in a dug cave on hauled dead wood).
**Depends on:** P2. It can start alongside P2 once the item data settles.
**Scale:** none new.

### Scale lane (parallel from P1, mostly in `.claude/ledgers/scale.md`)

- **SC1, edit dependency footprint (M).** Local revisions for the live occupancy grid
  (`fauna/src/live_grid.rs:422-436`), the GPU snapshot (`cubarium/src/sink/gpu/snapshot.rs:214-218`),
  lend (`voxel/src/lend.rs:73-91`) and the sky cache (`voxel/src/world.rs:886-893`). This is
  pathfinding plan §10.
  - *Must be true:* one-voxel dig cost flat in map area, ≤ 10 ms amortised per edit on 512². A wall
    breach still updates everything downstream.
- **SC2, square-map terrain (L).** A constructive regional generator (Astra §4): 256² first (wide
  area, so today's balance holds), then 512².
  - The landform rule ("terrain never occludes terrain, peaks at the far edge") was made for the
    strip under a fixed camera. A square map with a movable camera breaks it, so it needs new rules,
    and that is an art call.
  - Founding cost must stay bounded (`voxel-sim/src/habitat.rs:620-721`).
- **SC3, 512² infrastructure (L–XL).**
  - chunk storage with implicit empty or uniform chunks;
  - coherent chunk snapshots with compression;
  - regional groundwater for separate catchments (the aquifer is one store today, Astra §2.4);
  - sleeping water, the groundcover field, HPA* (S8), a local interaction index.
  - *Must be true at 512²:* tick p95 ≤ 50 ms at 1× and 3× in fast-forward fidelity on the desktop;
    resident memory measured and budgeted (three arrays alone are ~1.4 GiB today, Astra §1.4); save
    pause ≤ 2 s.
- **SC4, camera (XL, research).** Rotation in 90° steps, a cutaway for burrows and caves, picking
  under both. Then a perspective study in the pixel-scale look, then a GPU frame handoff (today's
  bridge copies RGBA, `renderer.rs:113-136`), which VR needs.

### P4 — The colony sim on a big map (L)

The slice and P2–P3 move to 512². The settlement site becomes a choice. Catchments are separate,
so overcutting one valley doesn't crash the next. Travel time matters, which brings outposts, paths
and carried loads. The colony grows to 8–20 colonists.
**Exit:** where you settle changes how you play, and a crash is local, then spreads only along real
connections.
**Depends on:** P3, SC1–SC3, and SC4's rotation and cutaway.

### P5 — Terraforming branch (M–L)

- **Water works:** channels and dams are terrain edits. Wells and pumps use `WithdrawPore` and
  `ChargeAquifer`. A condenser moves water out of the atmosphere store, which is a transfer; any
  "import" is a named source.
- **Soil making:** compost plus rock gives soil.
- **Reintroduction:** a nursery for plants; animals moved with `lift`/`set_down` as costed actions.

**Exit:** a player turns a dry terrace into a wetland that feeds the colony, or nurses a crashed web
back.
**Depends on:** P3; its water parts can come right after P2.

### P6 — Other units and threats (M)

- Herded livestock: tamed frondgrazers need fodder, which puts pressure on the turf.
- The tree-guard colony defends its nest trees, once that lineage is built.
- Pack pressure on herds; dry seasons and storms as the event layer.
- Drafting colonists for defence.

**Exit:** a herd is a real choice with an ecological cost.

### P7 — Prototype polish (M)

One scenario start, light onboarding, a balance pass with scripted colony managers run headless
through labd (greedy, careful, random), performance hardening and save robustness.
**Exit:** someone new plays for 2 hours and can explain a crash they caused.

**Order:** P0 → P1 → P2 → P3 → P4, with P5 and P6 able to land after P2 or P3. SC1 must be done
before P2, and SC2–SC4 before P4. **A playable prototype on today's world is P0–P3 plus a light
P7. A big-map prototype adds the scale lane and P4.** VR is a separate track after SC4's frame
handoff.

---

## 5. Design questions for Wrysk

They are ordered by how much each blocks, and are to be asked one at a time.

**Q1. Where does the first playable slice run?**
- (A) Today's wide world and today's camera. The colony works the cliffs, groves and lake of the
  80 × 12 m strip.
- (B) A new 256² square map, which has the wide world's area and balance but needs a new generator
  and camera rules.
- (C) Wait for 512² and a movable camera.

*Recommendation: A.* It tests the hook with no renderer or terrain work, and today's balance was set
on exactly this world. B and C come after the hook is shown to be fun.

**Q2. Who are the colonists, and how big are they?**
- (A) About human size (~1.7 m). A 64 m map is a homestead, and a RimWorld-like area needs
  1024²–2048² with coarser sim voxels, the lowest-confidence scale item.
- (B) Small, about seedporter size (~0.5 m). A 512² map at today's 0.125 m feels big. Today's
  animals become giants and real dangers: the loftstrider a colossus, the Veilhound pack a terror.
  Burrows dug at today's voxel size make sense.
- (C) Drones with no needs. That is a logistics game, not a colony sim.

*Recommendation: B, built as a fauna lineage in either case.* What they look like and what species
they are is his call. Small colonists eat less, so the P0 probe should test colonist demand at both
sizes.

**Q3. How does the player command them?**
- (A) Indirectly, through designations and work priorities, as in RimWorld and Dwarf Fortress.
- (B) Directly, with RTS orders.
- (C) Indirectly, plus "draft" for direct control in a fight.

*Recommendation: A in the slice, becoming C at P6.* Indirect command keeps colonists acting as
animals in a world, rather than as units.

**Q4. How does the player see a crash coming?**
- (A) The world itself, plus field-guide trends and colonist notices ("haven't seen the loftstriders
  in a day").
- (B) An explicit ecology-health overlay or forecast.
- (C) An abstract pressure meter, like Against the Storm's Hostility.

*Recommendation: A.* B is his call as a look question. C breaks "shape situations".

**Q5. What is the unit for digging and building?**
- (A) Single 0.125 m voxels.
- (B) 2×2×2 blocks (0.25 m).
- (C) 0.5 m blocks.

*Recommendation: B.* It matches the possible coarser sim grid he leaned toward, keeps the 0.125 m
look on screen, and reduces the edit count by 8×.

**Q6. What drives progress?**
- (A) Research time at a bench, as in RimWorld.
- (B) Studying species and places, which fills field-guide entries.
- (C) Ecological milestones, like the 2026-09-16 genome points.

*Recommendation: B.* It sends colonists out near dangerous species, so the tech tree grows out of the
web rather than sitting beside it.

**Q7. On a closed map, is a lost species gone?**
- (A) Yes, unless the player brings it back with tech.
- (B) Slow immigration at the edges, as a real boundary flux behind a knob that is off by default.
- (C) Respawn.

*Recommendation: A, with B as an off-by-default knob.* C makes the hook hollow. The same choice
covers where newcomer colonists come from.

**Q8. Where does terraforming sit?**
- (A) As a late tech branch in the colony sim (P5).
- (B) As its own mode, a barren-to-biome campaign closer to path 1.
- (C) Not at all.

*Recommendation: A.* It is cheap because the water commands exist. Keep B for path 1.

**Q9. What camera does the big map use?**
- (A) Elevated orthographic with 90° rotation and a cutaway.
- (B) Free perspective.
- (C) VR first.

*Recommendation: A first, then a perspective study.* Keeping the pixel look under perspective is
unsolved, and the camera's look is his call.

---

## 6. Risks, and what not to build

**Technical:**
- **Edits at gameplay rates.** On the terrarium, a route patch costs 51 ms per dig (212 ms for a
  whole rebuild; `.claude/ledgers/scale.md`, PATH-S3), and four siblings still invalidate the whole
  world (Astra §1.2). Digging colonists will hit this constantly. Batch edits in P1, then do SC1.
- **Fast-forward speed.** A late wide-world tick is 27.9 ms on 2 threads, 23 ms of it fauna
  (scale ledger). 3× needs ≤ 17 ms. Whether more threads plus the fast-forward fidelity mode gets
  there is unmeasured; P0 measures it.
- **Ledger integrity.** God-tool ops such as `populate` create matter, so they must never become
  gameplay. Every harvest and build is a booked transfer, tested at the ~1e-12 residual the flora
  ledger holds today.
- **Lineage blast radius.** Each new lineage (colonists, later livestock) touches about 30 match
  arms. Colonists as prey can also upset the tuned pack balance.
- **Big maps.** Memory and save peaks at 512², founding cost, occlusion on square maps (the landform
  rule no longer holds), and perspective with a pixel look. These are open problems, not engineering
  tasks.

**Design:**
- **The hook may be absent or invisible.** Too-generous plants, a slow year, or causes buried in a
  nine-species web would make crashes feel random. Mitigations: the P0 probe, high pressure on a
  small slice map, fast-forward, and notices.
- **The hook may be too harsh.** Permanent extinction on a closed map can turn one mistake into a
  dead save. Mitigation: refuges in the terrain and the P5 reintroduction tech.
- **Genre gravity.** Moods, raids and trade could swamp the ecological identity. Keep each phase's
  exit criteria about the web.

**Scope:** colony sims are enormous. Without the cuts below, the prototype never ends.

**Not for the prototype:**
- moods, social or relationships;
- raids, factions, trade;
- a wealth-scaled threat director;
- combat beyond today's wounds and kicks;
- clothing and temperature;
- disease and fire;
- power grids, metals, industrial chains;
- learned brains for colonists (parked);
- far-field cohorts or level of detail for animals;
- multiplayer and mods;
- VR, or perspective before the hook proves fun;
- any eco-health score;
- any new organism unless a role is missing;
- 512² before the slice works.

---

## 7. Reuse from the 2026-09-16 game roadmap

**Keep:**
- interventions as explicit world commands;
- the sim emits events, and a separate game layer authorises commands;
- progress points never enter food or fluid equations;
- keep three things apart: progress, budget, simulated resources;
- devices with real intake, outlet and capacity;
- fast-forward by more fixed steps, never a bigger dt;
- simulation time, solar phase and display lighting stay separate;
- branches of ecological possibilities rather than "+10 % yield".

**Does not fit path 2:**
- genome points from births, and editing lineages' genes (the evolution game, path 1);
- the barren-terrace opening (a terraforming campaign, Q8 B);
- neural creatures as a selling point (brains are parked);
- the naturalist assistant.

## Sources

- **Repo:**
  - `design/0_Canon/DECISIONS.md` (D-0005, D-0006)
  - `design/7_Research/fidelity-map-2026-10-18.md` (§0, §14–16)
  - `design/7_Research/astra-scalability-2026-10-18.md` (§0, §1.2, §1.4–1.6, §2, §4)
  - `design/pathfinding-plan-2026-10-18.md` (§0, §9–11)
  - `design/groundcover-field-plan-2026-10-18.md` (§8–9)
  - `.claude/ledgers/scale.md`
  - `design/game-roadmap-2026-09-16.md`
  - `design/ecology-roles-2026-10-09.md` (§1)
  - `design/behaviour-ai-2026-10-11.md` (§0, §2.2)
  - `design/colony-plan-2026-10-18.md` (§1)
  - `design/7_Research/game-ai-research-2026-10-14.md`
  - `game/README.md`
  - the code pointers inline.
- **External:**
  - [Against the Storm hostility (Steam discussion)](https://steamcommunity.com/app/1336490/discussions/0/3592213151644236261)
  - [Eco (PC Gamer)](https://www.pcgamer.com/uk/eco-is-an-open-world-survival-game-that-will-let-you-destroy-the-planet)
  - [Timberborn drought (wiki)](https://timberborn.wiki.gg/wiki/Drought)
  - [Timberborn Update 5 badwater (Mechanistry)](https://mechanistry.com/press/timberborn-launches-update-5-badwater)
  - [Terra Nil (80.lv)](https://80.lv/articles/terra-nil-an-upcoming-reverse-city-builder)
  - [RimWorld raid points (wiki)](https://rimworldwiki.com/wiki/Raid_points), the wealth-scaled
    director this draft argues against
  - [Farthest Frontier fertility and rotation (PC Gamer)](https://pcgamer.com/farthest-frontier-crop-rotation-guide)
