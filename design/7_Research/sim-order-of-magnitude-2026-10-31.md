---
design_status: exploration
last_reviewed: 2026-10-31
---

# An order of magnitude in sim speed: where it could come from

This is a research note for the morning discussion. It is not a decision or a plan.

Wrysk asked for it (2026-10-31, `design/sim-speed.md`, "The speed target and the budget"): "we need
like an order of magnitude simulation improvement, whether than maybe means finding ways to cut
fidelity or grouping things"; "the rain causing the whole map to update concerns me". Later the
same night: "not just code improvements, like we need an order of magnitude change, or be able
to massively parallelize."

It builds on `sim-cost-2026-10-27.md` (where a 512² tick goes) and `sim-voxel-2026-10-27.md`
(what a coarser grid buys). The ladder of small steps in those notes reaches about 1.4–2× on a
512² world. This note looks for the multipliers that ladder can't reach.

Conventions:
- A tick is 1/20 s, so 50 ms a tick is real time (1×).
- Every gain is an estimate from the measurements named next to it, unless it says measured.
- §6 holds the probe that tests the biggest of them.

## 1. Where we are

| world, conditions | ms a tick | speed | source |
|---|---:|---:|---|
| live game, World 5, dry, still camera | step 133 + feed 138 on the same thread | 3.3 ticks/s (0.16×) | `runs/render-meter-baseline-2026-10-31/summary.json` |
| live game, World 5, rain, orbiting | step 260 + feed 119 | 2.5 ticks/s (0.12×) | same |
| headless 512² torus, minute 116–122, dry, 12 threads | 50 (animals 36, of it act 5) | 1.0× | `runs/sim-shred-eat-2026-10-28/run/comparison.json`, tip |
| headless 512², minute 100–120, wet weather, groundcover field on | 125 (water 41, plants 36 of which drink 28, animals 88 before SHRED-EAT) | 0.4× | cubarium-48's `…/sim-gc-2026-10-27/paired-job/run/paired-read.md` |
| same, dry | 79 | 0.63× | same |

Four facts drive the rest:

1. **The live game runs about 5–6× slower than the same sim headless.**
   - Half of that is the feed: 105–138 ms a tick that nothing reads. cubarium-48's RB-FEED makes
     it opt-in.
   - The rest is the step itself: 133 ms in the game against about 50 headless. It slows because
     it competes with the world-picture packing for cores and locks (RB-UNTANGLE).
   - Those two fixes alone could take the game from 3 to roughly 7–15 ticks/s. They're in flight
     and they belong to cubarium-48.
2. **Rain doubles the tick.** (Superseded by §6: natural rain barely costs anything; the bench's
   "rain" is a 10 cm whole-map flood pulse.)
   - Measured: in game 133 → 260 ms; headless wet vs dry 125 vs 79.
   - **Correction (same night).** Films don't flow. Since WATER-FILM (36f35ea9), a cell standing
     on a floor keeps a retention film against horizontal flow: 2 mm on rock, 4 mm on soil. Only
     the excess spreads (`water.rs:214-236`, `Config::film_retention_rock_m` / `_soil_m`). Below
     0.125 µm, water hanging over void makes no sideways offers either.
   - What rain still does: it lands on the top open cell of **every column, every tick**
     (`crates/cubarium-voxel/src/water.rs:15-17,554`). That changes every column's water every
     tick, so no column can count as asleep, and the substeps still visit each wet cell to soak
     it in, let it fall and check its retention. The same changes mark terrain chunks for
     redrawing: 41,711 remeshed chunks in a minute of rain, against 4,641 dry.
   - The older wet-vs-dry study also shows the animals costing far more in wet weather (act
     54–83 vs 22–24 ms, senses 25–44 vs 18–23, pre-SHRED-EAT). Its arms differ in ecology as
     well as in rain, so it can't split the cause. The rain arms in §6 split it.
