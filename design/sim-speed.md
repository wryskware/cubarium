---
design_status: leaning
last_reviewed: 2026-12-08
decision_refs: []
---

# Sim speed

Wrysk's direction for how fast the world steps, what may change to make it faster, and running the world at 3x,
moved from `design/archive/direction-2026-12-08.md`; a leaning, like the rest of this page. Nothing here is decided by the ledger.

How the water itself is stepped lives in `design/water.md` ("Current voxel implementation", "How the water is
stepped"); this page holds only what the water does for the tick budget. Frame-rate targets for the picture are
in `design/renderer-look.md`. The open work is in `design/tasks/performance.md`.

## The speed target and the budget

- **The world ticks 20 times a second, and stays at 20.** Asked whether to drop to 10 Hz if the relaxed clocks
  fall short, Wrysk chose to stay at 20 Hz. A tick therefore has 50 ms at 1x, 25 ms at 2x and 16.7 ms at 3x.
- **An order of magnitude is the scale of the need**: "we need like an order of magnitude simulation
  improvement". Not only code improvements: finding ways to cut fidelity, grouping things, or being able to
  massively parallelize. The world-wide update every rain caused was a concern of Wrysk's (see "Rain" below).
  The order agreed: animals reading shared maps, a slow clock for slow systems, then tiles that use every core,
  or the water on the GPU, which might have a big payout even in game. The options: `design/7_Research/sim-order-of-magnitude-2026-10-31.md`; the first cost
  lookup: `design/7_Research/sim-cost-2026-10-27.md`.
- **Three changes were approved to bring the 512² world cleanly within 20 Hz** (`SIM-SCOPE` §5): the half-size plant slices,
  the re-phased water map and cue fields, and the wider still-water tolerance, all under "Plant and water
  stepping" below.
- **Running the world at 3x** (a leaning; 2x and 3x speeds are planned: `design/ecology-balance.md`, "Clocks and
  pace").
  Wrysk expects that 3x needs cutting things from the simulation, since the low-hanging optimisations are
  probably gone, though more optimisation is welcome if it exists. The kinds of change asked for: less to compute
  each tick, fewer ticks, or decoupling more systems from the global world tick as was done with the plants and
  the water, so that movement stays fluid while other systems keep more relaxed timing. What may be cut is not
  chosen as a whole; the calls made so far are on this page. The study:
  `design/7_Research/sim-3x-structural-2026-12-02.md`; a second opinion:
  `design/7_Research/sim-3x-speed-second-opinion-2026-12-03.md`; measurements from early November:
  `design/handoffs/colony-sim-perf-findings-2026-12-08.md`.
- **Headroom on other CPUs** may be wanted for the 3x settings, beyond what fits on the desktop.

## What may change for speed

- **The camera decides drawing only.** Ecology runs the same watched or not, and there is no coarser simulation
  off camera, even for animals far from the camera and the colony on large worlds: "coarser sim off camera is not
  what this sim is about".
- **A coarser sim voxel** is an idea, not chosen: a coarser sim voxel with the finer details made more
  cosmetic, or some level-of-detail system; water kept at local detail where it is at the surface or flowing,
  maybe reduced to larger block-level calculations elsewhere; minerals and roots coarser. The cheap steps that
  keep the same ecology came first, with a design note on a coarser voxel in parallel, to decide on with their
  numbers: `design/7_Research/sim-voxel-2026-10-27.md`.
- **Slow clocks for slow systems.** Soil water once a second has Wrysk's yes. So do four more, which the
  study expects to show nothing on screen: lake seepage once a second, animal upkeep (hunger, healing, births,
  deaths) once a second, smell fields every 2 s, and a single dig no longer rebuilding whole-world tables.
- **Animals read shared maps** instead of each searching for itself.
- **Bellwings keep deciding every tick** (0.05 s), not at the walkers' slower rate; keep an eye on them in future
  profile runs, especially if there is a bellwing swarm.
- **Calm animals deciding less often** is not agreed. Wrysk's worry is that a calm animal then has blunted
  reaction time. Two ideas, neither chosen: put animals on alert before they sense any threat, using basic
  collision boxes or radii (Wrysk suspects it costs more than it is worth), or split decision lanes into
  different sub-clocks. Staggering animal decision ticks by ID was not approved either. The branches that tried
  spreading and cheapening decisions are parked: `design/parked-sim3x-branches-2026-12-08.md`.
- **Sight through plants and litter** stays (a leaning): foliage blocking sight matters most for hunting
  colonists, where players would notice if it were poor or missing. The sight map is refreshed every 1 to 2 s,
  and its updates should come from the systems that change things (the plant and litter updates push their
  changes) rather than from a separate loop that rescans. Litter blocks sight only in whole voxels, pushed by
  the litter system when a face crosses a voxel step; litter stacked even a voxel high should be shown, or there
  is no way to see that it blocks. Thinking aloud, not a design: a minimum grain for sight, below which a change
  causes no update, which could be one voxel, or a sub-voxel share of visibility with being seen decided by
  chance over the voxels in the line of sight.
- **Small critters as pods** (an idea, not decided): individuals stay for now. If it is ever built, the leaning
  is pods that form only when a population grows large, stay fluid, lose members one at a time like individuals
  (a caught bellwing disappears as one), and thin the drawn swarm when zoomed out. Wrysk sees it as a bigger lift
  than either proposal, but as seeming the right way to do it, a hybrid of both. Pods for the bellwing are not needed for now:
  `design/fauna.md`, "No pods for bellwings, for now". What many bellwings cost a tick:
  `design/handoffs/bellwing-boom-profile-2026-12-07.md`.
- **Speed changes found new worlds.** The clock and carpet changes need a new world; the game carries no
  in-game loader for stale world versions (pointer below).

## Plant and water stepping

- **The plant step is spread over its ticks.** The 2 s plant step runs as slices, one every tick (40 half-size
  slices per 2 s, the same 2 s period), and the updates that depend on it run incrementally with the plant
  updates, "rather than having sections of the world that are out of sync with eachother". Slices are random
  tiles, laid out for memory; plants are stored in sized blocks, the block size from a spike (predicted from the
  L2 and L3 caches).
- **The plant clock follows the play speed.** A slower plant clock is agreed in principle, mild at 1x, and it
  may ramp up at faster speeds, with the rates set from measurement. At 1x the plant clock is 40 ticks, at 2x 80 and at 3x
  120, so a plant is refreshed every 2 real seconds at every speed. Wrysk set 2x to 80 on 2026-12-13 (it was
  40): in the app on the 5090 the plants were 20 of the step's 31 ms at 2x, which reached 28.6 ticks/s of 40. The cost Wrysk names, that the
  world's outcome then depends on the speed the player chose, is accepted as probably a fair tradeoff.
- **Plant neighbour lookups**: a per-column index (about 1 to 2 MB) with stable plant ids, so that adding or
  removing a plant needs no rebuild, is worth trying, on the slow phases first, in place of per-plant neighbour
  lists (plants hardly move, but the lists would cost about 100 MB).
- **Sorting animals into blocks is probably not worth it**, since they move; but each block should
  probably keep who is in it, by ID, as Minecraft does.
- **Grass and moss are a simulated carpet**, not stands: the conversion has Wrysk's go, and grass and moss
  should probably work more like the latticevine. The carpet stays a simulation container, not only a drawing
  model. Other cover-like organisms (glowcaps, reeds, algae) are candidates, not decided; vines are rather like
  cover but do their own thing. The new grass and moss look that goes with this lane: `design/flora.md`, "Ground
  cover looks".
- **The water steps on the GPU** to fit the budget: the full substep loop, with the CPU water kept as the
  fallback. An AMD compile check is a data point, not a gate: "if it doesnt work i dont necessarily want to stop
  the effort"; older hardware might need support later. CUDA first was acceptable to Wrysk, as was GPU code written in Rust;
  the build went portable, with the AMD check.
- **Rain.** Making rain soak in where the soil can take it, so only runoff moves, was to be dropped if rain
  cost within about 10 % of dry weather. With the water on the GPU, steady rain measured about 5 % over dry, so
  it is dropped (`runs/rain-gpu-2026-11-05/job/run/report.txt`).
- **The animals' water map and four cue fields** are re-phased across ticks, with the same rules and period.
- **Still water sleeps at a wider tolerance**: 0.05 mm, up from 0.0125 mm (`still_head_cells` 4e-4), checked
  against a slow drain.

## Pointers to direction that lives elsewhere

- The camera deciding drawing only, optimisations for things that are not visible, and bigger sim voxels with
  organism graphics at today's resolution: `design/world-and-terrain.md`, "Scale".
- Full sim speed (20 ticks a second) is required for play: `design/renderer-look.md`, "Frame rate and target
  cards".
- No in-game loaders for stale world versions: `design/saves-and-app.md`, "No loaders for stale worlds".
