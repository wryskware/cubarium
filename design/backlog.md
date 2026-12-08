---
design_status: exploration
last_reviewed: 2026-12-08
decision_refs: []
---

# Backlog

> Since 2026-09-16 the backlog is tracked as GitHub issues on wryskware/cubarium
> (labels `backlog`, `tachyon`, `gpu`, `art`). §1 is issue #14, §2 is #15, §3 is #16, §4 is
> folded into #14. This file stays as the long-form spec for those items.

Deferred work Wrysk has named but not scheduled. Each item says who asked, when, and
what "done" looks like. Fable keeps this current; anything picked up moves to a handoff.

## 1. Operator controls: a running list of user-configurable parameters, and a GUI for them

Wrysk, 2026-09-16: "keep a running list of user configurable parameters. at some point,
we'll add them to the webpage so it can be adjusted, or the daemon restarted with those
settings from a gui." Not now.

**Done looks like:** the viewer page (port 7393) exposes these controls, either live where
the presenter can take them at runtime, or as a "restart the daemon with these settings"
form that writes the launch line `scripts/run-cube.sh` uses. Until then this list is the
spec. Add to it whenever a new knob lands.

**Ecological numbers** are the parameter registry: every path, value, unit and range is in the generated `design/parameters.md`. The table below mixes legacy `cubarium run` controls, voxel execution controls and older tuning notes; use the registry for current ecological fields and defaults. Legacy controls do not describe the Godot app.