3. **Animals set the pace, and their cost is in their searches, not their numbers.**
   - **Bodies and decisions:** about 1,300 bodies. Walkers decide every 0.25 s and flyers
     (bellwings, about 280) every tick (`crates/cubarium-voxel-fauna/src/manifest.rs:1269-1271`).
     That is about 480 decisions a tick.
   - **What the rules cost:** about 40 ms of CPU a tick, so roughly 80 µs per decision (wet,
     field-on arm: glider_fruit 9.3, roam_reflex 6.3, warm 4.3, warm_water 2.5, …).
   - Correction from the shared-maps plan (`design/fauna-shared-maps-plan-2026-10-31.md` §1):
     glider_fruit is the **seedporter's** rule (37 bodies, about 1.07 ms a call: a strip scan of
     about half the world's stands), not the bellwing's. The `warm*` rows are the cache warm-up
     before the parallel pass, not a warmth search.
   - **What a decision does:** it searches the faces near it for water, shore, food, nests and
     roost spots (`step/controllers.rs`: `water_faces`, `shore_faces`, `roam_faces`,
     `FACE_TRIES`).
   - **Cadence already exists.** The remote senses, guts and controllers already stagger by id
     or age (`perception.rs:754-764`, `step/maintenance.rs:473-477`, `step/windows.rs:94-106`).
     "Decide less often" therefore buys little beyond the flyers.
4. **Water is big in CPU, but it's hidden on a mature dry world.** It runs beside the plants and
   animals (`crates/cubarium-voxel-sim/src/lib.rs:288-310`). It becomes the long leg on young
   worlds, at 1024², and in rain.

## 2. The shape of an order of magnitude

No single switch gives 10×. The 10× is a product of independent multipliers, each about 2–3×,
on different costs:

