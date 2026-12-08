---
design_status: exploration
last_reviewed: 2026-10-31
---

# Shared maps for the animals' searches: a staged plan (FAUNA-MAPS)

Wrysk, 2026-10-31: "yeah definitely do the shared map fix" (`design/sim-speed.md`, "What may change for speed", Sim speed, an
order of magnitude). This is the design for idea 2 of
`design/7_Research/sim-order-of-magnitude-2026-10-31.md`: animals read shared, slowly refreshed
world maps instead of each searching nearby faces. It is a plan for builders, in stages. Nothing
here is built.

Conventions:
- A tick is 1/20 s. "Wall" is milliseconds of the tick's critical path, and "CPU" is milliseconds
  summed over workers. The profile's `fauna-rules` rows are CPU (`crates/cubarium-voxel/src/profile.rs:652-657`).
- Paths are repo-relative, and spans are as of main 07d790fb. The code is fab7256e's. The doc
  commits since then change no code.
- Every saving is a prediction from the measurements named next to it.

## 0. What the measurements say

The baseline is current main's code at the SHRED-EAT tip (6c9e2710). It is a 512² torus at
0.125 m, dry, 12 threads, minutes 91–122, loaded from the fauna-grow-3 seed 1 save at minute 90.
These are means of the census's per-minute lines in
`runs/sim-shred-eat-2026-10-28/run/seed1/tip/err.log` (main checkout).

| part | ms a tick | kind |
|---|---:|---|
| tick | 50.6 | wall |
| water (runs beside plants and animals) | 25.7 | wall |
| flora | 11.6 | wall |
| fauna | 37.7 | wall |
| … sense: windows 6.9 (window_read 4.6, remote 0.7), observe 0.9, reflex 16.3 | 24.2 | wall |
| … maintenance 4.0, act 4.5, births 3.0, field 1.3, sync 1.2 | | wall |
| reflex = warm 5.0 (serial) + serial lane 5.0 + apply 0.5 + the parallel decide pass ≈ 5.8 (the remainder) | 16.3 | wall |
| decisions (`intent` runs) | 315 a tick | |
| the decide rules, top level | 19.7 | CPU |

Four findings shape the whole plan.

1. **The most expensive rule is the seedporter's, not the bellwing's.**
   - `glider_fruit` costs 9.9 ms CPU over 9.2 runs a tick, or **1,070 µs a call**. That is half of
     all rule time.
   - It is the glider fruit search, and only the seedporter is a glider (`body.rs:3199`). The
     rule's guard is `driven && prey && glider` (`step/controllers.rs:451`), and `prey` excludes
     flyers (`step/controllers.rs:368-369`).
   - The research note grouped it with the bellwings. Moving flyers to 0.25 s does not touch it.
2. **The serial lane is the seedporter deciding twice.**
   - The seedporter's `catch` reaches the live layer through `with_live`
     (`step/controllers.rs:673`). `with_live` bails a frozen decision unconditionally
     (`own.rs:368-372`). It happens after `glider_fruit` has already run (`step/controllers.rs:453`),
     and the whole decision runs again in the serial lane (`step/controllers.rs:293-300`).
   - `catch` runs 8.67 times a tick, which is twice per bail: 4.34 seedporter bails. Add the
     Veilhound's `pack` (0.42) and the lanternjaw's `patrol` (0.12) and the total is 4.88 bails,
     against `serial`'s 4.87 bodies a tick.
   - So the serial lane's 5.0 ms of wall is about 4.3 re-runs of a 1.07 ms `glider_fruit`.
3. **The cost is in O(world) queries and per-tick refreshes of slow data.** Neighbours
   re-searching the same ground matters much less.
   - The seedporter's stand searches scan an x strip across the whole z extent
     (`glider.rs:2791-2815`, `stands_in_columns`). At a 16 m sight on a 64 m torus that is 259 of
     512 columns, so about 97,000 of the world's 191,000 stand records per call.
   - Its fallbacks scan every stand and every cover face by id (`glider.rs:2620-2621` and
     `glider.rs:2164`). Its larva sight loops over every larva host in the world
     (`glider.rs:2305`).
   - Three shared caches refresh every tick although their inputs change once per plant step
     (40 ticks, `cubarium-voxel-flora/src/lib.rs:3669-3685`) or slowly:
     - the beacons, 2.9 ms serial: their stamp is the plants' tick, which moves every world tick
       (`light.rs:585-590`, `cubarium-voxel-flora/src/lib.rs:6450-6455`);
     - the occupancy grid's stand diff, 4.6 ms wall: every stand and ground entry is compared on
       every stage (`live_grid.rs:570-600`);
     - the route graphs' water read and deep-node resolve, 2.0 + 2.6 ms serial: keyed per tick at
       `lib.rs:6424`, with the read at `lib.rs:5995-6011` and the resolve at `lib.rs:6467-6478`.
