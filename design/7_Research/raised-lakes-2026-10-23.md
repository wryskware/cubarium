---
design_status: exploration
last_reviewed: 2026-10-23
decision_refs: []
---

# Raised lakes: what holds a lake above the water table

RAISED-LAKES (Wrysk, 2026-10-23, on whether raised lakes should be their own water package: "yah go
with A"). Three of the six terrain looks need lakes at different heights: the valley chain, the caldera
spilling out over its rim, and the plateau tarns
(`design/7_Research/terrain-creative-opus-2026-10-23.md` §4–5). That doc said, without checking:
"Today `hydrate` fills to one datum … Keeping perched lakes alive needs a sealed rock bowl … finite
storage, and spill-to-spill routing in the live sim." This note checks that claim on small fixture
worlds and records the minimal pieces built.

## How it was measured

`crates/cubarium-voxel-sim/examples/raised_lakes_probe.rs` builds a ring 24 m round, 4 m deep and 8 m
tall at 0.125 m cells, under the terrarium's own climate and water recipe (`config/desktop/terrarium.toml`:
R0 3.5e-5 m/s, evaporation 1e-5 m/s at RH 0.6, closed cycle). Low ground sits at 1 m under a table at
1.25 m, and above it are these cases:

- **rock**: a 1 m bowl (6 × 2.5 m) in a 5 m rock plateau.
- **soil**: the same bowl, with the plateau's and the floor's top three rows soil over rock.
- **chain**: an upper bowl (floor 5 m, spill 5.875 m) whose notch drops over a terrace edge into a
  lower bowl (floor 3 m, spill 3.875 m), whose notch drops to the low ground.
- **spring**: the chain with the world's spring (the Core's pump, 0.2 L/s) in the upper bowl.

Each case is founded two ways. `share` is `hydrate` as it stands, where a perched bowl takes a
catchment share of the inventory, as on the strip and terrarium paths. `dry` plugs the bowls during
`hydrate`, which is what the planned maps' secondary bowls get: they start dry. Each is then run under
both pre-rolls and for `minutes=` of live water. The variants are `noevap` (no evaporation) and `lined`
(the floor row is bedrock).

The numbers below come from 2–8 minute local runs. The 30-minute runs of the full matrix are in
`runs/raised-lakes-2026-10-23/probe/` (one CSV per slot).

## What works today

- **A bowl holds what stands below its spill, and the water stays put.** `hydrate`'s share
  filled the 1 m rock bowl (15.0 m³) and the chain's two bowls (8.44 and 9.38 m³) to their spills
  on this small world, where the inventory is large against the basins. The pipes keep a
  full bowl level.