| knob | where it lives today | live or restart | notes |
| --- | --- | --- | --- |
| Rimling and skewgaze arrival budgets | `fauna.founding.arrival.rimling_*`, `fauna.founding.arrival.skewgaze_*` | world config | The rimling has its own leaf share, generation and emergence costs, and founding-cohort sizes. The skewgaze budgets adult and chick food against measured rimling emergence. |
| plant step spread `flora.plant_slices` (ships 40; 1 = the whole step on one tick) and `flora.plant_slice_tile` (ships 16 columns; 0 = bands of x) | FloraConfig fields (`[flora]`, saved in the plant layer's config doc) | live (a changed count reseeds the slices' clocks) | PLANT-SPREAD 2026-11-02: each tick of the plant clock steps one slice of the world's columns, so the 0.45 s plant tick is gone. |
| foliage shoulder `CUBARIUM_FOLIAGE_FULL` (0.5..=1.0, ships 0.85; 0.95 recommended by G, on the cube since 2026-09-16) | env var, read once at first presenter build (`art_present/habitat.rs`) | restart | 1.0 vetoed (bare wood on ungrazed stands). Logged at startup when overridden; not in `/status`. |
| world config TOML `--config <toml>` (every `WorldConfig` field: plant, producer, organism, drives, detritus, weather, founders, capacity, seed) | `cubarium run --config`; selected ecologies under `runs/ecology-v1-calibration/selected/` (`baseline.toml`, `fast-leaf.toml`) | restart, fresh world only (never migrate) | Policy files are refused by name against a different ecology. |
| `--seed <n>` | CLI, overrides `config.seed` on a fresh world | restart | |
| `--speed <x>` (0 = unlimited, no clock) | CLI | restart | |
| `--fps <n>` | CLI | restart | |
| `--care` (care journal / care effects on) | CLI | restart | |
| `--neural <policy.json>` + `--neural-count <n>` | CLI, fresh world only | restart | Refused on resume and across ecologies. |
| `--sink shim|web|none`, `--mirror-web`, `--web-port`, `--addr`, `--art <dir>` | CLI | restart | |
| `--telemetry`, `--fields`, `--events`, `--out`, `--every`, `--scale` | CLI (diagnostic outputs) | restart | |
| apex spawn controls (introduce one or two adults, paid lifecycle, never restocked) | viewer page | live | Present since ecology v1. |
| `organism.move_cost` (ships 0.00036; F measured 0.0018 and 0.006, both overshoot) | `WorldConfig` via TOML; calibration `--prices` axis | restart | Candidate for a slider once the finer ladder (I) reports. |
| voxel **local-exchange water flow** placeholders: `FLOW_PER_SUBSTEP` (**0.5**, the fraction of a head difference one face passes in one substep — the largest value that cannot make a pair overshoot) and `HEAD_PASSES` (**4**, how many local passes carry head through submerged water per substep, so pressure reaches 16 cells a tick) | `crates/cubarium-voxel/src/water.rs` (2026-09-18, the local exchange) | restart | **Untuned local-exchange constants**, defined in `crates/cubarium-rules/src/water/mod.rs`; sky-open water now uses enabled-by-default virtual pipes (`world.pipes`), while covered passages use this exchange. In September they replaced the connected-region solver, which levelled every water body in one substep and was 45 % of the tick; the exchange relaxes toward the same answer instead (a U-tube in about a second, a ten-column roofed passage in a few). `water_substeps` **4** is unchanged and is the third number in the same rule. Measured effects of the change, statistically: the world holds the same water (217.379 against 217.365 m³ over `community 60`) and the soil the ecology reads is the same to three decimals, but ten times fewer cells hold free water (1,995 against 19,524 — fewer, deeper puddles instead of a film over everything, which moves `water_depth_m` on support faces), the world drains a little faster, and a **closed surcharged passage no longer settles flat**. All three are recorded in `design/7_Research/voxel-tick-profile-2026-09-18.md`. |
| voxel **minimum spreading depth** placeholder: `MIN_SPREAD_DEPTH_M` (**1.25e-7 m**, 0.125 µm — free water shallower than this, in metres of depth in its own cell, makes no horizontal offer in the exchange; it still infiltrates, evaporates, falls and offers downward, and nothing is deleted) | `crates/cubarium-voxel/src/water.rs` (2026-09-22, package C) | restart | **Now limited to water over void or water that is not full:** WATER-FILM (`36f35ea9`) retains 2 mm over rock and 4 mm over soil; only excess spreads. This smaller cutoff was **chosen from one September census**, as the smallest decade past which the desktop world's forced shower stops getting steeply cheaper (shower step 20.9 -> 13.7 ms, proposals 303 k -> 171 k per tick; ten times the value gives 12.5 ms / 135 k, a hundred times 11.1 ms / 125 k). Pooled and pore water move by under 0.05 % at any of the three values. Ten times it fails `landform_composition`'s spring-route check, which counts invisible spray near the spring. |
| voxel tick **thread count** `SimConfig::threads` / top-level voxel TOML `threads` (0 in the host config = choose a pool size from available parallelism minus the presenter reserve; direct `SimConfig::default()` uses available parallelism, while `World::step` / `Fauna::step` use `default_threads()`, reserving one core; `step_with(1)` is serial) | `cubarium-voxel-sim/src/lib.rs`, `cubarium-session/src/params.rs`, `cubarium-voxel/src/world.rs` | restart | Execution setting; `SimConfig::overlap` is a separate rule-affecting switch, enabled by default, that lets biology read the previous water state. The September thread-count timings in `design/7_Research/voxel-tick-profile-2026-09-18.md` predate that default. |
| voxel **ground-pool bulk density** `CueConfig::pool_bulk_density` (default **80** organic units per m³): pool depth is organic matter divided by face area and density | `crates/cubarium-voxel-fauna/src/knobs.rs`; consumed by `senses.rs` and recorded as `pool_density` in manifests | restart; manifest compatibility checked on policy load | Registered as `fauna.cue.pool_bulk_density`; the old `senses::POOL_BULK_DENSITY` constant no longer exists. |
| voxel **founder cruise** `FounderPhysiology::cruise_body_lengths_per_s`: each lineage supplies its own speed in body lengths per second; `manifest::cruise_body_lengths_per_s(founder)` reads it | `crates/cubarium-voxel-fauna/src/body.rs`, `manifest.rs` | restart; manifest compatibility checked on policy load | Registered per lineage in `design/parameters.md`; the old `CRUISE_BODY_LENGTHS_PER_S` constant is now a function over physiology. |
| voxel **heuristic teachers' escape reflex** (`TeacherConfig` defaults): `motor_refused` **0.5** (motor_delivery below it is a refused motor), `escape_samples` **3**, `escape_creep` **0.3**, `drop_proximity` **0.55** (forward sector's mean hit proximity with only the floor rows hitting), `flat_clear` 9/15 ± half a ray | `crates/cubarium-voxel-fauna/src/knobs.rs`, consumed by `controller.rs` (2026-09-22, P5-A item 9) | restart | Teacher internals, not model numbers: nothing in the world reads them, but the clone and ES start from what these teachers do. The drop threshold sits between an adult's one-voxel step down (≈0.65, walkable) and a two-voxel drop (≈0.47). |
| voxel **shredder teacher's correlated walk** (`controller.rs`, `Wander`; the browser keeps its flip-every-three-samples search): hold the heading `TeacherConfig::wander_hold_min` / `wander_hold_max` (defaults **8–24** samples, 2–6 s), then turn `wander_turn_samples_min` / `wander_turn_samples_max` (defaults **1–4** samples) at effort `wander_turn` (default **0.8**), sign random, seeded from the body's first observation | `crates/cubarium-voxel-fauna/src/knobs.rs`, consumed by `controller.rs` (2026-09-22, P5-C S3) | restart | Teacher internals, placeholders: the shredder teacher's no-signal search in place of the flip-every-three-samples zig-zag, which covered ~7 m² in 4 min. |
| voxel **shredder training production replay** (P5-C S1): `PRODUCTION_BUCKET_TICKS` **100** (a replay's litter deposits are summed per 100 ticks and handed in at the bucket's first tick) | `crates/cubarium-search/src/es/voxel/landscape.rs` | recompile | A fixture choice, not a rate: training only. |
| voxel **startup acceptance bar** `FoundingConfig::accept_founder_hours` (**N = 1.0** founder-hour): a seeded world is accepted only if every founder-occupied walkable component holds reachable edible stock of at least `N · founders · upkeep`, upkeep = the lineage's adult basal maintenance `core.maintenance_per_s · core.body_max · 3600` (browser **0.18**, shredder **0.045** organic/h), and (shredder) a living litter-shedding stand or glowcap rooted in it | `crates/cubarium-voxel-sim/src/habitat.rs` (2026-09-22, package 4; decisions §8) | restart, fresh world only | **An authored placeholder, not a measured bar.** Stock is organic matter as it stands, not assimilated; production per hour is reported beside it and not gated (package 6 needs it). In the September seed-1 check every preset passed on its first try; that check did not measure the bar on later worlds. |
| voxel **dung** `LifeConfig::gut_void_s` (default **30 s**) | `crates/cubarium-voxel-fauna/src/knobs.rs` (`fauna.life.gut_void_s`; introduced 2026-09-24, Wrysk: animals poop) | restart; the schema-17 introduction is historical | **An authored placeholder.** Every animal holds a `gut`: the `(1 − yield)` undigested share of each bite (with its energy), the mineral a bite brings beyond what its tissue needs, and the mineral respiration sheds with the organic matter it burns (same fraction rule as energy, so body mineral stays in proportion to tissue). Every configured `gut_void_s` of age the gut is dropped on the animal's face as litter; a death puts it in the corpse. The original dung change meant that excess mineral is no longer deposited per bite, and the undigested share is no longer respired. |
| voxel **founding-loop bounds**: `HABITAT_TRIES` **8** (lake-gated worlds pre-rolled, seeded and judged before the best is kept), the opening shower's cap `SHOWER_CAP` **6000** ticks and the drain's cap `DRAIN_CAP` **2400** ticks | `crates/cubarium-voxel-sim/src/found.rs`, `crates/cubarium-voxel-sim/src/habitat.rs` (2026-09-22, package 4; moved out of the host by P5-B) | restart | Bounds, not rates: the drain stops on `World::settle`'s convergence and the shower when its allowance has fallen; the caps only end one that would not. Measured at seed 1: drain converges in 100 (`small`), 1,889 (`default`), 1,235 (`wide`) ticks. Each habitat try costs one pre-roll: 2,066 / 4,845 / 3,735 ticks on `small` / `default` / `wide`, 10–16 s on the desk. |
| voxel **training-world fixture placeholders** (P5-B): the arena's `ARENA_BYSTANDERS` **2** bodies of the other lineage, arriving `StartingStores::HUNGRY`, kept `BYSTANDER_CLEARANCE` **9** squared standard columns (0.75 m) from the start and every patch; a shredder **cap** patch split **half** glowcap cap tissue, **half** the litter it fruits on; arena **carrion** laid at the arena litter's mineral fraction **0.02** and energy density **2.0**; the browser **seedling** patch a bloomcrown at **0.2 · `wood_max`** (the seedling stage's own bound); D11's body draw **uniform in structure** over `[body_min, body_max]` with **no reserve**; the landscape redraw stride `LANDSCAPE_REDRAW_STRIDE` **1000**; the mid-shower capture at the first tick the shower's allowance is **half** what it was after its first tick | `crates/cubarium-voxel-sim/src/arena.rs`, `crates/cubarium-search/src/es/voxel/{driver,landscape}.rs`, `crates/cubarium-voxel-sim/src/habitat.rs` (`pre_roll_capturing`) (2026-09-22, P5-B) | code only; training fixtures, not the live world | **Fixture choices, not rates, and nothing measured any of them.** The stocks per patch are the arena's old ones (litter tile 0.2, Stage-B patch 0.015 halved for the initial one, browser stand 0.06). The stride exists because consecutive seed bases kept each other's worlds under the live `base + 1` redraw (13 of 48 training foundings). |
| pursuit stopping rule `--pursuit-stop {reach-envelope,half-space}` (ships `reach-envelope` since 2026-09-16) | `cubarium-search` only — `calibrate`, `precondition`, `factorial`, `es-population`, `apex-audit`; a `World` transient (`World::set_pursuit_stop`), never a `WorldConfig` field and never persisted | restart, fresh world only | **Not a knob for the viewer.** `half-space` exists to reproduce rows retained before the adoption and nothing else; the cube has no reason to run it, and a world saved under one rule is refused under the other (schema 17). List it here so the list is complete, not so it gets a slider. |
| voxel **standing-water reader** `Config::standing_support_fill` (default **0.5**: water above a cell counts as standing only while that cell is at least half full) | `crates/cubarium-voxel/src/config.rs`, consumed by `VoxelView::standing_depth_m` | restart | Registered as `world.standing_support_fill`; a reader over fills, not solver state. |
| voxel habitat seeder: `SpeciesConfig::{founder_per_m2, founder_colony, founder_cap}` | `crates/cubarium-voxel-sim/src/habitat.rs`; per-species config in `cubarium-voxel-flora` | restart, fresh world | Registered per species in `design/parameters.md`; `PRODUCERS` now orders eight species, with vaulttree first, rather than storing density/patch/cap tuples in the host. |
| voxel **organism models** (package V, `design/handoffs/voxel-organism-models-2026-09-23.md`): `organisms = "models" \| "glyphs"` and `models_dir` (**assets/voxel-models**) in the voxel TOML; the bake's `VARIANTS` **3** per size step and `BINS` **5** animal size bins (newborn to adult, evenly spaced in length); a size step wherever the crown height crosses a **whole voxel** or the radius a **half voxel** | `crates/cubarium/src/voxel/mod.rs` (`VoxelConfig`), `scripts/blender/bake_voxel_models.py` | restart (keys); rebake + restart (bake constants) | **Placeholders.** Thinning keeps a foliage/drape cell iff 24 bits of a splitmix64 hash of `(stand id, offset, layer)` fall under the layer's `stock / capacity` (`model::keeps`); the variant is the same hash of the id mod the variant count. Wilt is quantised to **5** levels (`model::WILT_LEVELS`), a bloom opens at a parcel of **half** a package (`model::RIPE_AT`), a starving animal's body takes the wilt tint at **0.5** (`animal::STARVING_TINT`) and its accent `#7A2A78`. |
| fauna **shared maps** (FAUNA-MAPS M1, `design/fauna-shared-maps-plan-2026-10-31.md`): `fauna.maps.forage` (**on**: the glider searches read the forage index), `fauna.maps.forage_block_m` (**1.0** m blocks, whole columns), `fauna.maps.forage_safety_refresh_s` (**10** s) | `crates/cubarium-voxel-fauna/src/maps/{mod,forage}.rs` (2026-10-31, FAUNA-MAPS-1) | restart (fauna config) | **Speed only, no behaviour.** The index is exact (same candidates, same choice; oracle rows `forage_fruit`, `forage_check`, `forage_roost`); off, every search scans as before. Derived: not saved. |
| fauna **plant clock** (FAUNA-MAPS M2, PLANT-CLOCK, `design/fauna-shared-maps-plan-2026-10-31.md`): `fauna.maps.plant_clock` (**on**: between plant steps the occupancy grid and the beacons re-read only what the plant layer's change list names, and a frozen nectar smell takes the stage's lures), `fauna.maps.bloom_block_m` (**1.0** m blocks, whole columns: the flower fan's bloom buckets) | `crates/cubarium-voxel-flora/src/touched.rs`, `crates/cubarium-voxel-fauna/src/{live_grid,light,scent,flight}.rs` (2026-10-31, FAUNA-MAPS-2) | restart (fauna config) | **Speed only, no behaviour.** Exact (oracle rows `grid_patch`, `beacons_patch`, `bloom_hit`, `nectar_lures`); off, everything is compared whole as before. Derived: not saved. |
| fauna **water fields** (WATER-FIELDS, M5): `fauna.maps.water_fields` (**on**, ripple-snail water and wet-bank fallback by walk distance), `fauna.maps.water_film_every_s` (**2** s, independent film timer) | `crates/cubarium-voxel-fauna/src/maps/water.rs` (2026-11-02) | restart (fauna config) | Water and moisture refresh on the route-water period capped at **1 s**, terrain and graph changes invalidate immediately. Film scores read live stock after cached eligibility. Derived, rebuilt on load. |

## 2. Artwork pass

Wrysk, 2026-09-16, on G's soil-band dead-wood stub (a cut-down stage-0 mushroom in the ash
tone): "i think a purpose drawn one is better, but lets put that in a backlog too and do a
artwork pass later."

**Done looks like:** one authored tile set for a dead-wood snag in the soil band (and its
fade), under `assets/atelier`, replacing the `Mask::Axial` cut in `habitat.rs`; the
`art_ecology` soil-mark tests re-pointed at it. Also queued for the same pass, from B's and
G's notes: the stripped-canopy silhouette is less articulated than the side-face plant; the
water band shows nothing for dead wood; a tall dead column has no authored crown.

Queued by the package V colour pass (2026-09-23; Wrysk: "do a colour pass. feel free to get
creative with it. we dont need a strict 8/16bit color palette"): **every organism colour on
the model path is a look placeholder** for Wrysk to judge, all in one file,
`crates/cubarium/src/voxel/colours.rs`. One hue family per species (bloomcrown hot pink,
umbrellafrond turquoise, vaulttree emerald with cyan drapes, lanternberry lime with orange
lanterns, siphonreed pale celadon with magenta heads, springturf mint, velvetpad cobalt,
stonecushion pale lilac, glowcap aqua); a base-to-tip ramp in `BANDS` **4** height bands;
shadows pulled **0.55** toward indigo `#140A3C`; coral frondgrazers with cyan eyes, gold
littershredders; the cropping flash pale yellow `#FFF27A`. Judge with
`cargo run -p cubarium --release --example voxel_specimens -- OUT.png [--wilt W]`, which
draws every species at three sizes on a flat strip. Known and not colour: the adult
siphonreed bakes as a solid 3×3 column (its stems merge at 0.125 m), and glowcap and
littershredder are one or two cells.

Queued by voxel round 5c: **the frondgrazer's glyph is an interim placeholder.** The
presenter draws an animal as a 2x1x2 block of voxels in one chartreuse placeholder colour
(`crates/cubarium/src/voxel/animal.rs`, `INTERIM_ANIMAL_SRGB`), with no articulation, no
facing and no sub-tick motion between faces, and the GPU part table reserves ids 6 and 7
beside it for whatever the real look needs. The colour was chosen only to be unmistakably
*not* art — it is the one hue neither the five plants nor the strata use. The study at
68a8215 is paused and not canon; when `design/voxel-art-direction.md` lands, a follow-up
package replaces this module's geometry and colour and the `sink/gpu` stager that feeds it.

Queued by voxel round 5a: **remains on a voxel site have no glyph at all.** `Ground::carrion`
is a stock the model now keeps and decomposes, and neither the voxel presenter
(`crates/cubarium/src/voxel/stand.rs`, which draws stands and seed sprouts) nor the cube's
soil band draws it, so a corpse is invisible where a seed cohort is a sprout cell. The round-5a
brief put the glyph in the backlog on purpose — nothing deposits carrion until a consumer
exists. The look belongs to Wrysk's own art-direction thread
(`design/handoffs/voxel-art-direction-handoff-2026-09-17.md`): the agent-made consumer study
is **paused and not approved**, so nothing here proposes a palette or a shape for remains.

## 3. A light physics engine for movement

Wrysk, 2026-09-16: "i dont think a light physics engine is the wrong call to
implement at some point regardless", after directing that movement cost follow
rough physics (mass, momentum, bodies as balls or cylinders, turning cheaper
than moving, no modelling of outstretched claws).

**First step (flat-era proposal; not started on the voxel world):** every body a
uniform disc, rotation as energy-equivalent speed, an energy envelope, apex grasp
excluded from turning. It goes to Wrysk before it touches a live world.

**Done looks like:** a motor model where a body's motion cost is work against
inertia and drag: mass from structure, a moment of inertia from a simple shape,
a cost for accelerating (momentum) and for sustained speed, the same rule for
every body including the apex. Kept deliberately light: no collisions, no
contact forces, no rigid-body solver; a per-tick integrator on `(v, ω)` with a
power budget is the ceiling of ambition. Any step here is a whole-world change:
it goes through the matched calibration rows, records the model in the training
protocol, and is put to Wrysk before deployment.

## 4. Seasons and meta-climates (Core dry season implemented; broader climates remain exploratory)

Wrysk, 2026-09-16: seasons as a potential feature, with different meta-climates
depending on the seeded biosphere or the chosen map type. The Core dry season now exists in
`world.climate.dry_season` and `world.core`; broader meta-climates remain exploratory. The
theoretical-biosphere handoff is asked to say what a climate regime would do to
its web.

What it would mean on the current substrate: the prescribed-weather mode already
takes rain and evaporation as rates, so a season is a schedule over those two
plus day length (sky light) and temperature, which now exist in `world.day` and `world.climate`. A meta-climate is
the parameter set the schedule runs on (wet-dry monsoon, cold-warm, steady humid,
drought-prone), chosen with the map type or drawn from the same seed as the
biosphere so a world's plants are the ones that fit its year. The atmospheric
recycling mode in the terrain proposal (§4) is the other half: a season can move
water between the atmosphere store and the ground without inventing any.

Why it earns a place: the ecology's disturbance regime is otherwise flat. A dry
season that lowers the water table and contracts the pond is the cleanest way to
get the "dry weather contracts habitat toward the spring" story, dormancy and
seed banks a reason to exist, and boom-and-bust a rhythm a viewer can read.

Open questions for whoever picks it up: season length against organism lifetimes
(a season must be long enough for succession to show and short enough that a
desk viewer sees more than one); whether presentation lighting follows the
season or stays constant (roadmap §5 keeps it constant); whether the player
chooses a climate at world creation or unlocks weather control later.

## 5. Really good lighting on high-end PCs (feature to explore)

Wrysk, 2026-09-16: filtered sunlight through canopy, volumetric fog, raycast
shadows. Go ham on high-end PCs. The Tachyon panel and the cube keep the flat
pixel-art path; this is a second presentation tier for the desktop and, later,
the game, drawn from the same voxel world.

What the substrate already gives it: a true voxel volume with materials, free
water per voxel, a water table, the geometric sky-visibility fan (the same
hemisphere the ecology reads light from), canopy occupancy per stand with a real
crown height and radius, and a fixed elevated-orthographic camera. A lighting
pass has geometry to trace against; nothing has to be invented for it.

Candidates, roughly in order of what each buys: sun direction with raycast
shadows from terrain and crowns (the ecology's shade becomes visible, which the
first-wave presenter cannot show); filtered light under canopy as dappled
transmission rather than a flat tint; volumetric fog and haze that reads the
basin's humidity and the pond; wet surfaces and water refraction; emissive
glowcap light that is actually a light source; day and night once the ecology
has a day. Keep the ecology's light model as the source of truth: the picture
may shade more finely than the model, never differently.

Constraints: pixel art is still the look, so the lighting pass shades the
4 px per voxel picture rather than replacing it with 3D; the fixed camera keeps
this tractable (a single view, precomputable visibility); the cube and the
panel must never depend on it.

### 5a. Cached surface shadows (Wrysk, 2026-09-25: "backlog it for the next round")

Today every lit pixel traces up to 128 cells toward the sun (`sunReaches`), every frame.
That is 2.8 of 4.9 ms per lit frame on the 5080 at 13 px (V's switch table). The shadows
barely change, so trace them only when the sun or the world moves.

- **Shadow map.** Bake a light-space shadow map (the depth of the first occluder, a few
  texels per voxel), and have each pixel do one lookup. V's per-voxel sun-visibility volume
  (`sunvis`) is too coarse: surfaces would get blocky shadow edges. Crowns are still
  deterministic per cell through `crownLets`, so the map stays exact.
- **Moving things.** Animals cast shadows, and those would lag behind them between bakes.
  Keep a cheap every-frame check for animals only, or drop animal shadows.
- **A moving sun.** Fading between bakes a minute apart can ghost a double shadow at dawn
  and dusk. The bake is cheap on the GPU, so rebake every few seconds while the sun moves
  and never while it holds still. Nothing pops.
- **The panel.** This may be the main lever for lit on the Tachyon. Lit there was 288 ms
  per redraw against 42 ms flat. Measure how much of that is shadows before counting on it.

## 6. Deferred decisions

- Shoulder 0.85 vs 0.95: Wrysk does not want to tune now; 0.95 stays on the cube by env
  override, 0.85 stays the shipped default. Revisit when the GUI exists.

## 7. CPU voxel renderer stays basic (Wrysk, 2026-09-23)

The CPU renderer keeps its current flat look for good: it is the PNG diagnostics path,
and less detail helps there. Textures and other art go into the GPU renderer only.
Later, not now: layers in the CPU renderer that can be toggled on and off (terrain,
water, flora, fauna, haze) for diagnostic captures.

## 8. Colour morphs: alternate colourways as lineages or an option (Wrysk, 2026-09-24)

Each animal has a final colourway plus a kept alternate
(`art/gen/SIGNOFF.md`, "Animal bodies and colour: final"). Wrysk likes some alternates
(the orchid-pink seedporter, the periwinkle frondgrazer), so keep them. Later, not now:
either a heritable colour morph (a lineage trait the presenter reads, so a population
visibly carries its founder's colouring) or an operator option to pick the colourway.

## 9. Presentation decoupled from the sim (Wrysk, 2026-10-07)

The October 7 measurement below predates the session and current renderer. The app now runs
the sim in a session thread; RB-FEED (`98c3e30d`) also stops building an unread view feed.
The renderer still has packing work; this does not establish that all presentation stalls
are solved (see `design/7_Research/render-map-2026-10-31.md`).

At the time, the standalone loop packed each tick right after the step, so a tick cost
step + pack (wide 640×128×96 world at minute 60: 13 + 15 ms; about 1.6× speed headroom at
the 20 fps this renderer needs). A plain double buffer — copy what the pack reads after
each step, pack it on its own thread while the next step runs — would make it about
max(step, pack) and roughly 3×. Wrysk: "ill pin it for now. with the new renderer we
should support things like running uncapped by presentation and just sampling the world to
render it." The Godot renderer should take that shape: the sim runs at its own speed and
the presentation samples published snapshots.

## 10. One save format (Wrysk, 2026-10-07: "i guess if its an easy package" — it wasn't)

Two formats coexist. The game's whole-world save (directory with `meta.json`, written by
`cubarium-session`'s store, `cubarium voxel`'s `save`, and `cubarium-world`) is what the Godot
game loads. The study tools write the older three-file layout (`world.bin`, `flora.bin`,
`fauna.bin`, `minute`) in about 13 files (`voxel_census`, `phase_profile`, `succession_study`,
`light_study`, …), read back by `cubarium-voxel-sim/src/saved.rs`. Unifying means moving the
whole-save format down into the sim crate (the session crate sits above it) and pointing every
study tool at the one writer and loader. Medium; touches tools other threads use mid-study.
`cubarium-world found|advance` covers making game-loadable saves headless meanwhile.

## 10. Water table as a new-world setting (Wrysk, 2026-10-07) — SHIPPED as Low / Medium / High (0.375, 0.75, 1.125 m) on the new-world screen (`game/ui/new_world.gd`); `lake_scale` below stays parked

The wide terrarium's lake grows by its water table (`water_level_m`), and Wrysk picks 0.375
or 0.75 per seed. He would like to set it when choosing a seed in the new-world screen
(`design/handoffs/godot-direction-2026-10-07.md`): "it could be sortof approximate. doesnt
have to be a full recomputed world which might take way too long when just like moving a
slider". A cheap preview is possible because the table only decides what floods on a fixed
heightfield: re-flood the generated terrain at the slider's level without regenerating.
First pass: "lets not put a lot of effort on it and regenerating the worlds is fine until i
get tired of waiting lol".

`lake_scale` (a larger carved basin) is parked at 1.0 in the wide config: at 1.5 and 2.5 it
read as a dug-out. Its basin shaping needs rework before it is used; an unmerged attempt at
shaping the basin before erosion is on branch `water-table-basin-wip` (erosion silts such a
basin level with the yard; the massif's first riser is a long straight cliff any high table
reaches).

## 11. Seedporters groom loftstriders (Wrysk, 2026-10-08: idea, someday)

"eventually might be cool to have seedporters be able to climb loftstriders and like clean out gunk
of bugs from between their tusks." This would be a cleaner symbiosis. Seedporters already climb (the
climb pose, `5e819d74`), so a loftstrider would become something they can climb. They would feed on
bug gunk that builds up round the mouth ring, between the six tusks. Not designed and not scheduled.

## 11. Move the renderer to wgpu (Wrysk, 2026-10-08: "yeah this is why we shouldve been using wgpu... backlog it i guess. no need to switch graphics backends tonight")

**Merged; implemented and verified in the 2026-10-11 wgpu migration.**
The safe wgpu renderer covers the existing flat/voxel, figure, plant, weather,
bloom and presentation passes, with maintained WGSL. Godot's async warm-up and
preview tiers share per-device resident pipelines. Direct ash resources are
removed and the GPU crate forbids unsafe code. The legacy Linux panel uses
readback copied into safe DRM buffers; native pipeline disk-cache blobs are
replaced by safe process-resident reuse. See the
[renderer handoff](handoffs/wgpu-renderer-2026-10-11.md) for captures and checks.
The notes below record the original deferral.

The no-unsafe rule (WORKING_POLICY, 2026-10-08) and the renderer collide: `cubarium-gpu` talks
to Vulkan through `ash`, whose every call is `unsafe` in our code (213 uses). `ash` was chosen
only because the Tachyon panel needed zero-copy dma-buf scanout, which wgpu couldn't export
without dropping to `wgpu-hal`; the panel no longer constrains the renderer (D-0005).
- wgpu gives a safe API, Metal natively on macOS (instead of MoltenVK), and lifts the
  Vulkan 1.1 limits the panel imposed.
- Size: about 11,000 lines in `cubarium-gpu` plus the GPU sink's pass setup, and 3,400 lines of
  GLSL (keep them as SPIR-V through naga or translate to WGSL).
- The frame bridge into Godot stays a CPU readback (wgpu can't share Godot's device).
- Order question with H2 (the model pass for smooth rotating animals, which adds new GPU code):
  write H2 on `ash` now and port it later, or migrate first and write H2 on wgpu.
- Wrysk, 2026-10-10: "moving to wgpu would still be better, but i dont think it gets us anywhere
  we cant just do as a all-in-one rewrite later". It stays a later all-in-one rewrite. Meanwhile
  `unsafe` for the `ash` calls in `cubarium-gpu` is exempt from the no-unsafe rule ("im fine
  with the unsafe ash -- that crate is exampt").

## 12. Seedporter night roosts and rain-grounded bellwings (Wrysk, 2026-10-08: one behaviour package after the foliage/calf work) — SHIPPED (fb4cf71b). **Closed.**

"seedporters should prefer to roost in vault trees at night, or up top mesas they can reach by climbing
latticevine." Queued to start once the foliage-states and loftstrider-calf work is finished. It is
behaviour only: at night a seedporter prefers a vaulttree crown, or a mesa top it reaches up a
latticevine wall, over its current rest spot. Check today's night and rest rules (animal circadian
rhythm, weather work of 2026-09-24) before designing.

Same package, Wrysk: "rain should ground bellwings." In rain a bellwing stops flying and lands (on a
ledge, a crown or under cover; check its perch kinds), then flies again when the rain stops. It reads
the same rain signal the plants and weather already use.

## 13. Direct an animal: select it, then command it (Wrysk, 2026-10-08, later)

Wrysk: with an animal selected, let the viewer control it: make it move somewhere, eat a
certain food, or even force it to hunt or attack something. Planned for later; not scheduled,
no design decisions made.

Shape of the idea (all open, none binding):
- **Select, then command.** Click an animal in the viewer/app, then give it an order: go to a
  point, eat a named food (plant species, carcass, prey), hunt or attack a chosen target.
- **Orders feed the animal's own machinery.** The order should override or bias the target the
  brain/heuristic picks, and the body still pays motor cost, hunger, injury and fatigue as
  normal, so a forced animal can starve or die. Check how the brain interface (observations,
  heuristic seeding) would take an injected goal before choosing between "bias" and "override".
- **Open questions:** does the order expire (on arrival, after N seconds, on death of target),
  can the animal refuse when it is exhausted or starving, do orders leave a care-journal event
  (`--care`), and is this a display-mode feature only or also allowed in training/experiments
  (probably display only, so runs stay unperturbed).
- **Relation to other work:** the selection UI belongs to the Godot app shell (D-0005); the game
  roadmap (`design/game-roadmap-2026-09-16.md`) is September exploration; colony work is now the active line (`design/colony.md`),
  while this broader animal-control idea remains deferred.

**Done looks like:** select an animal in the app, issue move / eat / hunt orders, watch it carry
them out within its normal physics, with orders listed in the operator controls (§1).

## 14. Plant pass leftovers (Wrysk, 2026-10-08: "backlog the shadows thing, vines, and reflections. for now lets just call it done")

The plant pass (`[figures] plants = "models"`, merged e5f214f5, the default since) sways plants
and grows them in voxel by voxel. Three gaps were originally left:
- **Shadows during a change — addressed by CELL-SHRINK (`6a49188a`; §23).** The earlier issue was that a plant
  changed its shadow and canopy light at the start of the change, while its voxels take `foliage_fade_s` to grow in. The stamp used to change
  them cell by cell. `[plants] light_by_size` now makes the lighting follow the grow-in.
- **Vines don't sway.** Latticevines stay still on their walls.
- **Plants seen through water** (reflections, a fall, a pool's surface) are drawn by the walk,
  still and under the water's colour, so they don't sway or grow in.

## 15. Where edited-in life comes from, and where removed life goes (Wrysk, 2026-10-09: "its important and i think might be worth implementing depending on where we want to go in the game version")

The world-edit API (merged 39b02553) books every insertion as matter from outside the world
(`introduced_*_in` for animals, `seeded_*_in` for plants) and every removal as matter leaving it
(`removed_*_out`, no carcass). Picking up books out and setting down books back; a move books
nothing. The ledger closes, but the world's own cycle neither pays for an insertion nor gets a
removal back.

Options, to choose when the game version's direction is clearer:
- **Outside (today).** Free, simple; right for study scenarios.
- **Closed world.** A removal leaves a body or litter where it stood (feeding shredders and the
  soil); an insertion draws its organic and mineral matter from the local soil, litter or
  detritus pool, and is refused when there isn't enough.
- **A hidden biomass store** (Wrysk's idea): the xeno-ecologist's ship or base holds a stock.
  Removals go into it, insertions draw from it, and it can run low. That makes the player's
  interventions a budget with game meaning, and keeps the world itself closed.

Studies can keep "outside" either way (a per-call or per-scenario source switch).

## 16. Voxelize animals live on the world grid (Wrysk, 2026-10-10: "its worth doing a study but lets hold off")

Idea from the FEED-RIG trial's flipbook arm: draw animals from their 3D models and have the
GPU voxelize them every frame on the world's voxel boundaries, so all movement is on the
grid. Held as a study, not started: it needs a skinned-mesh pass, a per-frame voxelizer
that matches the bake's rules (coats, open faces, glyphs), and higher-fidelity models; on
the world grid, walking and turning would also step a whole voxel at a time, as the
flipbook arm did. Shipped instead: the bone rig with turned cubes (B).

## 17. Lanternjaw venom (Wrysk, 2026-10-10: "we might wanna consider giving them venom but lets not add too much just yet cuz like thatd invent a whole new status effect")

Grown lanternjaws fight back with ordinary wounds for now. Venom would add a status effect
(slowed, weakened or paralysed prey, recovery over time). That would give its strikes and its
defence a distinct character, and the brains a new sense to read. Park it until the ecology
balance settles.

## 18. Hardware ray tracing on the desktop (Wrysk, 2026-10-10: "its not exactly the most useful thing i could have you spend tokens on currently but it does intrigue me")

The desktop has an RTX 5090 and a 5080, and Vulkan's ray query is reachable through `ash`.
It would not make the main picture faster: the walk already costs about 2.4 ms a frame at
6 px, because a fixed tilted orthographic camera over a regular grid is the best case for a
grid march, and voxel boxes need custom intersection code that runs on ordinary shader
cores. It could make the secondary light better by letting shadow, reflection, glow and fog
rays see the world and the animals together. Today those are separate approximations: the
animals' sun map casts nothing below about 12° of sun, and fog is not blocked by plants or
animals.
- Costs: desktop only (the Tachyon's mobile GPU almost certainly lacks it), so it would be a
  second lighting path. The acceleration structures need rebuilding as plants grow (per
  chunk) and as animals move (every frame).
- A cheap first study: ray-query sun shadows for the world (chunks meshed to triangles) plus
  the animals' cubes, beside today's sun march, on the 5090, with frame cost.

## 19. Drape cords flow in the wind (Wrysk, 2026-10-10: "flow in the wind should be more pronouned rather than matching the tree but its okay for now; i think thats a later package")

The vaulttree's drape cords (DRAPE-CORD) sway only with their tree. They should stream and
swing in the wind more than the tree does, as loose cords would: their own lag and
overshoot behind the tree's sway, more at the tips.

## 20. Thin animal parts drawn as lines (Wrysk, 2026-10-10: "technically we could do the same thing we just did for drapes for the bellwing's tendril.. but idk how much effort thats worth")

At 125 mm the bellwing's whole tendril is one voxel, and other thin parts (the
littershredder's feelers, the lanternjaw's lure stalks, frond tips, the seedporter's
fingers) own few or none. The drape cords' trick, a 1–2 screen-pixel line, could draw them
in the figure pass: each frame the posed bone points of a thin part become a short
polyline, drawn depth-tested against the walk. That is a new figure-pass primitive (a
renderer package about the size of a feeding rig), worth it once it serves several
species, not for the tendril alone. What the tendril needs from it: reach out and down
from the bell when feeding and wiggle a little, and curl in when the bellwing sleeps (Wrysk,
2026-10-11: "yes"; the other sleep poses shipped in d2b7fa7b, and at 125 mm a rig-only curl
would not show).

## 21. The Blender bake is not reproducible (found 2026-10-10, FEED-ROLLOUT small feeders) — FIXED in code 2026-10-10 (bake-repro f75b48e7: canonical BVH face order and nearest-face ties; two full bakes byte-identical). REBAKED 2026-10-11 (bc7ce1cd, merged 54ea3220, Wrysk's go): one full deterministic rebake; 40 of 68 files changed slightly, exactly the list in `art/gen/runs/bake-repro-2026-10-10/repro-full-asset-diff.txt`. Rebakes now change only what they mean to. **Closed.**

Two plain bakes at the same commit (5f71bea7) gave different models: one littershredder cell
at 125 mm changed material, and the 250 mm ripple-snail came out with 1 cell in one run and
2 in another. Packages since have committed only the files they meant to change. Find the
nondeterminism (set or hash ordering in the voxelizer, a float tie at a cell boundary,
Blender's own evaluation order) before the next full rebake, so a rebake changes only what
it should.


## 22. The pack oracle can't check colour fades (found 2026-10-10, PACK-ORACLE)

With `light.colour_fade_s` on, `pack_oracle` fails on a day state partway through a fade:
a glassfilm floor mark draws the same bytes with slightly different colours. The cause is
not verified. The likely one: the change-only pack keeps its style palette, and the full
pack builds a new one every pack. Swap waits depend on free style slots (`voxel.rs` ~1787),
so the two packs can decide waits differently. The display uses the change-only pack, so the
picture is not wrong, but the oracle can only check the packer with fades off
(`--set 'light.colour_fade_s = 0.0'` passes 1200 ticks). Either the full pack carries the
fade state, or the oracle compares fading cells by their endpoints.

## 23. The shrink lighting's frame cost (CELL-SHRINK, 2026-10-10)

Merged 6a49188a: a changing plant cell's AO crease, shadow and crown edge follow its grow-in
size (`[plants] light_by_size`, default on).
- **Cost.** The `PLANT_LIGHT` specialization keeps a still world free. On a live day,
  though, cells are changing in about 90 % of frames, and the weighted path then costs about
  +0.45 ms of walk at 6 px on the desktop (2.50 → 2.96 ms, logs3/analysis.txt).
- **A per-cell gate didn't help** (branch `cell-shrink2`, 976e78e1, unmerged). It used a spare
  bit on changing cells and dropped the specialization. On vs off then cost the same on a
  live day, but the still world got +0.45 ms slower than main (logs4/). So the cost is
  probably the weighted path's register pressure, not its lookups.
- **Next ideas:** keep the specialization and gate inside it, slim the weighted path's
  registers, or select the weighted pipeline only when changing cells are on screen.

## 24. Seedporter mothers carry their young (Wrysk, 2026-10-12: "we might add carrying later for seedporters. but would require a model yeah so backlog.")

Real primate infants ride on the mother, so they are always in reach of milk. SP-NURSE
(fd1a5c90) passes milk only within 0.5 m. Its 8-seed check (`1011-204110-nurse-groom`) found
the young a median 9–24 m from their mothers, in contact 1–2 % of dependent time.
- SP-FOLLOW (2026-10-12) makes the young walk and climb to her instead.
- Carrying needs a carry pose on the seedporter rig (a model and art: Wrysk's call) and a
  rider-style attachment like the lanternjaw larva's.

## Game version triage (Wrysk, 2026-10-11; reviewed 2026-10-16)

Remaining items from the game-version triage conversation. These are reported bugs,
verification tasks and optional ideas, not new design decisions. The implementation commits listed below, through `8ce4774f`, are merged into main.
The unresolved items remain open here for follow-up.

### Still open

- **Loftstrider disappears at maximum zoom — verify/reproduce.** Wrysk saw a
  loftstrider vanish when zooming all the way in. The viewport-aspect correction in
  `87a8d3bd` and generic zoom checks do not establish that this animal-specific report
  is fixed. Follow the same visible animal through every detail tier and maximum zoom,
  including square and portrait windows; check figure clipping, atlas limits and picking.
  Done when the animal remains visible and selectable while it is inside the view.
- **Lake depression has a dovetail-like cutout at the back in non-wide worlds — bug.**
  Reproduce on non-wide presets and compare the basin outline with wide presets.
  Done when the rear depression joins the surrounding terrain without the reported cutout.
  Related earlier terrain work: [lake and cave handoff](handoffs/lake-cave-2026-10-07.md).
- **Raised ring around the lake's central cutout at higher water levels — bug.**
  Wrysk saw a nearly surface-level brim around the cutout, followed by a drop and a
  gradual rise farther out, in both worlds tried. Reproduce at higher water settings
  across wide and non-wide presets; inspect basin/bank grading rather than assuming a
  water-rendering cause. Done when the unintended ring is gone and the bank slopes join.
- **See into caves behind surface walls — optional feature.** Explore an explicit
  x-ray, cutaway or other cave-view control. Wrysk requested the ability, not a specific
  rendering technique. Done when hidden cave interiors and their occupants can be viewed
  deliberately; the interaction and visual treatment remain to be chosen.
- **World renders during founding — optional feature.** The early preview added in
  `87a8d3bd` shows a picture before exact lighting finishes; that is not a sequence of
  intermediate worlds during founding. Assess the cost of publishing safe snapshots at
  founding milestones. Done when the player can see the world develop during founding,
  if this proves worth implementing.
- **Cold first-preview latency and progress feedback — improved, still open.** The
  original report was progress bars reaching completion followed by another 10–20 s
  before a picture. `87a8d3bd` decoupled the first picture from exact sky lighting;
  `4c828339` reduced the cold path by building fewer preview pipelines and compiling
  pipelines concurrently. Its commit reports roughly 180 s becoming 15–23 s after a
  rebuild, so cold startup still deserves attention. `8ce4774f` fixes the driver's
  concurrent first-compilation crash. Measure cold and warm first-picture/lighting
  timings separately, and keep visible progress truthful until a usable picture arrives.

### Addressed on main

- Startup Continue/Load/New hub and a separate autosave home for each world:
  `87a8d3bd`; save/load/quit and interrupted-replacement follow-ups: `7aa2e9b1`.
- Chrome font dot rendering/aliasing: `471407b8`.
- Zoom/raster aspect continuity, inspect closing on deselection, projected 16:9 presets
  and custom dimensions, and field-guide bottom fade at the scroll end: `87a8d3bd`.
- Optimized water above 128 rows: `d4997b2d`; restoration of the one-word fast path
  for shorter worlds: `ed4cb37d`. The earlier measured short-world overhead predates
  that follow-up and should not be presented as a current measurement.

Reopen an addressed item if the reported behavior persists; the loftstrider case above
remains explicitly unverified.

## 17. Water cycle: rain leads, the Core's spring is a correction (Wrysk, 2026-10-19)

The wide world's spring (the terrarium preset's `reentry_m3_per_s` 0.008, groundwater drawn from the
aquifer and released on the tallest plateau) moves about as much water as all the rain, and floods the
valley floor (art/gen/runs/floor-water-2026-10-19/). Asked whether to shrink it to a trickle (~1/10) so
rain drives the streams, Wrysk: "id lean towards c but only as a correction, not a huge redesign of the
spring/waterfall 1/10th flow feels like a lot to cut. the new large colony maps might want to have more
than one spring and with different or smaller volumes that trickle into a larger river/ lake system. we
can work out the exact flow volumes as tuning later". So: the spring and waterfall stay; their flow comes
down somewhat, by tuning, not now; rain is meant to lead. Lore: the Core pumps it
(design/colony-sim-roadmap-2026-10-19.md §8). Big maps: several springs of different, smaller volumes
feeding a larger river and lake system (the 512²+ generator). Related oddity to check now: the closed
atmosphere sits at 125–135 % humidity for long stretches with only drizzle.

**2026-10-19, same thread — the cloud stage and the Core's dry season (implemented as CORE-SEASON):**
excess humidity becomes a cloud store that rains by its thickness and burns off as the air warms. Wrysk on
the dry season: "core pumps from its reservoir.. ground water always flowing into it. the pump shuts down
during maintenance or it's self repair cycle whatever. stream could maybe trickle but doesn't have to.
will see by testing what works. gonna want to see how long it takes to transition from "wet" to "dry"
world." Dry-season skies read clear (no overcast season); it runs warmer (the Core's cooling is off).

## 25. Drifting-bladder fruit for a future species (Wrysk, 2026-10-22: "4 sounds cool but maybe save stuff like that for future species to be added later")
From the BLOOMCROWN-FRUIT pitch (`design/7_Research/bloomcrown-fruit-2026-10-22/pitch.md`, take 4). An inflated
fruit tugs loose, drifts a few metres and sows itself where it lands. Not for the bloomcrown, which takes the
"swelling heart" (take 1). Keep it for a new plant species.

## 26. Order rewards: an economy behind colony orders (Wrysk, 2026-10-22: "keep B in the backlog because i think its definitely worth building an economy for later")
From the orders thread (`design/colony-orders-brainstorm-2026-10-22.md`). Orders start with priority dots: more dots
and colonists accept more risk and hunger to do the job. Later, the AI can back an order with a real reward (an
extra ration, a rest day, first pick of the meat), so an urgent order costs stock. This needs an economy behind it.

## 27. Open items carried from closed session ledgers (2026-12-07)
Five session ledgers untouched since October were deleted on 2026-12-07. Everything else in them was shipped,
recorded in `design/archive/direction-2026-12-08.md` or a design doc, or superseded. These were recorded nowhere else:
- **Colony temperament** (larva colony): Wrysk's call, not yet asked (ledger, about 2026-10-19). The code uses
  an inert temperament table.
- **Colony visibility**: Wrysk, 2026-10-20: "i actually like all of those ideas combined"; nest: "try A" (a resin
  bead cluster); render: "lower priority … finish all the renderer rewriting before working on this, especially
  cuz the particle effects". Not built. Handoff: `design/handoffs/colony-visibility-2026-10-20.md`.
- **Vine wet-cliff mechanism** (Wrysk, "after colony Q4"): rock faces dry by evaporation and/or new vine faces
  need a wet wall. Open in `design/groundcover-field-plan-2026-10-18.md` ("Open for Wrysk").
- **Agent questions never put to Wrysk:** a night-woken seedporter finishes its meal before sleeping; the small
  feeders' front dip (a look question); the "ripe" accent following nut fullness (built as "keep").

## Ideas from Wrysk's direction log (not decided)

Ideas Wrysk has named for later. Each keeps the strength Wrysk gave it; where one has a plan, it says so.

### Ambient mode and the camera
- **Ambient mode is to be rethought, later.** It has no game loop today: fine for art, but a colony is good for
  art too. A vague idea, not fleshed out: managing the asteroid remotely and setting up a camp as the ship's AI
  and its drones. Something for when the work is in game design rather than engine design.
- **An automatic ambient camera of drone sweeps** for torus worlds, later (`design/wrap-both-ways-plan-2026-10-23.md`),
  and a **VR ambient version** (an idea).
- **First-person "drone" views**, eventually (a leaning). In those views the sun should be drawn and animated.

### The colonists
- **Colonists as a sentient Earth species**, not people: one that took over after humans wiped themselves out,
  maybe even colonists that are aquatic only. Wrysk likes this direction but has not settled on it. Concept
  rounds: `art/gen/runs/colonist-species-2026-10-23/`. The demo uses human colonists for now, and the furry
  ones might join later as additional body types: `design/colony.md`, "Colonists", "Human colonists, for now".
  Beyond the demo, do not assume human colonists until Wrysk picks.
- **Colonist party mode**, for much later: one colonist DJs a party with LED lights (the lighting animated
  too), music and dancing. Animals on friendly terms with the colonists join in, "basically the higher
  sentient, social animals": loftstriders wander over and bump and sway to the music, seedporters, maybe even
  Veilhounds. The animals' feeling toward the colony grew out of this idea: `design/colony.md`, "The game".
- **Eco stats as something the colonists make**: something that might even be an item colonists build some day, or, more realistic and
  cooler to Wrysk, sensors they place in the wild that collect the stats.

### The Map Editor
- Games of this genre usually have a map editor. Wrysk does not want to design every world by hand, maybe edit
  some, so generated terrain stays primary. Plan: `design/map-editor-plan-2026-10-24.md`. Calls so far: its own
  mode on the main screen; terrain, then water, then populate, with save and load; founding checks both live
  and async; live water by brush; layout option D (`design/ui/map-editor/`).

### The world
- **Spherical worlds**, maybe: zoomed far enough out, the world warps back into a spherical surface. Not a big
  priority. Maybe the curve, when it comes, is spherical worlds, as part B of the wrap-both-ways
  plan (`design/wrap-both-ways-plan-2026-10-23.md`); distance haze came first. The horizon's curve today:
  `design/weather-and-year.md`, "The horizon and how far the world is drawn".
- **Fossil fuels and CO2**, just a thought: underground fossil fuels the colony could reach, at the cost of
  raising the CO2 level. Wrysk is not sure so small an atmosphere would be stable.

### Drawing
- **Constant-screen-voxel LOD** (an idea): do it for everything, so voxels stay roughly the same size on screen
  at any zoom. Trial videos: `art/gen/runs/fine-voxel-2026-10-23/`.

### Where engine settings live (for later eyes)
- A save stores its whole config, so a changed default does not reach a save on its own. Open for later: which
  settings are the engine's (the build's, not saved) and which are the world's (saved). Games go either way:
  Wrysk imagines a Timberborn save does not change water physics, while a Dwarf Fortress save holds many world
  parameters. Wrysk's call that existing saves take new defaults is in `design/saves-and-app.md`, "Saving and
  loading", "Settings take new defaults".

### The Veilhound
- Pack territory fights when Veilhounds are too many, later: `design/veilhound.md`, "Ideas"; its meeting rules
  already carry much of it.
