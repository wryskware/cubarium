# Fidelity map: where the sim spends detail, and whether anything reads it

Read-only inventory, main at b2237d7d, 2026-10-18. Evidence, not a decision. Nothing was run;
every cost figure below comes from an existing measurement, and its source is named. Where no
measurement exists, it says so. Savings marked "est." are my arithmetic, not measurements.

## 0. Ground facts and the measurements available

**World sizes (presets, all at `voxel_m = 0.125`):**

| preset | cells (x·y·z) | footprint | voxels |
|---|---|---|---|
| terrarium | 256·128·48 | 32 × 6 m, 16 m tall | 1.57 M |
| d72 | 256·128·72 | 32 × 9 m | 2.36 M |
| wide | 640·128·96 | 80 × 12 m | 7.86 M |

- Tick 20 Hz (`crates/cubarium-voxel/src/lib.rs:98-100`). The sim runs at 1× wall time on the
  display. A day is 120 min.
- Per-voxel state (`world.rs:799-880`): `material` (1 B), `free: f64`, `pore: f64`. The
  aquifer and the atmosphere are single scalars (`aquifer_m3`, `atmosphere_m3`). The caches
  are `SkyMemo` (an `AtomicU64` per cell, allocated grid-sized on first use,
  `world.rs:871-944`), the active sets (one u128 row mask per column) and the solid bits.
- So the world is about 25 B/voxel with the sky memo: ~59 MB for d72 and ~197 MB for wide.
  The overlapped tick's `LaggedWorld` read copy adds another free+pore copy (+16 B/voxel).

**Rates per mode:**

| process | display (live) | training / experiments | source |
|---|---|---|---|
| water vertical (rain, evap, infiltrate×4, fall×4) | every tick | every tick | `water.rs:579-606`; `world.rs:1505-1514` |
| water lateral (exchange×4) + drain, water table, spring, outlet | every tick | 1 tick in 20 (`EXPERIMENT_WATER_EVERY`), as one 1 s step | `voxel-sim/src/lib.rs:215-265`, commit 441f553f |
| flora step | every 40 ticks (2 s) | every 40 ticks | `FloraConfig::step_every` 40, `flora/src/lib.rs:3386-3401, 3586` |
| detritus cue field | every 10 ticks | same | `fauna/src/senses.rs:76` |
| controllers (walkers) | 0.25 s (5 ticks) | same | `fauna/src/manifest.rs:1193` |
| controllers (flyers) | **every tick** | same | `manifest.rs:1195` (`FLYER_CONTROLLER_PERIOD_S = DT`) |
| act / motor, maintenance, gut | every tick | same | `fauna/src/step.rs:1-50` |
| route graphs | full rebuild every 60 s per lineage | same | `fauna/src/lib.rs:5027-5043`, `knobs.rs:905`, `body.rs:1190` |
| presentation pack | every tick (change-only) | none | 3c94dd34, `design/handoffs/hybrid-renderer-2026-10-07.md` H3 |

Wrysk's standing decisions (memory `fidelity-per-mode.md`, 2026-10-04 and 10-09):
- The display keeps live water (`water_every 1`). Coarse water is for training and
  experiments only.
- The plant clock is coarse everywhere.
- A future fast-forward display mode may switch the optimisations on.
- Plant pace stays at the 10 h year (`food-budget-decision`).

**Measurements that exist (newest first):**

1. **Training copy, perf shares** (`design/7_Research/training-review-2026-10-14.md:138-157`).
   One thread, water_every 20, step_every 40:

   | phase | seedporter world | lanternjaw world |
   |---|---|---|
   | water (infiltrate, fall, exchange) | 27 % | 36 % |
   | flora (LayerIter, drink_read, light) | 20 % | 19 % |
   | fauna senses and perception | 14 % | 15 % |
   | fauna other (places refresh, body) | 21 % | 10 % |
   | brain | 1.7 % | 1.4 % |
   | alloc and sort | 4 % | 3 % |

   Copies ran at ~1050–1870 ticks/s per thread (`:127-129`), so a copy tick costs ~0.5–1 ms.
   Water stays largest at water_every 20 because the vertical phases still run every tick ×4
   substeps.
2. **Water-fast** (ed4cb37d, `runs/water-fast-profile/table.txt`). Paired whole ticks:
   270·128·48 2.18 ms, 313·128·96 4.75 ms, 288·138·48 2.85 ms. No phase split.
3. **Stride check** (441f553f, `runs/stride-2026-10-09/report.md`). Plants every 2 s plus
   water every 1 s in training: ~2.3× faster ticks on d72.
   - All populations were kept over 8 seeds × 2 h.
   - The ledger residual was ~1e-9.
   - The lake ended 1–7 % lower and standing foliage ~2 % lower.
   - **This is the template test for every proposal below.**