4. **Fauna savings show in the tick until the plant-and-animal leg meets the water leg.**
   Water (25.7) runs beside flora plus fauna (11.6 + 37.7, partly overlapped). Up to about 20 ms
   of fauna savings shorten the tick nearly one for one. Below that, water sets the tick unless
   ideas 1, 4 or 5 shrink it.

One more correction: there is no warmth search. The `warm*` rows are the cache warm-up before the
parallel pass (`step/controllers.rs:318-352`), and no rule seeks warmth, shade or basking (none
in the crate).

So the plan has two kinds of map, plus two existing ones put on their own clocks:
- **Where-is indexes**: what lies in each 1 m block. They replace strip and whole-world scans.
  They are exact: the same candidates reach the same per-body tests.
- **How-far fields**: walk distance to a resource over a lineage's route graph, the "Dijkstra map"
  of the research note. They replace bounded scans plus up to 16 route searches. They are
  approximate.
- **Existing shared maps put on a clock**: the occupancy grid and the beacons follow the plant
  clock plus a per-tick change list, and the route water mask goes on a water clock.

## 1. Inventory of the searches

Costs are CPU ms a tick, with µs a call where the profile gives runs. "Individual" means inputs
only that body has; "world" means what any neighbour would compute the same.

### The seedporter (glider), 37 bodies

| search | where | looks for, reach | how often | cost | individual / world |
|---|---|---|---|---|---|
| fruit by sight (`fruit_reflex` → `fruit_by_sight` → `fruit_offers`) | `glider.rs:2049-2143, 2581-2633, 2227-2352` | Fruiting climbable stands, fruiting wall vine faces and larva hosts. Reach is sight: 16 m by day, 3 m at night (`body.rs:7650-7655`). | Each decision: about 4.9 a tick, plus 4.3 serial re-runs | `glider_fruit` 9.9 (1,070 µs) | Individual: eye pose, a 90° half-angle field, cravings (`crave`), shun list, food memory. World: the stands, cover and hosts in reach, and line of sight. |
| … strip scans | `glider.rs:2247` (stands), `:2273` (wall faces), `:2305` (every larva host) | Everything in the x strip, or the whole world | Each call | Most of the 1,070 µs (split unmeasured) | World |
| … the remembered-fruit fallback, and the walk into a vine face | `glider.rs:2620-2621`, `:2164` | One id, by scanning every stand and every cover face | Each call that reaches them | Inside the above | World, looked up by id |
| tree check (`check_tree`, `vine_hosts_within`) | `glider.rs:2425-2491, 2498-2548` | Hosts that may hold hidden food, within `check_search_m` 16 m (temperament-scaled, `body.rs:1572`); strip scans | When no food is in sight | Inside `glider_fruit` | Individual: memory of checked hosts, aim, shun list. World: the hosts. |
| roost (`roost_reflex`, `roost_target`) | `glider.rs:1617-1673, 1861-1949` | Safe vaulttree crowns within `roost_budget_m` 12 m (strip), every ledge (the whole list is cloned per call, `own.rs:700-711`), and climbable stands within 4 m | At rest hour or in a downpour | `roost` 0.55 (60 µs) | Individual: reserve allowance, shun list. World: crowns, ledges. |
| refuge stand (`refuge_step`) | `glider.rs:2742-2758` | The nearest climbable stand, strip | Inside `flee`, when threatened | Small | World (the threat itself is live) |
| catch (`hunt::catch_step`) | `hunt.rs:1236-1360` | A prey in its strike capsule, a carcass meal, a foray to sensed prey | Each daytime decision | `catch` 0.31; it causes the serial lane | **Live prey sense: stays** |

### The ripple-snail and the other walkers (`step/controllers.rs`)

| search | where | looks for, reach | how often | cost | individual / world |
|---|---|---|---|---|---|
| thirst (`water_faces`, `to_water`) | `:1183-1193, 1253-1303` | Standing-water faces within `water_search_m` 4 m (`body.rs:1788`), at most a step up | Thirsty and ashore | `water` 0.17 | Individual: own site and height. World: support, depth. |
| shore eggs (`shore_faces`) | `:1496-1617` | Shore egg faces within `egg_search_m` 4 m. Each must be affordable by its drying clock, and its nest uncrowded. | Ready to lay | `shore` 0.26 | Individual: dryness clock, readiness. World: moisture, water. Live: NEST-INDEX crowding. |
| roam (`RoamFilm`) | `step/reflex_scan.rs:28-92`, `:1645-1692` | The land face with the most film per metre within `roam_search_m` 1.5 m (`body.rs:1795`), else the nearest wet land | Roam hours (night, rain) | `roam_reflex` 2.88 (164 runs, 15 taken, about 190 µs each) | Individual: pose (the score is per metre from it). World: support, water margin, moisture, film. |
| graze (`film_faces`) | `:1331-1369, 1406-1482` | Richer film per snail within `graze_search_m` 1.0 m. The crowd comes from a full-roster scan per call (`:1359-1365`). | On a grazed face | `graze` 1.40 (9 µs) | Individual: own film, pose. Live: crowding. |
| shallows (`shallows_target`) | `:1778-1903` | A face it wades, within `shallows_search_m` 8 m (`knobs.rs:260`) | In water too deep | `shallows` 0.03 | World |
| every reflex walk (`walk_to_face`, `glider::walk_target`) | `:1209-1225`, `glider.rs:2929-3003` | Up to `FACE_TRIES` 16 candidates, each one a route path search bounded by `route_detour` 2 × the search reach (`knobs.rs:595-597`) | Inside each rule above | Unsplit | Individual: own node, shun list |

