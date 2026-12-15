---
design_status: leaning
last_reviewed: 2026-09-12
decision_refs: []
---

# Water: rain, flow, pools

## Current voxel implementation (2026-10-31)

The voxel world uses `crates/cubarium-voxel/src/water.rs` and the rules in
`crates/cubarium-rules/src/water/`. Its ticks are 0.05 s (20 Hz), with four hydraulic
substeps by default: rain, evaporation, then infiltration → fall → exchange
per substep, followed by drainage → water table → spring → outlet. The default
`cubarium-voxel-sim` schedule overlaps this water leg with biology reading the
previous water state; plant withdrawals settle after both legs.

- **Films hold still horizontally.** WATER-FILM (`36f35ea9`) retains 2 mm over
  rock/bedrock and 4 mm over soil by default; only excess water spreads. Films
  still fall, infiltrate, evaporate and supply plant drinks. The separate
  `MIN_SPREAD_DEPTH_M = 1.25e-7 m` cutoff now governs water over void or water
  that is not full, rather than films resting on a floor.
  - Direction (thin water): water thinner than its retention depth does not
    spread, and none of it is deleted. The retention depth is at least 1 mm:
    "like surface tension would never allow this. 1mm might even be too slim".
    Thin water fades in by depth when drawn. Creeks are sized for the stream,
    plus an overflow branch, and Wrysk reviews their look.
- **Virtual pipes are enabled by default.** They move supported sky-open water
  between columns; covered passages retain the local exchange. `film_hold_m`
  defaults to 0.5 mm above retention, pinning a draining film's pipe face.
  - Direction: virtual pipes are the chosen flow model. Surface physics has some
    value, but it is not simulated (no waves); shader effects that make lakes
    look less like mirrors would be fine. Caves keep the confined rule (the local
    exchange above). The review behind the choice:
    `design/7_Research/astra-water-flow-review-2026-10-20.md`.
- **Sleeping water is enabled by default** (`1482711f`): fall and exchange skip
  resting columns until they wake. `free_flow_deadband` defaults to `1e-4` cells
  of head with sleep either on or off; at 0.125 m voxels this is 12.5 µm.
  - Direction: sleeping water ships on, by Wrysk's choice, without waiting for a
    test at scale.
- **Budget and weather depend on configuration.** Closed-budget worlds recycle
  water through atmosphere, cloud, aquifer and Core stores; open-budget worlds
  book rain and losses externally. Voxel weather uses its own day, climate and
  rain-event model, rather than the flat-world moisture blobs below. Wrysk's
  direction for the cycle is under "The water cycle" below.

Source defaults are in `crates/cubarium-voxel/src/config.rs`; schedule order is
in `crates/cubarium-voxel-sim/src/lib.rs`. The dated
[pipes record](water-pipes-2026-10-20.md) describes that implementation in detail.

## The water cycle

Wrysk's direction, moved from `design/archive/direction-2026-12-08.md`; a leaning, like the rest of
this page.

- **Drained soil should still hold water.**
- **Closed cycle.** Evaporation and transpiration feed a lumped atmosphere,
  showers draw from it, and visible clouds sit on top. A drought lock is a
  feature: in the game, tech restores the reserves; for the ambient piece, a
  world that is not viable is rejected, or water is added by hand.
- **The terrarium's spring.** The terrarium world has a breathing lake. Its
  spring draws from the aquifer, never from the atmosphere, because that would
  affect the weather; it rises on high plateaus, so its water runs long courses.
- **Rain leads, the spring corrects** (a leaning). Rain is meant to drive the
  streams. The spring and its waterfall stay; their flow comes down somewhat,
  as a correction, not a redesign: cutting it to a tenth feels like a lot to
  cut. The exact volumes are later tuning. The large colony maps may want more
  than one spring, with different or smaller volumes that trickle into a larger
  river and lake system. Background: `design/backlog.md` §17.
- **The cloud store.** Clouds rain by their thickness and burn off as the air
  warms. Transpiration falls as the air saturates.