4. **SIM-SPEED2** (e8ee5199, 2026-10-08). d72-class 256·128·72, 1 thread, water_every 4,
   **flora step_every 4 (before the 40)**, ~11k stands, ms/tick:

   | world | tick | water | flora | fauna | settle |
   |---|---|---|---|---|---|
   | m120 | 12.5 | 4.31 | 3.96 | 3.82 | 0.36 |
   | m93 | 13.7 | 4.79 | 3.64 | 4.73 | 0.50 |

   - Inside flora: drink 1.79, light .56, cover .64, crowns .16, bank .10.
   - The commit's own list of what was left: serial exchange 9–10 %, root reads 6–8 %,
     infiltration/drain/copy, fauna rays and occupancy.
   - Flora's share has since fallen ~10× with step_every 40.
5. **Pack profile** (hybrid handoff H3, 2026-10-07). Midday saves, ms per tick:
   - 256: pack 1.04 against a step of 1.48.
   - Wide: pack 5.97 against a step of 12.0.
   - Wide pack breakdown: **pore water 1.47, free water 0.92 (water ~40 %)**, compose .69,
     terrain .32, wet list .29, ground marks .24, canopy .60, animals .46, stand keys .45.
   - H2 later cut wide 6.36 → 5.31 (cabba13b).
6. **Fauna fixes.** FAUNA-SPEED (026ea115): the fauna phase got ~48 % cheaper.
   PLACES-SPEED (128cbec5): places 6.3 → 0.39 ms/tick. SIM-SPEED (359efe4b): d96 den renewal
   was rebuilding the route graph every tick, 32.9 → 5.7 ms.
7. **Route graph spikes** (`.claude/ledgers/ecology-training.md` line 42, LS-SLOW). LS graph
   build is **1.0–1.2 s per refresh**, and the max tick is ~1.8 s (both still open).
8. **Feed cost** (3e5be27f). Godot feed 0.68 ms/update at 256 (pore_sweep 1: 1.65, 20: 0.45),
   and 2.85 ms at 640·128·96.

**No measurement exists of the display-mode per-phase split since 441f553f** (plants every 2 s).
Item 4 is the nearest, but it is pre-stride. The fresh per-phase timings another worker is
taking fill this gap. Where a share below says "display", it is inferred from items 4–5.

---

## 1. Surface (free) water

1. **State and resolution.** `free: f64` per voxel, as the fill fraction of the cell, for
   every cell including dry air and solid (`world.rs:805`). The active set `wet` is a u128 row
   mask per column. There is no velocity field (`water.rs:150-152`).
2. **Update rate.**
   - Display: rain/evap once a tick. `water_substeps` 4 × (infiltrate, fall, exchange) every
     tick (`water.rs:585-597`, `config.rs:135`).
   - Training: the same verticals every tick, the exchange 4 substeps once per 20 ticks.
3. **Cost.**
   - Display, d72 at 1 thread (item 4): water was 4.3–4.8 ms of 12.5–13.7 (34–35 %) at
     water_every 4. At water_every 1 the exchange runs 4× as often, so live water is likely
     the largest phase by a margin (inference, unmeasured).
   - Exchange was 1.65 of 2.4 ms water on the Sep-18 small world, at ~290 ns per wet cell
     per substep (`voxel-tick-profile-2026-09-18.md:291, 343`).
   - Training: 27–36 % (item 1), mostly the every-tick verticals.
4. **Consumers.**
   - Pack and feed, both visual: the wet list, the free water plane and the water boxes.
   - Fauna: `water_depth_m` for wade/drown, the drink, shore places, film, occlusion of rays
     below the surface.
   - Flora: drowning, flooding gates in seeds, siphonreed.
   - The route graph: wade depth decides which faces are nodes (`encounter.rs:545`).
   - Every one of these reads **depth at a face or the surface**. Nothing reads the interior
     of a still lake except the solver itself.