Rules that stay as they are, because they read individual or live state: `rove`, `forage_leave`,
`roam_young`, `nest_seek`, `drop`, `wade`, `pace`, `intent` (each at most 0.31), and `herd_pull`
(kin), `groom` (kin sight), `nurse` (mother), `bed` (hunter scent) and `flee`/`defend` (threat sight
within `flee_sight_m` 3 m, tremor).

### The bellwing (flyer)

About 150 decide every tick: `vine_nest` runs 149.8 times a tick, and its guard is
`driven && !fled && flyer` (`step/controllers.rs:740-741`). A flyer reaches only `pressed`, `rove`,
`forage_leave`, `fed_rest`, `vine_nest`, `light`, `drop`, `wade`, `groom`, `steer_commit` and
`intent`.

| search | where | looks for, reach | how often | cost | feeds an observation? |
|---|---|---|---|---|---|
| larva or vine nest goal (`nest_reflex_own`) | `step/births.rs:1191-1283` | Its parts: crowned vaulttree hosts (`larva_stand_goal` `:1429`, an x band `near.rs:183-205`), leafy wall faces (`nest_target` `:1319`, `nest_scan` `near.rs:87-148`), a vine egg face within mouth reach (`:1530`). Reach `nest_search_m` 4 m (`body.rs:1980`). | Each decision | `vine_nest` 1.79. Parts: `larva_stand` 2.39 (32 µs), `larva_vine` 1.84, `nest_target` 1.66, `nest_scan` 1.16, `vine_egg` 0.16 | Place(nest), v3, brains only |
| the same goal again in births (`lay_query`) | `step/births.rs:850-869`, run at `:906` | The same larva goal | **Every body, every tick** (1,202 runs), in parallel | `lay_query` 2.55 | no |
| light reading | `light.rs:1080-1316` | Beacons within `light_m` 4 m (1 in 5 ticks by id), a loom check each decision | Each decision | `light` 0.63 (176 runs: about 150 bellwings, 26 capgnawers) | yes (Light, v3) |
| nectar smell | `scent.rs:532-596` | The strongest flowers on the beacon tree, plus lures from a full-roster scan on every smell (`scent.rs:557`) | When no beacon is in view | Inside `nectar`, 0.15 wall | yes (Scent nectar, v3) |
| flower fan | `flight.rs:1376-1386` | For each foliage-hitting ray, a linear scan of every bloom | Each replan | Inside `observe` | yes (Fan, v2) |

The individual heuristics (`steer_flyer_own`, `light.rs:1414-1571`: marks, visits, learned
expectations, lead budget) stay as they are.

### Shared maps that exist today

| map | where | holds, key | refresh | what it shares |
|---|---|---|---|---|
| Route graphs | `encounter.rs:619-652`, `route_l0.rs` | Support faces the lineage's disc stands clear on, one node per face at voxel resolution. Stacked surfaces are separate nodes. Wrap lives in the edges (`encounter.rs:557`, `route_l0.rs:1-55`). A wet mask hides nodes too deep to wade. One shared L0 holds per-lineage bits. | Terrain key; the water mask every tick (finding 3) | Topology for every walk |
| Route fields (pack, den) | `lib.rs:6904-6926`, `route_ver.rs` | Distances from one goal, chunk-versioned | When a chunk's version moves | A precedent for how-far fields |
| NEST-INDEX | `nest_index.rs:40-145` | Live bodies and waiting clutches per lineage, about 1–2 m cells | Built at first query in a window, two windows a tick | Crowding only; live, stays per tick |
| Cover wall cells | `cubarium-voxel-flora/src/cover.rs:516-551, 715-760` | Wall-face slots per 8×8-column cell, and per x column | Lazily, patched as faces change | 2-D geometry for `nest_scan` |
| The FAUNA-GROW / REFLEX-FIX scans | `glider.rs:2791-2815`, `near.rs:183-211` | The stands sorted by x, found by bisection | none (a view) | A 1-D band only: the strip flaw above |
| Beacons | `light.rs:351-374, 585-932` | Flower, glowcap and vine-bloom beacons, plus a spatial tree | Every tick (live re-read). A full build on the crown generation, i.e. a plant step. | Light, smell, observation |
| Occupancy grid (LiveGrid) | `live_grid.rs:274-296, 418-761` | A u8 per cell (stand class, pool, two body flavours), whole world | Every stage: diff all, patch the dirty columns, re-lay bodies | Every cone, fan and predation ray |
| Blooms | `flight.rs:1282-1325` | Every nectar-holding head, in one list | Each stage while a flyer is due (`step/windows.rs:167-169`) | Flyer fans |
| OpenAir | `flight.rs:1715-1846` | Reachable air, 1 bit per cell | `egg_air_refresh_s` 600 s | Vine nests; already a slow-clock map |
| Ledges | `glider.rs:1737-1789` | Every roost ledge | `route_refresh_s` | Roosts |
| Bins, BodyLights | `perception.rs:557-610`, `light.rs:1008-1056` | Bodies in 2 m and 1 m cells | Every pass | Live senses; they stay |
| Places | `places.rs:262-440` | Per body, 8 sensed kinds of place | Brains and the tap only (`places.rs:271-273`) | The v3 Place channels; it calls the heuristic searches above |