| multiplier | what it removes | rough size | whose |
|---|---|---:|---|
| a. the game stops eating the sim | the unread feed on the sim thread, and presentation locks and cores | 2–4× in game only | cubarium-48, in flight |
| b. rain into the ground, not onto every face | a whole-map water wake each tick it rains | ~2× in rain, ~1× dry | §3, idea 1 |
| c. animals read shared maps instead of each searching | most of the 80 µs per decision | animals ÷2–4 | §3, idea 2 |
| d. one ecology clock for the slow systems | per-tick work for things that change over seconds or hours | 1.2–1.5× | §3, idea 3 |
| e. use every core: tiles that sleep | serial lanes, per-phase barriers, quiet regions stepped anyway | 1.5–3× (depends on §6's scaling arms) | §3, idea 4 |
| f. water on the GPU | the water leg (30–70 ms of CPU) | water ÷10+, frees cores | §3, idea 5 |
| g. grouping animals | body count for the numerous small species | animals ÷2–4 | §3, idea 6, ecology call |

- **The game:** a × b × c × d turns 240–400 ms a tick into roughly 20–30 ms, which is 1.5–2.5×
  real time. That's about 10× what Wrysk sees today, without e, f or g.
- **Headless studies and fast-forward:** a doesn't apply, so they need e, f or g on top. Those
  are the large builds.

## 3. The ideas

### Idea 1. Rain goes into the ground where the ground can take it

- **Today:** each tick's rain is placed as free water on every column's sky cell. Infiltration
  then takes what it can inside the substep. Retention holds any film under 2–4 mm in place
  (WATER-FILM), so the water itself barely moves. The cost is that 262k columns *change* every
  tick: each is visited, none can sleep, and each change reaches the picture. §6's rain arms
  measure how much of the rain cost this actually is. If the animals' reaction to rain turns out
  to be most of it, this idea shrinks.
- **The idea:** where a column's top soil can absorb this tick's rain (most soil, most of the
  time), credit the rain straight into that soil bucket. Create free water only for the part it
  refuses: rock, saturated ground and roofs. That part is the runoff, which is the part that
  makes creeks.
  - The water ledger stays exact.
  - Columns that absorbed everything stay asleep. The lateral solver and the redrawing then see
    only the runoff paths.
  - The film that wet-surface readers use (snails, wet-cliff vines, mosses) becomes a "wet
    surface" value per face, set by rain and decaying after it. It isn't free water that has to
    be moved.
- **On the cube:**
  - Rain still looks like rain; rain drawing is separate.
  - Soil darkens the same way, because it gets the same water.
  - The difference: no film shimmer on absorbent ground during a light rain. Runoff on rock and
    cliffs is unchanged.
- **Gain:** rainy ticks drop to close to the dry cost. Measured gap: 133 → 260 in game,
  79 → 125 headless. The render rebuild's journal (RB-JOURNAL) also gets far fewer changes to
  carry.
- **Build:** small to medium, in `cubarium-voxel` water (rain and infiltrate), plus the wet-surface
  reads. Those water write sites belong to cubarium-48's RB-JOURNAL tonight, so this waits for
  it or goes to them.
- **Risk:** snail film habitat during rain on soil, and moss wetness. A paired census decides it.

### Idea 2. Animals read shared maps instead of each searching

- **Today:** a decision searches nearby faces for the thing its rule wants. The searches are
  bounded, but there are hundreds of them a tick, and the same ground is searched again by every
  neighbour.
- **The idea:** keep a few shared maps per face or coarse cell, refreshed on their own slower
  clock:
  - "distance and direction to water, shore, shallows";
  - "best forage of each diet nearby";
  - "nest or roost site nearby";
  - "warmth".
  - These are distance fields built breadth-first, once per resource every few seconds. A
    decision then reads its cell and follows the arrow, for about 1 µs instead of about 80 µs.
  - This is the standard way games run thousands of agents to shared goals: flow fields and
    "Dijkstra maps" (Emerson, "Crowd Pathfinding and Steering Using Flow Field Tiles", *Game
    AI Pro*, 2013, cited from memory).
  - Rules whose answer depends on the individual (its route graph, what it has seen, its
    temperament) keep their own search, but they can start from the map's candidates.
- **On the cube:** nothing new. Animals may choose a slightly different target among equally
  good ones.
- **Gain:** senses, rules and windows are about 25–30 of the animals' 36 ms on the current dry
  world. If two-thirds of that becomes map reads, the animals go from 36 to roughly 12–18 ms.
  Refreshing the maps costs about 1–3 ms of CPU per map spread over its clock.
- **Build:** medium. Do it one rule at a time, starting with the most expensive, each checked
  against today's choices on a saved world. The staged plan is
  `design/fauna-shared-maps-plan-2026-10-31.md`: five maps, −13 to −18 ms wall in total, so the
  animals go from 38 to about 20–25 ms and the tick from 51 to about 33–38 ms. At that point
  water sets the tick.
- **Risk:** low. It's a cache of what the rules already compute. Staleness of a few seconds
  matters for prey and predators, so those keep their live senses.
- **Fits the rules:** no group blackboard (a map is world state, not shared intent). It shapes
  situations; it doesn't reward behaviour.

### Idea 3. One ecology clock for slow systems

- **What's already slow:** plants step every 40 ticks (2 s) (`flora/src/lib.rs:3669`). Training
  worlds already run the lateral and groundwater phases one tick in `k` at `k` ticks' worth of
  their rates (`water.rs:517-544`, `World::set_water_every`).
- **The idea:** do that on purpose everywhere.
  - Flyers decide every 0.25 s like walkers. Bellwings deciding every tick is about half of all
    decisions. (The most expensive single rule, glider_fruit, is the seedporter's; see the
    correction in §1.)
  - Soil drainage, the water table and the spring run at 1 Hz with exact elapsed-time rates.
  - Maintenance (upkeep, guts, ageing) runs at 1 Hz.
  - Plants keep their clock or go to about 10 s; their rates are per hour.
- **Stays at 20 Hz:** motion, strikes and surface water flow.
- **On the cube:** nothing. Flyers might turn a few frames later.
- **Gain:** 1.2–1.5× on the tick. §6's cadence arms measure the flyer part.
- **Build:** small, mostly knobs. The flyer period should become a knob either way: today it's
  a constant, which breaks "every number a knob".
- **Risk:** bellwing reactions to Veilhounds, and catches in flight. The paired census plus the
  bellwing egg numbers in the Food Book cover it.

### Idea 4. Use every core: tiles that sleep

- **Today:** each tick runs about 20 phases. Each phase splits its bodies or columns across the
  pool, then waits at a barrier. Some applies run in serial lanes (the rules' serial pass was
  about 6–10 ms in the wet study).
  - Measured runs use 12 of the desktop's 32 threads, and every quiet region is stepped anyway.
    Water sleep is the only exception.
- **The idea:** cut the world into tiles, say 64 × 64 columns, 64 of them at 512².
  - Each tile steps its own water, plants and animals.
  - Neighbouring tiles never step at the same moment. A checkerboard of four colours lets
    writes cross a border safely.
  - Animals hand over at borders. Senses read a neighbour's frozen state from the last tick.
  - A tile with no change in it (dry, no animals awake, plants between steps) skips its step
    entirely.
  - This is how large falling-sand worlds run: Noita uses 64² chunks with dirty rectangles and a
    checkerboard across threads (Purho, GDC 2019, cited from memory).
- **On the cube:** nothing.
- **Gain:** two parts.
  - Scaling past 12 threads, which §6 measures. If 3 → 6 → 12 threads scales well, tiles add
    reach to 28–32 threads (about 2×). If it already flattens, tiles are the fix for that.
  - Skipping quiet tiles at night or in dry spells.
  - Together: 1.5–3×. More on big worlds, where most tiles are quiet at any moment.
  - It's also the only design that grows to 1024² and beyond, since sim-voxel §2 found animals
    superlinear in area.
- **Build:** large. Ownership, claims and lanes are rewritten around tiles. It's the biggest item
  here and it comes after ideas 1–3, which shrink what has to be parallel.
- **Risk:** the bugs come from the build, not the ecology. Results stop being bit-identical to
  today, which the working rules allow.

### Idea 5. Water on the GPU

- **The fit:** the free-water solver (pipes, the local rule, fall, infiltration) is a regular
  grid stencil, the textbook GPU job. On the 5090, which runs at 13–21 % busy in game, a 512²
  water step should take well under a few ms.
  - The world picture could read water straight from the GPU, so water stops being packed and
    uploaded at all.
- **What's in the way:**
  - Every study host would need a working GPU. eidolon's 3070 driver crashes the render core's
    compute shaders (memory: hosts), and the EC2 Graviton hosts have none. So a CPU path stays,
    and the two must agree.
  - Animals and plants read water every tick, so their reads come back across PCIe. Only changed
    columns would make that small.
  - The water rules carry many special cases: films, seeps, perched soil, the table and the
    spring.
- **Gain:** water ÷10 or more. It matters in rain, on young worlds and at 1024². It frees cores
  for the bio leg everywhere else.
- **Build:** large. With idea 1 in, the case for it is weaker at 512², because rain stops waking
  the map. It's the stronger choice if 1024² becomes the size to play.
- **Risk:** keeping two water implementations alike.

### Idea 6. Grouping animals ("super-individuals"), the biggest ecology call

- **The idea:** the numerous small species are littershredders (about 280), ripple-snails
  (about 280) and bellwing larvae and young. Each would be represented by groups of N that
  carry a count.
  - The group eats N times as much from its patch.
  - A predator's catch takes one off the count.
  - Breeding raises the count or splits the group.
  - The game draws N bodies around the group's position as cosmetic followers.
  - This is a published technique in ecology for exactly this problem (Scheffer et al.,
    "Super-individuals", *Ecological Modelling* 80, 1995, cited from memory).
- **On the cube:** small animals move in loose clusters instead of independently. Individuals in
  a group share a temperament.
- **Gain:** those species' share of the animal cost, divided by N. With N = 4, animal bodies go
  from about 1,300 to about 700.
- **Risk:**
  - It changes the ecology most of anything here: spatial spread, grazing patchiness, and
    predation on the group instead of one body.
  - It also touches the parked brains and "no group blackboard". It's Wrysk's call, and only if
    ideas 1–3 fall short.

### What's not here, and why

- **Camera LoD for ecology:** ruled out. "The camera decides drawing only" (`design/sim-speed.md`, "What may change for speed").
- **A 0.25 m sim voxel:** covered by `sim-voxel-2026-10-27.md`. At 512² it mostly saves off-path
  water, and idea 1 removes rain's share of that more cheaply.
- **More worlds in parallel for studies:** labd slots and EC2 already give throughput. The ideas
  above cut each world's own wall time, which is what a single study waits on.

## 4. A staged path, if Wrysk wants one

Each stage keeps the world playable. Each sits behind a knob until its paired census reads
comparable.

| stage | what | why first |
|---|---|---|
| 0 | cubarium-48's render rebuild (feed opt-in, untangle) and the groundcover field on | in flight or decided; the biggest in-game gain |
| 1 | rain into the ground; flyer period 0.25 s; slow clocks for soil water and maintenance | small builds; answers the rain worry directly |
| 2 | shared maps for the animals' top searches, one rule at a time | the animals' cost per decision, no look change |
| 3 | tiles that sleep, or GPU water, chosen on §6's scaling arms and the target world size | the large builds; only these reach 10× headless |
| 4 | grouping small animals | only if 1–3 fall short; ecology and look call |

## 5. Wrysk's calls (2026-10-31, recorded in `design/sim-speed.md`, "The speed target and the budget", "What may change for speed")

- "yeah definitely do the shared map fix": idea 2 goes ahead, rule by rule.
- "your plan, 1-3, then 4 sounds good": stages 1–3 (rain into the ground, shared maps, slow
  clocks with flyers at the walkers' rate), then stage 4.
- On idea 5: "water moving to gpu might be something that could have a big payout, even in game".
  GPU water is the leading candidate for stage 4. It needs a scoping pass once the render rebuild
  settles, because the world picture's water upload is in its files.
- Still open: tiles vs GPU water, and the world size it's for. Grouping animals (idea 6) wasn't
  taken up and stays in reserve.

**Underground water is the cheap part.**
- Soil water is held in buckets per column, soil run and layer, five or six per run, not per
  voxel (`crates/cubarium-voxel/src/soil.rs:1-22`). It only drains downward at the soil's
  conductivity.
- Below that is one map-wide water table: a single level, saturated by rule. It moves water only
  when the level crosses a row, and it seeps back out where it meets low ground
  (`water.rs:980-1016`).
- So water in the ground doesn't spread sideways and costs about 1–2 ms a tick (drain plus table),
  against 15–40 ms for the surface solver (exchange) that every wet surface keeps busy. That is
  why idea 1 pays.

## 6. The probe (ran 2026-10-31)

- **Job:** labd 1031-045320-sim-10x-probe-46e1, branch `sim-10x-probe` c000f1f8 (never merged).
- **World:** World 5 (the app save the render bench uses, tick 67,153: 1,090 animals, 151k
  stands), stepped headless at 10 threads on one L3 group, about 2 sim-min per arm.
- **Caveat:** the desktop was heavily loaded throughout (load average 23–58 on 32 threads). Read
  differences under about 10 % as noise. The two base arms bound the drift: 71.0 and 73.8.
- **Output:** `runs/sim-10x-probe-2026-10-31/run/arms.tsv`.

| arm | ms a tick | fauna | flora | water leg | exchange | sense | reflex |
|---|---:|---:|---:|---:|---:|---:|---:|
| base dry, 10 threads | 71.0 / 73.8 | 39.5 / 45.1 | 15.6 / 17.0 | 48.1 | 26.1 / 24.9 | 21.3 / 24.4 | 12.1 / 13.7 |
| steady downpour | 71.5 | 31.3 | 14.0 | 54.8 | 21.5 | 17.1 | 9.2 |
| the bench's rain pulse | 162.7 (253 → 117) | 97.1 | 12.2 | 139.5 | 101.6 | 66.3 | 41.1 |
| dry, 6 threads | 65.9 | 35.8 | 15.4 | 44.5 | 23.1 | 19.2 | 10.7 |
| dry, 3 threads | 87.1 | 35.7 | 18.4 | 66.0 | 37.4 | 19.2 | 10.4 |
| bellwings decide at 0.25 s | 82.2 | 42.8 | 19.4 | 53.2 | 28.4 | 20.4 | 13.8 |
| every animal decides at 1 s | 68.5 | 28.6 | 17.2 | 45.1 | 23.6 | 9.9 | 5.0 |

What it says:
1. **Natural rain costs almost nothing on the tick.** A steady downpour adds about 7 ms to the
   water leg (48 → 55), and the animals get a little cheaper (fewer abroad). The tick is
   unchanged, because the plants-and-animals leg (about 55 ms) is the longer one.
   - **Correction to §1.** "Rain doubles the tick" came from two artefacts of the render bench.
     - Its rain window is a console `r 2621.44` pulse (`game/tests/render_meter.gd:51-52`): one
       tick spreads that volume over every sky cell. The world took 411 m³, about 10 cm of
       standing water on every column at once.
     - The pulse costs 253 ms a tick at first, easing to 117 ms as the water drains. It also
       drowned three-quarters of the stands within about 2 sim-min (151k → 39k).
     - World 5 was saved mid-downpour, so the bench's "dry" window was really raining.
   - So idea 1 (rain into the ground) is worth about 7 ms of the water leg in real rain, not
     half the tick. It matters only once the water leg is the long one.
2. **The water leg is already nearly as long as the bio leg on this world:** 48 ms dry against
   about 55. After the shared maps (−13 to −18 ms of animal work), water sets the tick. Water's
   cost is the exchange (about 25 ms dry), which is idea 5's territory (GPU water) more than
   idea 1's.
3. **Threads barely help past 6.** Animals cost the same at 3, 6 and 10 threads (35.7, 35.8,
   39.5–45). Water scales from 3 to 6 threads (66 → 45) and then stops. The host load inflates
   the 10-thread arms, so a quiet-host re-run should confirm this. Taken at face value, the
   animal step is bound by its serial parts and barriers, not by cores. More cores buy nothing
   without idea 4's restructuring (tiles), or without removing serial lanes as FAUNA-MAPS part 1
   does.
4. **Bellwings deciding every tick is not a real cost.** At 0.25 s, sense and fauna don't move
   beyond the noise, and windows fall by about 3 ms. That small-world smoke hint did not hold.
   The flyer half of idea 3 buys about nothing; keep it only as a knob.
5. **Every animal deciding 4× less often** (1 s, not approved; a behaviour change) cuts senses
   about 55 % and the animals' step by about 30 % (40–45 → 29). That is the size of the "decide
   less often" lever, if it is ever wanted.
6. **Threads on a quieter host (eidolon, 2026-10-31).** World 5, dry. One L3 group of 12 threads;
   the other group was running census forks (load 15–17). Source:
   `runs/sim-10x-scaling-2026-10-31/run/scaling.tsv`.

   | threads | tick | animals | sense | reflex | plants | water |
   |---:|---:|---:|---:|---:|---:|---:|
   | 2 | 116.1 | 44.2 | 24.4 | 12.3 | 21.8 | 92.6 |
   | 4 | 83.7 | 45.8 | 24.8 | 12.6 | 17.2 | 60.6 |
   | 6 | 77.4 | 46.0 | 24.6 | 13.1 | 15.9 | 54.3 |
   | 12 | 72.9 / 72.3 | 51.2 / 50.7 | 27.1 / 26.9 | 14.4 / 14.3 | 14.2 | 49.0 / 48.4 |

   - **The animals' step does not scale at all, from 2 threads to 12.** It is about 45 ms on 2
     and about 51 ms on 12.
     - The thread count does reach it. Its per-body passes run on bevy's compute pool, which
       `prepare_compute_pool(threads)` sizes (`crates/cubarium-voxel-sim/src/lib.rs:315`), via
       `par_iter_mut` (`crates/cubarium-voxel-fauna/src/ecs.rs:338`, `:444`).
     - Senses alone are about 25 ms at every count.
     - So the animal step is bound by work that runs on one thread, or by something shared,
       not by cores. Removing the serial lane (shared maps stage 1) was one such part; most of
       it is still unexplained.
   - **Water scales to about 4 threads, then flattens** (93 → 61 → 54 → 49).
   - **Plants scale a little** (22 → 14).
   - This is the main obstacle to "massively parallelize". Before tiles (idea 4) or GPU water
     (idea 5), find out why senses and reflexes don't speed up with cores. Per-body rules on a
     frozen view should be embarrassingly parallel.

### 6.7 Why the animals don't scale (FAUNA-SCALE probe, eidolon, World 5 dry, 12 threads)

Source: `runs/fauna-scale-2026-10-31/run/report.txt` (main 2b7c8e1b, before shared maps stage
2), and the overlap split sweep `runs/fauna-split-2026-10-31/run/report.txt`. Probe branch
`fauna-scale-probe` (never merged).

- **Running beside the water costs the animals about 40 %.** The water pool and the plants'
  and animals' pool each take every thread, so the overlapped tick puts about 24 busy threads
  on 12.
  - The animals' step is 35–38 ms overlapped and 22 ms when the tick runs its two legs one
    after the other.
  - Swapping the allocator (jemalloc) and switching off the profile's shared counters changed
    nothing, so allocator and counter contention are ruled out.
  - CPU per item rises about 1.4× from 2 to 12 threads (SMT siblings share a core).
- **No thread split beats "both legs on every thread"** on World 5. Ticks in ms, two control
  arms 57.3 and 53.4:

  | water, animals | tick ms |
  |---|---:|
  | 10,10 | 53.8 |
  | 8,4 | 56.8 |
  | 8,12 | 58.5 |
  | 8,8 | 59.3 |
  | 6,12 | 61.9 |
  | 6,6 | 62.6 |
  | 4,12 | 66.8 |
  | 4,8 | 68.0 |
  | the two legs in sequence | 59.1 |

  Taking threads from the water speeds the animals but slows the water more. That confirms the
  old terrarium measurement behind `SimConfig::overlap_split`
  (`crates/cubarium-voxel-sim/src/lib.rs:288-301`). It also means water on the GPU (idea 5)
  would hand the animals the cores the water takes now: about 22 ms instead of 35–38.
- **About 23 of the 38 ms is one thread's work.** Each section, at 12 threads:

  | section | ms a tick | what it is | covered by |
  |---|---:|---|---|
  | reflex warm-up | 6.1 | water read 3.7 + beacons 2.9 | stage 3 (water read); stage 2 did not cut the beacons |
  | the act step's serial lane | 5.3 | the glider's whole act runs there | |
  | den renewal | 5.0 | the route-water read | stage 3 |
  | world-map rebuild | 2.5 | a 136 ms rebuild every ~50 ticks | |
  | setup before window reads | 2.2 | | |
  | births | 2.0 | with 60 ms ticks | |
  | cue field | 3.5 | one job of about 35 ms every 10 ticks | |

  Removing them would leave the animals at the parallel work, about 66 ms of CPU in all: under
  10 ms on 12 threads, if the CPU per item holds.