5. **Timescale.**
   - Rain events and runoff take seconds to minutes. Lake level moves over hours; the dry
     season cycles over days.
   - A still lake is at equilibrium most of the time. Its interior cells are re-relaxed
     4×/tick to the same answer ("a pool six columns wide agrees to the last bit after a few
     hundred", `water.rs:158-160`).
6. **Candidate coarsenings.**
   - **(a) Sleeping columns.**
     - A wet stack whose head equals all its neighbours' heads within ε, and that got no
       inflow last substep, sleeps. It is skipped by exchange and fall until a neighbour, rain,
       infiltration, a drink or an edit wakes it.
     - Standard practice: island sleeping in physics engines, quiescent-cell skipping in
       cellular fluids.
     - Visible: nothing where water moves, since spread speed is unchanged.
     - Ecological: none expected.
     - Respects the display's water_every 1.
     - Savings: the exchange's share × the fraction of wet columns at rest. That fraction is
       **unmeasured**; on a lake-heavy world I'd guess most of them (est. 40–80 % of exchange).
     - Test: count asleep/awake columns in a probe first, then the stride template (paired
       8 × 2 h, ledger residual, lake level, populations), and a side-by-side MP4 of a rain
       event.
     - Caveat: rain lands on every sky-exposed water cell every tick in the closed budget, so
       showers wake whole lakes. Rain on a resting lake could add straight to a lumped surface
       level.
   - **(b) Coarse verticals in training copies only.** Infiltrate and fall at the
     water_every cadence too, or frozen water in twin copies. Proposed in the training review
     (`:166`) at ~45–55 % of copy time → ~1.8–2× copy speed. Twins share the approximation, so
     comparisons stay matched. Training only: no conflict.
   - **(c) Fewer substeps on the display** (4 → 2). This halves solver work but makes sideways
     spread 2× slower. **It conflicts with Wrysk's decision** ("for actual display runs i dont
     want 4x slower flow"). Listed only for the fast-forward mode he mentioned.
   - **(d) Voxel water only where seen or near bodies, lumped elsewhere.** For example,
     closed basins become a "basin object" (one surface height + volume, standard reservoir
     or lake-node practice in hydrology routing). Big change; see §14.

## 2. Pore water, water table, infiltration, drainage

1. **State and resolution.**
   - `pore: f64` per voxel (stored for every cell, zero in air and rock).
   - Active sets `damp` (porous cells holding pore water) and `drainable` (over field
     capacity).
   - **The aquifer is already lumped**: one `aquifer_m3`, head from `Config::aquifer_head_m`
     (`water.rs:73-76`).
   - The "water table" phase saturates **every permeable voxel whose centre lies below the
     head**, and seeps free water into void cells at the head (`water.rs:900-950`).
2. **Update rate.** Infiltrate ×4 every tick in both modes. Drain and water_table every tick
   on the display, every 20 in training.
3. **Cost.**
   - Root reads 6–8 % and "infiltration/drain/copy" were named next in line (item 4).
   - water_table was 2.0 % and drain 0.5 % on the Sep-18 small world. Not separately measured
     on today's worlds.
   - In the wide pack, **pore water is the largest single pack phase (1.47 ms)**.
   - The feed's pore plane costs 1.65 ms at pore_sweep 1, against 0.45 at 20.
4. **Consumers, and at what resolution they read.** This is the crux.
   - **Roots**: one pass per box (`flora/src/step.rs:1610-1676`). They take the box's
     *sums*: mean available water (μ), saturated fraction and drinkable total. The withdrawal
     is then shared over the box's voxels.
     - Boxes are 3×2×3 to 5×6×5 on the authored 0.25 m grid. At 0.125 m they rescale ×2
       (`flora/src/lib.rs:3659-3690`): springturf becomes 5×4×5 = 100 voxels, vaulttree
       9×12×9 = 972 voxels.
     - So **roots read aggregates over boxes, not per-voxel detail.**
   - **Fauna** `ground_moisture` reads the *top face voxel* only (`fauna/src/body.rs:3690-3704`).
     **Snail film** reads the face voxel (`flora/src/film.rs:105-108`). **Seed gates** read
     the establishment site (`seeds.rs` pore gate).
   - **Visual**: Godot mesher quantises pore into `WET_LEVELS` per voxel
     (`cubarium-godot/src/mesher.rs:365, 507`). The GPU texel reads pore per voxel
     (`cubarium/src/sink/gpu/voxel.rs:2633`). Only voxels with an exposed face can show it.
     Interior pore is invisible except, probably, on the world's near-edge cross-section
     (unverified).
   - **Movement**: pore water moves **only vertically**. Infiltration goes from the void cell
     into the porous cell directly below; drainage goes down or to the aquifer or drips into
     a void (`water.rs:21-37`). There is **no lateral pore flow**. So the per-voxel field is
     already a stack of 1-D columns at voxel layering.
5. **Timescale.**
   - Soil moisture changes over minutes (showers) to days (dry season).
   - Below the table it is constant (saturated) until the head moves, which takes hours.
   - Re-saturating that band every tick is work that produces the same value.
6. **Candidates.**
   - **(a) Implicit saturated zone.**
     - Below the head, pore reads as 1 by rule (a read function: `pore_at` returns 1 when the
       centre is below `aquifer_head_m`), not by a stored fill.
     - The water_table fill pass over the band disappears. Only the head crossing a cell (a
       rise or a fall) moves water, as a ledger transfer between the aquifer and the cells it
       crosses.
     - Visible: none. Ecological: none if the reads go through one function.
     - Savings: the water_table phase, plus the band leaves `damp`/drain bookkeeping and the
       pack (est. small–medium; the band's share is unmeasured).
     - Test: ledger closure plus a paired census.
   - **(b) Per-column soil buckets.**
     - Replace per-voxel pore in each soil run with 2–3 layers: a root-zone layer sized to
       the deepest root box, a deeper vadose layer, and the lumped groundwater head already
       there.
     - Standard practice: bucket / "leaky bucket" soil models (Manabe bucket, HBV, the
       2–4-layer land models in Noah-MP/CLM).
     - Infiltration and drainage become per-bucket fluxes. Roots read the buckets of the
       columns in their footprint, (2r+1)² columns instead of ×depth: springturf 25 reads
       instead of 100, vaulttree 81 instead of 972. Their withdrawal splits over buckets.
     - Visible: the wet-soil shading on exposed faces would come from the bucket fill, giving
       a smoother vertical gradient. On cliffs and cross-sections the strata wetness banding
       would be lost.
     - Ecological: rooting depth becomes a layer choice rather than a voxel count. Waterlogging
       ("saturated fraction") would be read from the bucket fill or the table depth.
     - Savings: infiltrate/drain cells, root reads (6–8 %), pore memory (8 B/voxel → a few f64
       per column), the read copy and the pack's pore phase. Est. 10–20 % of a display tick.
     - Risk: overhangs and caves. A column can hold several soil runs (the Kowloon-like ring),
       so buckets must be per (column, soil run), not per column.
     - Test: drought fixture (`dry_season_testpass_tests.rs`, dry-hills root water ~0.16 vs
       0.49), the stride template, and a visual still of the dry season.
   - **(c) Sweep the pore plane in the pack** like the Godot feed's `pore_sweep` (H3 lever
     two), or pack pore only for exposed faces. Purely visual; see §13.

## 3. Rain, evaporation, atmosphere

1. **State.** Atmosphere is one scalar (`atmosphere_m3`). Weather is a small struct (clock,
   temperature, events, fog, lightning). Rain goes onto every sky-exposed column. Evaporation
   comes off every exposed open-water top (`water.rs:612-664`).
2. **Rate.** Every tick in both modes.
3. **Cost.** Rain 2.2 % on Sep-18 (`voxel-tick-profile:287`). "A few hundredths of a ms" per
   the schedule doc (`voxel-sim/src/lib.rs:43`). Not measured since.
4. **Consumers.** Water (above), `RenderView.rain` (visual quiver), the humidity scale.
5. **Timescale.** Events last minutes; the season lasts days.
6. **Candidates.** Already coarse (a lumped atmosphere). The only per-column work is the rain
   spread (O(columns) per tick: 18k on d72, 61k on wide). It could run at 1 s with 20× the
   rate where water is coarse. That is irrelevant on the display. **No action worth taking.**

## 4. Light and sky visibility

1. **State.**
   - Terrain sky visibility: a 17-ray cosine-weighted fan per top face, stepped at quarter
     voxels (`world.rs:608-621`).
   - It is memoised per cell in `SkyMemo` until `terrain_version` moves. Lazy, but the slot
     array is grid-sized: 8 B/voxel, so 19 MB on d72 and 63 MB on wide.
   - Flora light is per stand **per foliage layer**: Beer–Lambert through every taller
     overlapping layer, via a shade index (`flora/src/step.rs:830-1047`). Sun angle does not
     enter: shading is vertical-footprint overlap times the daylight scalar.
2. **Rate.** The sky is computed once per terrain version. Stand light runs every plant step
   (2 s).
3. **Cost.** Light .56 ms + cover .64 ms per tick at step_every 4 (item 4), so ~10× less now.
   Inside "flora 19–20 %" in training. Sky: amortised ~0.
4. **Consumers.** Plant income, gates and vines. The animals' `Light` receptor (terrain
   exposure only, `senses.rs` doc). The renderer's sky shading.