## 2. The maps

Five maps. Every number below is a knob in a new `MapsConfig` (serde field, a registry row,
`design/parameters.md`, `design/backlog.md`). Every map is built or patched at a frozen point: in
`warm` (`step/controllers.rs:323-352`) before the parallel pass, and for births before
`decide_parents`. Decisions only read it. Keys are dense arrays (CSR per block, or per node), and
no hash maps are keyed by cell. No `unsafe`.

### M1. Forage index (where-is, new)

- **Holds**, per kind, in 1 m blocks:
  - fruiting climbable stands (slot, id, site);
  - fruiting wall vine faces with their foot;
  - larva hosts (crowned stands and leafy vine faces);
  - hidden-food hosts (crowned vaulttrees, leafy vines);
  - safe vaulttree crowns;
  - roost ledges.
- **Key**: blocks of `block_m` = 1.0 m, rounded to whole columns (8×8 at 0.125 m).
  - Queries take block ranges from the same wrap-aware column spans the scans use today
    (`c.wrap().z_span`, x by `rem_euclid`). A torus wraps both axes. A ring's z walls clip.
  - A span wider than the world takes every block once, as `stands_in_columns` does
    (`glider.rs:2805-2809`).
  - Entries carry their full site, so stacked surfaces and ledges keep their heights. Every
    height test stays the reader's.
- **Refresh**: rebuilt when the crown generation, the terrain version or the larva layer's
  version moves, plus a safety rebuild every `safety_refresh_s` 10 s. Between plant steps,
  stocks only fall (animals take; `cubarium-voxel-flora/src/lib.rs:6451-6455`). Readers re-check
  the live value (fruit > 0, foliage > 0, larva visible) and drop what has emptied.
- **Invalidated by**: plant steps (growth, new and dead stands), terrain edits and colony digs,
  larvae laid or hatched. Eating needs nothing: the live check covers it.
- **Memory**: about 10k fruiting stands plus up to about 100k vine faces at 12 B each, and 4,096
  block offsets per kind. That is ≤ 1.5 MB at 512² and ≤ 6 MB at 1024².
- **Build**: one pass over the stands (191k), the cover faces and the larva hosts. About 1–3 ms
  on one thread (estimated), once per 2 s, so ≈ 0.05 ms a tick.

### M2. Plant-clock occupancy and flowers (existing LiveGrid, Beacons and Blooms, new clock)

- **Holds**: as today. Blooms gain a per-block bucketing like M1's.
- **Key**: as today, per cell. Blooms go in 1 m blocks.
- **Refresh**:
  - On a plant step, or when the terrain version moves: the full diff and live update, as today.
  - On the 39 ticks between: only what changed. A new **per-tick change list** in the plant layer
    records the stand slots and ground sites touched by any `take_*` or deposit, cleared at the
    tick start like the death log (`cubarium-voxel-flora/src/lib.rs:6218, 6430, 6451`).
  - Lures: the nectar smell reuses this stage's `BodyLights.lures` instead of rescanning the
    roster (`scent.rs:557`, `light.rs:976-979`).
- **Invalidated by**: bites, sips and deposits (the change list); plant steps; deaths (the death
  log).
- **Memory**: as today. LiveGrid is 1 B per cell: 33.6 MB at 512²×128, 134 MB at 1024². The change
  list is small (SHRED-EAT counted about 55 shredder eat calls a tick, `runs/sim-shred-eat-2026-10-28/run/comparison.json`, plus the other feeders).
- **Build**: the full diff only once per 40 ticks, plus the patch of the touched entries.
- **Exactness is required**: all three feed observation channels (cones, Fan, Light, Scent). With
  brains parked, the vectors must not change. The oracle compares against a full refresh.

### M3. Route water on a water clock (existing, new clock)