- **Spill-to-spill routing runs with no new code.** Water that tops a bowl leaves over its lowest
  lip: with the `fed` upper lake, the water over its spill rose by 0.0055 m³ a minute (its feed less
  its evaporation) over its rows and notch. It starts down the notch once it stands a film's
  retention (`film_retention_rock_m`, 2 mm) over the lip. Whether it reaches the lower bowl
  within 30 minutes is in the 30-minute CSVs (`over_m3`, and the lower bowl's `water_m3`).
- **The direct pour's stream course already walks through perched basins.** It fills each one on the
  spring's course to its spill and leaves over the spill
  (`poured.rs`, `stream_course` / `prime_stream`). But it pays only what the spring can supply. The
  Core's reservoir is founded empty, so on `spring` + `dry` the upper bowl got 0.31 of 8.44 m³ and
  the lower 0.28 of 9.38.
- **The flood map already expects every sky-fed perched basin to be full** (its spill plus
  `flood_margin_m`), so placement keeps founders out of a raised lake's water whether or not it
  is full.

## What does not

| Gap | Measured |
|---|---|
| **Founding fill on the planned path.** Secondary bowls start dry and get only the opening shower's catch (about 3 mm over their catchment). | `chain` + `dry`, direct: upper 0.13 / 8.44 m³, lower 0.09 / 9.38 m³ after the pour. |
| **Founding fill on the share path depends on the inventory.** On a 512² world with many basins the share is thin. | Not a fixture number; `hydrate.rs` `fill_basins` shares by catchment. |
| **Seepage through the bed.** Rock passes 5 µm/s (1.8 cm/h) once its crevices fill. Soil over rock first soaks up its pores, then drains at rock's rate. | rock bowl: −0.0045 m³/min of 15 m³ with no rain or evaporation (1.8 cm/h). soil bowl: the direct pour moved 0.68 m³ of its 14.37 into the floor's soil before the run began. |
| **Evaporation**, about 3.5 cm/h at RH 0.6, is the larger loss. Only a feed answers it. | rock bowl total −0.013 m³/min (5.2 cm/h: 3.4 evaporation + 1.8 seepage). That is 2.6 % in 30 minutes, and dry within about a day without rain. |
| **No feed but rain and the one spring.** A tarn or caldera lake off the spring's course has only its catchment's rain. | `chain` + `share`: upper −0.0097 and lower −0.011 m³/min, with no rain in the window. |

So persistence over **30 minutes** is not in doubt: a full bowl loses 1–3 % of its water. Persistence
over the world's life, about 2 days, needs a feed that beats evaporation. On soil it also needs a bed
that does not drain.

## What was built (`crates/cubarium-voxel/src/raised.rs`)

- **The declaration.** `[[world.raised_lakes]]` in the config, or `World::declare_raised_lake`. It
  takes a void cell `at` inside the bowl, `level_y` (the water stands in the rows below it, cut to
  the bowl's spill), `sealed`, and `feed_m3_per_s`. It lives in the config's named-field document,
  skipped when empty, so no world without one changes a byte, and no state schema bump is needed.
- **The extent.** The lake is the void joined to the floor that `at` falls to. It grows a row at a
  time until it reaches `level_y`, or reaches ground lower than its floor (the spill). The extent is
  derived and never stored. A dig that cuts the rim lowers the lake to the cut.
- **Founding full.** `hydrate` fills every declared lake to its level out of the inventory,
  straight after the principal lake and before the table and the pore. This works under both
  pre-rolls and on every generator path (`Hydrated::raised_m3`). Its basin takes no share. With
  that fill, the `fed` and `declared` cases found both bowls full (8.44 and 9.38 m³), where the
  planned path's `dry` left them at 0.13 and 0.09.
- **The sealed bed.** Free water standing in a sealed lake's cells is never offered to the ground
  under it. This is infiltration's one new test, through a per-column row range cached by terrain
  version; a world with no sealed lake has no rows. The direct pour does not seep a sealed lake into
  its floor's soil. On `soil-declared` the bowl kept its 15.0 m³ through the pour, and lost 0.0088
  m³/min live: its evaporation, against 0.0135 unsealed.
- **The feed.** It is drawn from the aquifer above the stream's floor (`reentry_floor_head_m`), as
  the head-driven spring is, and delivered over the lake's pool each substep. It is an internal
  transfer, so the books close as before. What tops the lake runs out over its lip by the pipes:
  down to the lakes below and the principal lake, and back to the aquifer through its floor.

No knob or rule changed for any world that declares nothing. Three registry rows are new and
optional: `world.raised_lakes.*.at.*`, `level_y`, `feed_m3_per_s`.

## For the terrain generators (the interface)

After installing terrain, and before `hydrate` (inside a `generate::landform` arm or a
`terrain_plan::finish::install`-like step), call
`world.declare_raised_lake(RaisedLake { at: [x, y, z], level_y, sealed, feed_m3_per_s })?` once per
perched lake:

- `at`: any void cell over the lake's floor.
- `level_y`: the lip row plus one, or the world's height to fill to the spill.
- `sealed`: true for a lake that must last.
- `feed_m3_per_s`: 0 for a lake the lake above it or its rain feeds. Give the top of a chain, a
  caldera or a tarn a positive feed, enough to beat its open-water evaporation:
  `area_m² × evaporation_m_per_s`. A 10 m² tarn at 1e-5 m/s needs more than 1e-4 m³/s.

The call returns the extent: cells, floor, level, spill. A generator that places the world's spring
in the top lake gets the same feed from the Core's pump.

## Left open

- The direct pour does not prime a feed's course to the next lake down, as it primes the spring's.
  The connecting creek is dry at founding and runs within minutes live. Priming it would reuse
  `stream_course` from the lake's lip.
- A breached lake's seal follows its new spill. It is never dropped or kept "as founded".
- `at` is not rescaled by the registry's voxel rescale. Generators write it after rescaling, so this
  only matters for a hand-written TOML at another voxel size.