5. **Timescale.** Canopy geometry changes as plants grow or are browsed (minutes to hours).
   Daylight is a scalar.
6. **Candidates.**
   - (a) Recompute a stand's shade only when it, or an occluder over its footprint, changed
     stock by more than x %; reuse otherwise. Est. most of light's remaining share. Small in
     absolute terms now.
   - (b) Make `SkyMemo` sparse (support faces only). Memory, not time; it matters for large
     maps.
   - Low priority for speed. **Light is already the field model done well**: per-layer
     receivers on a vertical overlap.

## 5. Flora stands

1. **State.**
   - One `Stand` per support face (`flora/src/lib.rs:299-350+`): id, site, species, stage,
     wood/foliage/reserve, light, moisture, water, mineral, waterlog and more.
   - Its layers are derived. ~11k stands on d72 at m120 (item 4). The count scales with
     *area*, i.e. one candidate site per 1.56 cm² × 100 = one per (0.125 m)² face.
   - Latticevine is already a **cover layer** on faces, not stands (`cover.rs`).
   - Seeds: a per-site seed bank of cohorts (`Ground.seeds`, bounded by bins).
2. **Rate.** Every 40 ticks (2 s) in both modes. Growth, drink, light, seeds, decomposition
   and drowning all run on that step.
3. **Cost.**
   - ~20 % of a training copy (item 1).
   - On the display it was 3.6–4.0 ms/tick at step_every 4 (item 4), so now est. ~0.4 ms/tick
     amortised. It is bursty: one plant step costs ~40 ms-tick-equivalents of work on one
     tick, overlapped with water.
   - Drink was the largest part of it (1.79 of 3.96 ms).