- **Holds**: as today: the faces deeper than the shallowest wade, and each lineage's deep-node mask.
- **Key**: per route node.
- **Refresh**: every `route_water_every_s` 1.0 s instead of every tick. The shared read happens
  once, and the per-lineage deep resolves are staggered one lineage per tick, so no tick pays all
  of them.
- **Invalidated by**: water level (on the clock); terrain (immediately, as today).
- **Memory**: unchanged.
- **Build**: today's 2.0 + 2.6 ms, spread over 20 ticks.
- **Approximate**: a wade mask can be up to 1 s old.
- Reads only. No water write site changes (`cubarium-voxel` water is another session's tonight).

### M4. Larva-host goal (uses M1, new)

- **Holds**: nothing of its own. The bellwing's host search reads M1's crowned-host and
  leafy-face lists instead of the x band (`near.rs:183-205`).
- `lay_query` reuses the goal the body's own `vine_nest` rule found this tick. That is the
  body's own side state, not shared. Otherwise it runs on the body's controller cadence instead of
  every tick.
- Refresh, memory and build: M1's.

### M5. Water and wet-ground fields (how-far, new; the ripple-snail only)

- **Holds**, per node of the snail's live route graph:
  - walk distance to the nearest standing-water face, u16;
  - walk distance to the nearest wet-land face, u16;
  - a facts word: water within margin, moisture class, edible-film bucket.
  - The next hop is read off the CSR neighbours, steepest descent.
- **Key**: route node. Stacking, seams, the torus, the ring's walls and doors all come with the
  graph.
- **Refresh**:
  - the distances on M3's water clock (1 s);
  - film facts on the plant clock (2 s);
  - chunk-version invalidation as the route fields do (`route_ver.rs`).
- **Build**:
  - a multi-source BFS (the `RouteGraph::distances` loop, `encounter.rs:1944-1974`, seeded with
    every source) truncated at `route_detour × reach` = 64 steps;
  - ≤ 265k nodes × about 6 edges, so 2–5 ms a field (estimated), on the pool, once a second:
    about 0.2 ms a tick.
- **Memory**: 8 B a node: 2.1 MB at 512² (264,804 nodes, the census's reach line), about 8.5 MB at
  1024².
- **Approximate**: the nearest water *by walk*, not the straight-line nearest of the first 16 it
  can route to. Up to 1 s stale.

## 3. How each rule reads its map

| rule | reads | equivalence | what differs in practice |
|---|---|---|---|
| `glider_fruit`: fruit by sight | M1 blocks overlapping the sight disc; then today's tests per body: field, `fruit_in_sight`, `line_clear`, `by_worth`, shun, `walk_target` | **Exact.** The candidates are a superset; the sort by (distance, key) makes gather order irrelevant (`glider.rs:2348`). | none |
| … remembered fruit, walk into a vine face | Lookup by the remembered site (`fv.stands_on`) and by the face key's cell (`cover.face`) | Exact | none |
| tree check, refuge, roost | M1 hidden-food hosts, climbable stands, safe crowns and ledges per block | Exact | none |
| `vine_nest` / `lay_query` larva goal | M1 hosts and leafy faces; `lay_query` reuses this tick's own goal, else runs on cadence | The host is exact. The lay check may come up to one cadence later. | A ready bellwing may lay up to 0.25 s later |
| light, nectar smell, flower fan, cones | M2, the same structures refreshed by change list | Exact, proved by oracle | none |
| every walking graph query | M3 | ≤ 1 s stale wade mask | A route may cross a node that became too deep within the last second; the shallows reflex walks it out |
| thirst (`to_water`), roam's wet-land fallback | M5 distance and descent | Approximate | Snails head for the water they reach soonest, which can differ from the straight-line nearest across a ridge |
| roam, graze | M5 facts in place of `highest_support_in`/`water_within`/`ground_moisture` per column; the per-metre score and the walk stay | Exact when the facts are current; ≤ 1 s otherwise | none visible |
| shore eggs | Keeps its scan: the drying clock and crowding are its own. It may take M5's candidates later. | Exact | none |

- **Live senses that stay live**: flee/vigil/defend (threat sight, tremor), the seedporter's
  `catch`, the lanternjaw's patrol hunt, the Veilhound's pack steering, herd pull, groom, nurse,
  bed (hunter scent), the remote senses with their Bins, the loom, lures, and NEST-INDEX crowding.
- **Brains are parked, and observation vectors stay as they are**:
  - M1 and M2 are exact. Their readers that feed channels (Fan, Light, Scent, the cones, and
    Places' `fruit_candidates`/`roost_target`, `places.rs:262-440`) get the same answers.
  - M3 changes what Places' `shallows_target` sees only by its staleness.
  - M5 is approximate, so Places keeps calling today's `water_target`, `shore_target` and
    `film_target` unchanged.
- **No group blackboard**: every map holds where things are and what state they are in. None
  holds who is going where. Walk targets and shun lists stay each body's own.
- **Shape situations, not behaviour**: no map scores or rewards a behaviour.
- **The camera decides drawing only**: no map reads the view.
- **Thread count**: built at a frozen point, so results do not depend on threads.
- **Saves**: maps are derived caches, rebuilt on load. No save format change.

## 4. Stages, ordered by payoff

The payoff is ranked as it stands **after** the flyer package moves bellwings to 0.25 s. That
change cuts none of stages 1–3 (§5).

**Totals**: −13 to −18 ms wall. That takes fauna from 37.7 to about 20–25 ms and the tick from
50.6 to about 33–38 ms, near the water leg (25.7). The CPU saved is about 25 ms a tick.

| stage | maps | wall saved a tick | CPU saved a tick | certainty |
|---|---|---:|---:|---|
| 1 SEEDPORTER-FORAGE | M1 + catch off the serial lane | 5.0–6.0 | about 9 | measured per call |
| 2 PLANT-CLOCK | M2 | 4.5–6.5 | 6–7 | splits unmeasured |
| 3 ROUTE-WATER-CLOCK | M3 | 3.0–4.4 | 4.4 | measured; part runs outside `warm` |
| 4 LARVA-HOST | M4 | 0.3–0.6 | about 3 | measured |
| 5 WATER-FIELDS | M5 | 0.3–0.6 | 2–3.5 dry, more in rain | roam split unmeasured |

Stages 1–3 can run in parallel: their files don't overlap. Stage 4 needs stage 1's index. Stage 5
needs stage 3's clock. Stages 1 and 2 tie on their lower bounds. Stage 1 goes first because its
saving is measured per call and the serial-lane arithmetic matches to 1 %.

### Stage 1: SEEDPORTER-FORAGE (M1)

**Files and interface:**
- New: `crates/cubarium-voxel-fauna/src/maps/mod.rs` (a `Maps` resource on `FaunaCore`,
  `MapsConfig`, `maps::warm`) and `maps/forage.rs` (`ForageIndex::near(view, (x_m, z_m), reach_m,
  Kind) -> impl Iterator<Item = ForageRef>`, plus lookups by id).
- Edits:
  - `glider.rs`: `stands_in_columns`/`stands_within` at `:2762-2815`, which serves five callers;
    `fruit_offers`; `vine_hosts_within`; `larva_vine_faces`; the id scans at `:2164` and
    `:2620-2621`; and roost's ledges.
  - `step/controllers.rs`: call `maps::warm` from `warm`; the catch site at `:663-676`.
  - `hunt.rs`: `catch_step`.
  - `knobs.rs` and `registry.rs`, plus the oracle rows in `crates/cubarium-voxel/src/profile.rs:816-827`
    (append only).
- **Catch off the serial lane**, in the same stage. First, test `catch_step`'s body-only guards
  (`hunt.rs:1243-1258`: not eating, attached, striking, climbing, gliding, fruit in reach) before
  `with_live`. Better, decide it on the frozen base with claims, as FAUNA-PAR did for the other
  rules. A seedporter that still bails then re-runs a cheap decision.

**Prediction:**
- `glider_fruit` is 9.24 runs × 1.07 ms = 9.9 ms CPU. About 4.3 of those runs are serial re-runs
  (4.6 ms wall), and about 4.9 are in the parallel pass (5.3 ms CPU).
- With the index, a call costs about 100 µs. The estimate: about 800 block reads for a 16 m disc,
  the fruiting climbable stands in it (hundreds), and today's ray and route tests on those in the
  field.
- So `glider_fruit` goes to about 0.9 ms CPU.
- **Serial lane**:
  - With catch frozen, the lane is left with 0.54 bails a tick (pack, patrol): 5.0 → about
    0.2 ms wall.
  - With only the guards reordered: 4.34 × about 0.13 ms ≈ 0.6 ms wall.
- **Parallel pass**: 4.8 ms CPU less. Its wall falls by 0.5–1 ms, because 1 ms bodies set its floor
  today.
- **Total**: 5.0–6.0 ms wall, about 9 ms CPU. At 1024² the strip is twice as long per call, so the
  saving grows.

**Check:**
- **Oracle**: `CUB_ORACLE=1` rows `forage_fruit`, `forage_check` and `forage_roost`. Each runs the
  old and the new query and books whether the candidate list and the chosen target are the same.
  - Run: 5 sim-min on the 512² torus save
    `runs/fauna-grow-3-2026-10-25/torus/seed1/full/main/s1/run/ckpt/m000090` (a `lab quick`
    command job).
  - Read: the `oracle:` line (`crates/cubarium/examples/voxel_census.rs:2222-2231`). 0
    differences expected.
- **Census**: a labd `ab` job with `start_library = { ages = [240, 720] }` on
  `config/desktop/terrarium-wide.toml`. The library is
  `runs/checkpoints/library/terrarium-wide/current`: seeds 1–4 at minutes 203, 243, 603 and 723.
  - Arms: main and branch, 1–2 h.
  - `expect`: the new `fauna.maps.*` keys.
  - `expect_metric`: `founders_seedporter`, `fauna_births`, plus the fruit eaten.
  - Read the rates against the fork noise band, never 12 h head counts (`verification-runs`).
- **Timing**: one labd command job running base / tip / base from the built `tick_profile`
  artifacts (`/build/labd/artifacts/binary_<sha>_x86_64_tick_profile/`) on the same save, 30
  sim-min each, 12 threads, through `scripts/run-study.py --slot`. This is SHRED-EAT's pattern
  (`runs/sim-shred-eat-2026-10-28/run/inputs.json`).
  - Pass: `glider_fruit`, `serial` and `reflex` move by the predicted amount, outside the base
    spread.

### Stage 2: PLANT-CLOCK (M2)

**Files and interface:**
- `crates/cubarium-voxel-flora/src/lib.rs`: the per-tick change list, `Flora::touched()`, written in
  `take_*` (`:6947-7353`) and the deposits.
- `live_grid.rs`: `patch` at `:570-600` diffs only the touched entries between plant steps.
- `light.rs`: `Beacons::refresh`/`live_update` at `:585-701` are stamped by (crown generation,
  terrain version) and patched from the list.
- `scent.rs:557`: lures from `BodyLights`.
- `flight.rs`: `Blooms::of` and `bloom_at_hit` at `:1282-1386`, bucketed.
- Oracle rows: `grid_patch` (the grid's bytes equal a full refresh), `beacons_patch` and
  `bloom_hit`.

**Prediction:**
- `window_read` 4.6 → 0.3–0.6: the full diff once per 40 ticks (4.6 ÷ 40 = 0.12) plus the touched
  stands and their dirty columns. That saves 4.0–4.3.
- `warm_beacons` 2.9 → 0.4–1.4: the full builds on plant steps stay, and their share of today's
  2.9 is unmeasured. That saves 1.5–2.5.
- **Total**: 4.5–6.5 ms wall. It grows linearly with world area, because both diffs are whole-world.

**Check:**
- The oracle on the same save, with 0 differences required, since these feed observations.
- Census: the `ab` fork as in stage 1, with bellwing and capgnawer rates.
- Timing: as stage 1, reading `window_read`, `warm` and `warm_beacons`.

### Stage 3: ROUTE-WATER-CLOCK (M3)

**Files and interface:**
- `lib.rs`: `routes` and `read_route_water` at `:5995-6011` and `:6423-6540`.
- The knob, `route_water_every_s`, goes in `knobs.rs` beside `route_refresh_s` (`:446-447`).
- `encounter.rs`'s `RouteWater` is unchanged.

**Prediction:**
- 2.0 + 2.6 = 4.6 ms serial → 4.6 ÷ 20 ≈ 0.23. That saves 4.4 ms CPU.
- About 2 ms of it sits inside `warm`'s 5.0. The rest is paid at the tick's first earlier route
  reader. So the wall saving is 3.0–4.4.
- Rain changes nothing here: the read costs the same either way.

**Check:**
- **Oracle**: `wade_mask_age` books, per query that meets a masked or unmasked node, whether a
  fresh read would disagree.
- **Census**: an `ab` fork, plus a rain arm: the steady-rain setting of the SIM-10X probe
  (`runs/sim-10x-probe-2026-10-31/`, not landed yet). Watch the shallows reflex's takes and
  drownings.
- **Timing**: as stage 1, dry and rain.

### Stage 4: LARVA-HOST (M4)

**Files and interface:**
- `step/births.rs`: `larva_goal`, `larva_stand_goal`, `nest_target_face_where` and `lay_query` at
  `:850-869` and `:1191-1530`.
- `near.rs`: `stands_in_x_band` at `:183-205`, and the per-call cell vectors of
  `nearest_wall_faces` at `:87-148`.
- It reads stage 1's `ForageIndex`.

**Prediction:**
- `larva_stand` + `larva_vine` (4.23) is the same search booked twice: `vine_nest` + `lay_query`
  = 4.34.
- After the flyer change, `vine_nest` falls to about 0.36 by itself. `lay_query` (2.55, every body
  every tick) does not.
- With the index and one goal per cadence, about 3 ms CPU is saved. Both callers run in parallel
  passes (`step/births.rs:895-912`), so that is only 0.3–0.6 ms wall.

**Check:**
- Oracle rows `larva_goal` (host the same) and `lay_reuse` (the reused goal equals a fresh one).
- Census: a fork with bellwing egg and larva rates.
- Timing: as stage 1.
- First, check the save's `vaulttree_share`. `larva_vine` (113.6 runs) outnumbers `larva_stand`
  (73.7), which a stand-first default (`larva.rs:133`) should not allow.

### Stage 5: WATER-FIELDS (M5)

**Files and interface:**
- New: `maps/water.rs`.
- `encounter.rs`: a dense multi-source BFS beside `distances`.
- `step/controllers.rs`: `to_water` and roam's fallback.
- `step/reflex_scan.rs`: `RoamFilm` reads the facts.
- Places keeps the old calls.

**Prediction:**
- The snails' rules are 4.8 ms CPU dry (`roam_reflex` 2.9, `graze` 1.4, `shore` 0.26, `water`
  0.17).
- They are higher on rainy and young worlds: `roam_reflex` was 6.2 in both sim-gc arms
  (`…/sim-gc-2026-10-27/paired-job/run/paired-read.md`, wet and dry, minutes 100–120).
- Saving: 2–3.5 ms CPU, less about 0.2 ms CPU of field builds. That is 0.3–0.6 ms wall.
- First, measure how roam's cost splits between the scan and the route walks (`act_profile`'s
  `RouteWalk`). Do this stage only if that split favours it. Otherwise do it only for 1024² CPU
  budgets.

**Check:**
- Oracle `water_choice`: same target or not, and the walk-distance gap when not.
- Census: a fork with ripple-snail rates (thirst deaths, eggs, film eaten).
- Timing: as stage 1, dry and rain.

## 5. Flyers after the 0.25 s change

- **Unchanged**: `glider_fruit` is not a flyer rule (finding 1). The seedporter's cost and the
  serial lane stay exactly as they are.
- **Cut about fivefold**: about 150 bellwing decisions a tick become about 30.
  - `vine_nest` 1.79 → about 0.36. `light` 0.63 → about 0.24, the capgnawers' share staying.
  - The bellwings' parts of `rove`, `forage_leave`, `drop`, `wade`, `groom` and `intent` are small
    today.
  - The fan rays and their bloom scans, and the nectar smells with their roster rescans.
- **Still matters**:
  - `lay_query`: every tick and every body, not on the cadence. That is stage 4.
  - `warm_beacons`: it runs every tick while any due body reads beacons, and staggered flyers are
    due every tick. That is stage 2.
  - The LiveGrid diff and `Blooms::of` each stage. That is stage 2.

## 6. Risks

- **Staleness.**
  - M3's wade mask, and M5, can be up to 1 s old. In a downpour a creek can rise across a route
    within that second; the shallows reflex walks such a body out.
  - Predators and prey keep their live senses, so no chase or flight reads a map.
- **A missed change feed.** M1 and M2 are exact only if every change reaches them:
  - bites, sips, deposits and deaths;
  - the propagation and pruning that happen in plant steps;
  - terrain edits, colony digs and builds.
  
  A missed source would leave a map stale that never self-corrects. Hence the oracle rows, and
  M1's safety rebuild every 10 s.
- **Rebuild spikes.** M1 costs about 1–3 ms once per plant step, M5 2–5 ms a field once a second.
  Build M5 on the pool, and stagger M3's lineages.
- **Observation drift.** Any inexact change to M2, or to a function Places calls, would change a
  parked brain's vector. The oracle's 0-difference rule for M2 and Places' old calls for M5 guard
  it.
- **What Wrysk could notice.**
  - Stages 1–4: nothing. Their choices are exact, or ≤ 1 s or one cadence late.
  - Stage 5: a snail may go to the pond around the corner rather than the one across a ridge
    (§7).
- **The water leg.** Once fauna is near 20 ms, water (25.7 dry, more in rain) sets the tick. Then
  ideas 1, 4 or 5 carry the rest.

## 7. Open question for Wrysk

1. **Stage 5: snails choose water by walk distance.** Today a thirsty snail tries the 16
   straight-line-nearest water faces and walks to the first it can route to. With the field, it
   walks to the water it can reach soonest. This is an ecology-behaviour change.
   **Suggestion: yes.** It is the more natural choice and the same reach. The fork census decides
   whether thirst numbers move.
   **Wrysk's call, 2026-11-02: yes** ("use (1) for the snails"). Stage 5 is being built (branch
   `water-fields`).

## 8. For whoever builds stage 1

- **One fix covers five callers.** `stands_in_columns` (`glider.rs:2791-2815`) serves the fruit,
  tree-check, roost, roost-target and refuge searches.
- **The serial lane has its own fix.** Reordering catch's guards alone recovers most of the 5 ms.
  Measure that before and after the index, so the two savings aren't mixed up.
- **The index must stay exact.** Places' `fruit_candidates` and `roost_target` feed v3 channels.
- **Measure from the existing readouts.** Use the census's `fauna-rules:` line, with the format
  `ms/runs/taken` (`crates/cubarium/examples/voxel_census.rs:2198-2220`). `timed!` is inclusive and
  books serial re-runs again (`step/mod.rs:158-171`).
- **House rules:**
  - Builds use `-j 4`, in a worktree seeded with `scripts/seed-target.sh`.
  - Nothing over 5 minutes in the foreground. Censuses and timing go to labd.
  - FxHash and dense arrays; every number a knob, with a registry row; no `unsafe`.