- **The dry season** is an option, which a world can have on or off. In it the
  pump shuts down for maintenance (maybe leaving a trickle), the air runs warmer
  and the skies are clear: an overcast dry season "will feel weird". Open:
  whether showers come in the middle to late dry season.
- **Dry air, the Core takes the excess** (Wrysk 2026-12-11, card 20261211-rv2zb,
  given cautiously as a likely hybrid): the dry season's sun dries exposed
  upland soil, and in a closed cycle that water rained straight back from
  clouds. "Dry" should mean desert air, about 20 % humidity, not haze that only
  slows the drying; the Core draws what would push the air above that into its
  reservoir, so the land keeps parching however long the season runs. When the
  dry season ends the Core breathes it back into the sky, so the wet season
  opens with rain or storms (Wrysk 2026-12-14, card 20261214-s5d48). It gives
  back only what it holds over the spring's working store, so the spring keeps
  running; what it cannot give then (an old save's earlier draws) comes back at
  a later season's end.
- **The lake's return** (Wrysk 2026-12-08, a direction): after the early dry
  seasons the lake rises all the way back to its old shore; later, as dry
  seasons lengthen and wet ones shorten, it comes back a little less each
  cycle, so the high-water line creeps down until the Core is repaired. The
  rise back takes about two game days ("probably A") and "should be driven i
  guess by stream flow"; ideally the rate the lake drains at is left alone in
  both seasons, "but thats not a hard rule if it makes the numbers work out
  better". The first dry season's fall is about 0.6 m (chosen from the outline
  picture, `design/lake-drawdown-outlines-2026-12-08.png`: the lake at 58 % of
  its area, every reed left on mud); longer dry seasons fall further, toward
  about a metre. The plan, a proposal:
  `design/lake-drawdown-plan-2026-12-08.md`.

Pointers to direction that lives elsewhere:

- The Core, whose pump is the spring: `design/game-pillars.md`, "The setting".
- How the dry season arrives (not announced; rain thins into it, so the start
  need not be a switch): `design/weather-and-year.md`, "The dry season's arrival".
- Clouds as stored volumes in a sky layer: `design/weather-and-year.md`, "Clouds".

## How the water is stepped

Wrysk's direction, moved from `design/archive/direction-2026-12-08.md`; a leaning, like the rest of
this page.

- **Fidelity per mode.** Display runs step the water every tick rather than
  slow its flow. Study runs use the full water too. Fast-forward runs
  the water coarser.
- **The GPU steps the water by default** (`[world] water_backend`). If something
  goes wrong with it, the default can be adjusted then. Why the water moved to
  the GPU, with the CPU water kept as its fallback: `design/sim-speed.md`,
  "Plant and water stepping".
- **No native 64-bit integers in the water's GPU kernels.** 64-bit maths is done
  by hand on 32-bit halves, so the water does not rely on any card's or driver's
  64-bit emulation being right.
- **The GPU water need not repeat itself**: "gpu water doesnt need to be
  deterministic as long as its "correct", ie, no clearly incorrect behavior at
  the larger scale." It is held to being right at scale (water conserved, levels
  and flows that look and behave right), not to bit-identical runs. Its tests
  compare it against the physics and the CPU water within a tolerance, never one
  GPU run against another bit for bit. This was said of the GPU water only, not
  of the CPU water or the rest of the sim.

## Legacy flat-world design (September 2026)

The rest of this page describes `cubarium-core`'s surface world, not the voxel
water model or its current defaults.

Wrysk asked for water on the cube: pooling in low places, rain, and flow,
"even if it's just a simulated flow". This note is the design Fable chose. It
is `leaning`, adopted for implementation under Wrysk's task authorization.

Water is not material. It is an open quantity with an audited budget, like
energy: rain adds it, evaporation removes it, and every tick
`Δ water_total = rain_in − evap_out` to rounding. Both sides are logged.

## Quantities