4. **Consumers.**
   - Fauna bites (foliage, fruit, nectar, sap) read *per stand under the mouth*.
   - Cones see stands in the occupancy map. The pack draws stand keys and canopy.
   - Census: counts by stage.
5. **Timescale.** The fastest plant process, cropped turf refilling, takes 2–4 min (441f553f
   doc). Most processes take hours (the 10 h year).
6. **Candidates.**
   - **(a) Groundcover as a field.**
     - Springturf, stonecushion and velvetpad become per-face cover fractions with stock, like
       the latticevine's cover layer. Shrubs and trees stay individuals.
     - Standard practice: forest gap models and DGVMs keep trees as cohorts or individuals and
       grass as a continuous layer.
     - Saves: per-stand records, the per-stand drink, light and seed work, the stand index,
       occupancy entries and pack stand keys, in proportion to the groundcover share of stands
       (**unmeasured**; I expect the majority).
     - Ecological changes: individual turf recruitment, death and patch identity become
       spread and retreat of a cover fraction. Meadow patches still exist ("at least one
       meadow patch" is Wrysk's direction, `springturf-grass-direction`). Grazer bites read
       the cover stock.
     - Visible: turf drawn from cover fraction rather than stand states (art is Wrysk's
       call).
     - Test: paired census on foliage, grazer intake and the meadow count, plus stills.
     - This matters most for the large-map colony game, where stands grow with area.
   - **(b) Plant step 2 s → 4–10 s.** A 2 s step is under 2 % of the fastest process; 10 s
     would be ~5–8 %. Est. a further 2–5× on flora's share. Plant pace (the 10 h year) is
     unchanged. Test with the stride template (foliage −2 % went with the 4 → 40 step).
     Medium value, since flora's display share is already small.
   - **(c) Staggered sub-processes.** Seeds, decomposition and shade could each run on their
     own slower clock, as `due_in_window` already allows (`step.rs:218`).

## 6. Fauna senses

1. **State.**
   - **Cone**: a fixed ray fan per controller observation (sectors × yaw × pitch,
     `manifest.rs:1769-1774`), DDA cell by cell against terrain, water surface and an
     occupancy map of stands, resources and bodies.
   - **Detritus cue field**: an active-set node graph on support faces, updated every 10
     ticks (`senses.rs:16-30, 76`).
   - **Scent** (Veilhound and others) and nectar beacons are cached in a 3-D tree
     (fe21689f).
2. **Rate.**
   - Walkers 0.25 s. **Flyers (bellwings, 29–147 per d72 world in the stride check) every
     tick.**
   - Remote senses and places run at their own "remote-sense cadence" (`places.rs:1`).
3. **Cost.** 14–15 % of a training copy (item 1). Fauna was ~3.8–4.7 ms/tick at 1 thread on
   d72 (item 4), after FAUNA-SPEED had already halved it.
4. **Consumers.** Controllers (heuristic or GRU) and places/reflexes. The ray fractions
   (clear, foliage, body) feed observations at sector resolution.
5. **Timescale.** Prey and predator motion is sub-second. Static places (water, roost, fruit)
   change over minutes to hours.
6. **Candidates.**
   - (a) Flyers at 0.1 s rather than every tick, with the motor holding the action between
     samples as walkers do. A behaviour change (reaction latency), so it needs the behaviour
     thread's view. Saves up to ~4/5 of flyer sensing (est.).
   - (b) Event-driven static senses: re-query places only when the body has moved more than r
     or the world revision under it changed. This is partly done by PLACES-SPEED.
   - (c) Batched rays or occupancy, already estimated at .5–1 ms in e8ee5199. That is code
     speed, not modelling.

## 7. Brains / controllers

- **State.** GRU plus the two-layer top per body; hidden state per animal.
- **Rate.** The controller period above.
- **Cost.** 1.4–1.7 % of a copy (training review).
- **Consumers.** The act step.
- **Candidates: none.** "Batching inference would buy nothing" (`training-review:156`). Not a
  fidelity lever.

## 8. Route graphs / pathing

1. **State.**
   - Per founder lineage, a graph whose **nodes are voxel support faces** the adult disc
     stands clear on. Edges are steps the motor can take. Plus components, extents and line
     edges (`encounter.rs:482-504`).
   - It depends on terrain **and on water depth** (wade, `encounter.rs:545, 690`).
   - The index is an `FxHashMap<Site, usize>`; adjacency is `Vec<Vec<usize>>`.
   - Hunters cache distance fields per goal (`lib.rs:5047-5062`).
2. **Rate.** A full rebuild per lineage whenever 60 s have passed since the last build
   (`lib.rs:5035-5041`), whether or not anything changed.
3. **Cost.**
   - **The LS graph build is 1.0–1.2 s per refresh, and the max tick is ~1.8 s on wide** (open,
     ledger item 7).
   - d96 den renewal rebuilding every tick cost 32.9 → 5.7 ms when fixed (359efe4b).
   - Average share unmeasured; the spikes are the problem.
4. **Consumers.** Pack routes, patrol, hunting, glider checks, the jump reflex's off-graph
   exit, the founding and habitat verdicts. They need connectivity and per-node wadeability.
   They read nodes at face resolution.
5. **Timescale.** Terrain changes almost never (edits). Water depth at a face changes over
   minutes to hours, apart from showers.
6. **Candidates.**
   - **(a) Event-driven rebuild.** Rebuild on `terrain_version`. Keep the graph's topology and
     re-evaluate wadeability only for faces whose water depth crossed a lineage's wade
     threshold (a dirty-face list from the water's wet set).
     - Gives the same graph at lower cost (exact if done right).
     - Removes the 1 s spikes.
   - **(b) Hierarchical graph for large maps** (HPA*-style clusters over chunks, faces only
     inside the active cluster). Standard in games. Essential for the colony-sim maps: a face
     graph's build is O(area) per lineage.
   - **(c) Coarser nodes for big bodies.** The loftstrider's disc spans ~10 faces, so a 2×2 or
     4×4 face supernode loses nothing at its scale.

## 9. Motor / locomotion

1. **State.** Disc bodies in metres (667ac971): pose, held action, motor budget. Bounded
   sub-steps per tick against voxel geometry (`motor_walk`).
2. **Rate.** Every tick.
3. **Cost.** Inside "fauna other (places refresh, body)": 10–21 % of a copy. **There is no
   split between motor and places.**
4. **Consumers.** Positions for everything; the pack draws interpolated positions.
5. **Timescale.** Sub-second; a 1 BL/s cruise.
6. **Candidates.**
   - Bodies far from any other body and walking a known straight graph line could advance
     analytically along it, collision-checking only at nodes. Standard: kinematic paths with
     sparse collision.
   - Value unknown until motor is split out of "fauna other". **Measure first.**

## 10. Guts / metabolism

- **State.** A handful of scalars per animal: reserve, body, gut contents, fuel, N pool.
- **Rate.** Every tick (maintenance, digestion).
- **Cost.** Unmeasured. It is scalar arithmetic per animal (~250 animals on d72), so likely
  well under 1 %.
- **Consumers.** Behaviour, growth, death, census.
- **Candidates.** Could step at 0.25–1 s with exact exponential updates. The savings are
  negligible. **No action.**

## 11. Carcasses, litter, nutrients

- **State.** A `Ground` per support-face site (`flora/src/lib.rs:602-641`): mineral, litter
  (+ energy, mineral), dead wood, carrion, fragmentation timer, seed bank. Scent and detritus
  fields read it.
- **Rate.** Decomposition runs on the plant step (2 s). The cue field every 0.5 s.
- **Cost.** Inside flora; not split. The cue field runs on its active set only.
- **Consumers.** Shredders and snails (per face under the mouth), stand income (the site's
  mineral), scent.
- **Timescale.** Hours to days.
- **Candidates.**
  - Per-face pools are fine on today's maps.
  - For large maps, merge litter/mineral on faces with no stand and no recent deposit into
    coarser patches (2×2 or 4×4 faces), split on demand. Est. small.
  - There is precedent for lumping a world term: bellwing larval crowding was built "lumped
    per lineage over the floor, like the atmosphere" (ledger, BW-CYCLE).

## 12. The webmodel (the far end of coarsening)

`cubarium-webmodel` is the mean-field budget model. Per the brief, WMSYNC matched 220 of 523
stock checks, and the main gap is space. It shows what a no-space model loses:
- who can reach which patch;
- predators' search;
- shore and edge habitats.

These are the things any coarsening below must keep. It is the right tool for budgets, and the
wrong tool for anything spatial.

## 13. Presentation pack

1. **State.** A change-only pack (3c94dd34) of the voxel texture and figures. Godot feed: 16³
   chunks × three byte planes (material, free, pore), with pore swept over `pore_sweep`
   updates (3e5be27f).
2. **Rate.** Every tick on the display.
3. **Cost.**
   - Wide: 5.3–6.0 ms per tick. **Pore 1.47, free .92**, then grid-sized phases ~1.5 and
     organism-tied ~1.5 (H3).
   - It runs serially after the step (~13 ms) until backlog item 9's double buffer.
   - 256: ~1.0 ms.
4. **Consumers.** Only the viewer. **It is purely visual.**
5. **Candidates.**
   - (a) Pore: pack only exposed faces, quantised to the mesher's `WET_LEVELS`, swept over N
     ticks. Wet soil fades slowly anyway, and "nothing pops" is satisfied if changes ease.
     Est. −1.2 ms of 6 on wide.
   - (b) Free water: pack only wet cells that changed by more than a visible ε.
   - (c) Pack off the critical path (H3's own lever; code, not fidelity).

---

## 14. Voxel size: what is tied to 0.125 m, and what 0.25 m would break

**0.25 m is not foreign to the code:**
- `world.voxel_m` is a config knob whose default is **0.25** (`config.rs:130`).
- Engagement arenas and balance sweeps run at 0.25 today (`config/engagement*.toml`,
  `config/balance/*.toml`).
- Flora voxel geometry (root boxes, hop, mycelium reach, substrate reach) is **authored on the
  0.25 m reference** and multiplied up for finer grids (`flora/src/lib.rs:3659-3690`; the
  registry's "reference voxels (0.25 m)" unit, 38 rows).
- Material conductivities are authored on the 0.25 m reference cell (`material.rs:25-30`).
- Bodies are in metres (667ac971).
- Vaulttree models were baked "at both voxel sizes" (b8b08f17).

**What is tied to the grid (it would change or break at 0.25 m):**

| thing | unit today | at 0.25 m |
|---|---|---|
| terrain generator: `world.ridge.*`, `terrarium.yard_blend_voxels`, `arch_*`, `river_drop_every`, tiers' `*_rows` | voxels / columns | features double in metres. Presets need re-authoring in metres or a scale pass |
| world presets' width/height/depth | voxels | halve them to keep metres; the u128 row mask caps 128 rows = 32 m tall at 0.25 (more room, nothing breaks) |
| `founding_min_region_faces` 500 (≈ 7.8 m² at .125) and other face counts (`latticevine.sister_min_dist` 4 faces) | faces | 4× the area unless converted to m² |
| route graph nodes = faces; `climb` in voxels | faces | 4× fewer nodes (cheaper). Small bodies (shredder 0.375 × 0.125 m, capgnawer 0.25 m, step_up 0.25 m) meet 25 cm terraces as exactly one step; a terrace 2 voxels high (50 cm) becomes a wall for them |
| stand per face, `Ground` per face | per face | 4× fewer stands and sites; per-site stocks, densities and founding counts need m² normalisation; a turf stand covers 4× area |
| art: `px_per_voxel` auto; baked `.cvm` models at world pixel scale; pixel-art look | px per voxel | blockier terrain at the same screen size, or half the screen pixels per metre. **Art direction is Wrysk's thread; this is his call, not a technical one** |
| water films and depths | metres (fill fraction continuous) | fine; film/wade compare metres to `water_depth_m` |
| sky fan, quarter-voxel steps | voxels | fine |

**Savings (est.):**
- 8× fewer voxels, and 4× fewer columns and faces.
- Every per-cell water phase scales with wet cells (volume-like) or columns. Expect 4–8× on
  water, the pack and the feed.
- Root boxes return to 18–100 voxels from 100–972.
- Memory drops 8×.

**Difficulty.** Medium-to-hard. The sim mostly supports it (it was the original size). The work
is in the terrain generator's voxel-authored shapes, face-count knobs, the look, and
re-establishing the census baselines.

**Middle path.** Keep a 0.125 m terrain and visual grid, but a 0.25 m (2×2×2) hydrology grid
for pore water (free water stays fine near the surface). Visible water stays sharp; the soil is
coarse where nobody can see it. It is harder to keep the ledger exact at the interface.

## 15. Observer-dependent detail

**Purely visual (could run full rate only near the camera or on screen):**
- the pack and feed;
- the exposed-face wet shading;
- free-water surface detail inside a still lake;
- figure interpolation and pose cross-fades;
- foliage visual states (browse variants);
- the rain quiver.

**Ecological (must run everywhere, possibly coarser):**
- water mass balance, infiltration, soil moisture, the table;
- plant growth, drink and light;
- litter and decomposition;
- animal metabolism, senses, controllers and motion;
- route graphs.

**The open middle (spatial LOD as in colony sims).**
- Off-screen animals could run lower-rate senses and analytic motion along graph lines (RimWorld
  and Dwarf Fortress style: full sim everywhere, cheap representation off-screen).
- Off-screen still water can sleep (§1a). That is LOD by state, not by camera, so it is safe
  for training.
- For the colony-sim maps the scaling problem is ecological, not visual, because harvesting
  must move the ecology everywhere. So the big levers are representation changes (§2b, §5a,
  §8b, §14), not camera culling.

---

## 16. Ranked shortlist (expected savings × confidence the ecology and visuals survive)

1. **Sleeping water columns** (§1a).
   - Display and training; no conflict with live display water.
   - Exchange was 69 % of water on Sep-18; water is ~34 % of a d72 tick even at water_every
     4 (e8ee5199), and larger at 1.
   - Saving is the at-rest fraction (unmeasured). High confidence: spread speed is unchanged
     where water moves.
2. **Coarse verticals (or frozen water) in training twin copies** (§1b).
   - ~1.8–2× copy speed (`training-review-2026-10-14.md:144, 166`). Copies are 94–95 % of
     training wall time.
   - High confidence: twins share the approximation. Training only.
3. **Event-driven route graphs** (§8a), then hierarchical ones for big maps (§8b).
   - Removes 1.0–1.2 s rebuild spikes (ledger LS-SLOW). The graph is identical if dirtying is
     right.
   - Essential for large maps.
4. **Pore in the pack: exposed faces only, quantised and swept** (§13a).
   - −1.47 ms of ~6 ms wide pack (hybrid handoff H3). Purely visual; high confidence.
5. **Implicit saturated zone below the head** (§2a).
   - Removes the per-tick water_table fill over the band (`water.rs:921-950`).
   - Exact by construction. Savings medium and unmeasured.
6. **Per-column (per soil run) soil buckets instead of per-voxel pore** (§2b).
   - Pore only moves vertically (`water.rs:21-37`). Roots read box sums (`step.rs:1610-1676`).
   - Est. 10–20 % of a display tick plus 8 B/voxel. Medium confidence; it loses strata wetness
     banding on exposed faces.
7. **Groundcover as cover fields, individuals for woody plants** (§5a).
   - Flora is ~20 % of a copy (training review). Stands scale with area (~11k on d72).
   - Medium confidence: it changes turf demography; the look is Wrysk's.
   - The biggest lever for the colony-sim maps after the water.
8. **0.25 m sim voxels, or a 0.25 m hydrology grid only** (§14).
   - 4–8× on grid-bound work. Code already supports it (engagement configs, flora authored at
     0.25).
   - Lowest confidence: it touches terrain authoring, small-body stepping and art direction
     (Wrysk's thread).

**Smaller notes, not ranked:**
- Flyers sense every tick (`manifest.rs:1195`).
- Plant step 2 s → 4–10 s (§5b).
- Sparse `SkyMemo` for memory (§4b).

## 17. Biggest unknowns

- **No display-mode per-phase profile after 441f553f.** The fresh timing worker fills it.
- **The fraction of wet columns at rest** on d72 and wide (it sizes candidate 1). A cheap probe
  count would settle it.
- **The stand count by species** (it sizes candidate 7).
- **The split of "fauna other" between motor, places and body upkeep.**
- **The water_table band's share of the water time** on today's worlds.
- Whether the near-edge cross-section shows interior pore (it decides what candidate 6 costs
  visually).
- How much of the training copy's "water 27–36 %" is infiltrate versus fall.