Per cell: water depth `w ≥ 0` (unit `d`, checkpointed with the fields; a
snapshot without it loads dry). Static terrain height per cell
`z = h + basin_gain · n_b(p)`, where `h` is the embedded height (Top = 1,
rim = −1), `n_b` is the habitat patch noise sampled at `p + (0.53, 0.29,
0.71)`, and `basin_gain = 0.15`: hollows deeper than the standing water is
tall, so the flat top and the bottom row of the sides break into separate
pools rather than one moat (0.06 and a depth gain of 0.1 levelled the floor in
the first runs). Surface level `s = z + depth_gain · w` with `depth_gain = 0.4` (0.25 still levelled the floor under a heavy shower).

## Processes (all from pre-step values)

| Process | Rule | Defaults |
| --- | --- | --- |
| Rain | `rain_c = rain_rate · max(0, B_c − rain_threshold)` per second, where `B_c` is the moisture *weather blob sum* at the cell (not the static habitat), so showers are the cores of the moving blobs and sweep the cube on the weather's 20–47 minute periods; static weather gives standing showers | `rain_rate = 0.6 d/s` (1.0 kept the whole soil floor under water), `rain_threshold = 0.35` |
| Flow | for each graph edge `(a, b)` with `s_a > s_b`: `q = flow · dt · (s_a − s_b)` from `a` to `b`, capped at `0.25 · w_a` per edge per substep (four edges, so depth never goes negative), substepped like nutrient diffusion; no flux across the open rim | `flow = 3.0 /s` |
| Evaporation | `evap · max(L_c, evap_floor) · w_c` per second (light-driven: the canopy dries fastest; the floor keeps the dark soil drying slowly so a moat cannot fill without bound) | `evap = 0.008 /s` (0.02 emptied a canopy pond in half a minute), `evap_floor = 0.5` |
| Wet growth | producer growth uses `W_eff = clamp(W + wet_gain · min(w, 1), W_min, 1)` | `wet_gain = 0.5` |
| Drowning | producer growth is multiplied by `max(0, 1 − (w − flood) / flood)` when `w > flood`, so a standing pool is bare water, not lawn | `flood = 1.5 d` |
| Wading | an organism's movement speed is divided by `1 + w` of its cell | none |
| Algae | producer growth sees `L_eff = max(L, algae_light · min(w / algae_depth, 1))`: standing water lights its own mat, so shallow pools on the dark floor grow food (drowning still bares deep water). The pool's light is a modeling choice booked as ordinary `light_in`; it is what gives the skimmer a food of its own | `algae_light = 0.5` (0.35 left the skimmer niche too thin), `algae_depth = 0.3 d` |

On a side face vertically adjacent cells differ by 0.125 in `z`, so a shower
runs down in roughly a second per cell and reads as streams; along the bottom
row and on the top face only `depth_gain · w` differences drive flow, so water
spreads into the hollows and stands. Pools therefore form as a broken line of
puddles along the soil floor and as ponds in the canopy's basins, both fed by
showers and lost slowly to the light.

## Render view and presentation (art mode)

The render view gains `water: Vec<f64>` (depth per cell) and `rain: Vec<f32>`
(this tick's rain rate per cell).

- **Water layer**, drawn after the ground and before motifs and bodies:
  color `mix(#1E9BF2, #42C5F8, min(w, 1))`, coverage `1 − exp(−w / 0.25)`
  source-over the ground, with the same seam-aware bilinear filter the
  producer ramp uses so pools are not cell blocks. A shimmer of ±8 %
  brightness on a 2.5 s cycle, phase from a pixel hash, driven by simulated
  time so a paused world holds still.
- **Rain**: in cells with `rain > 0`, one-pixel streaks of `#B8F0FF` at half
  opacity, count proportional to the rate, falling down the side faces at
  about 20 px/s and appearing as brief sparkles on the top face. Positions
  come from a hash of the tick and streak index; the sub-tick offset comes
  from the frame's interpolation fraction, so streaks move smoothly at 60 fps
  without extrapolating state.
- The M2 disc image is unchanged.

## Deferred

Water as a diet or a habitat for a swimming creature, infiltration into the
soil's stored moisture, freezing or drying cycles, and wave motion.
