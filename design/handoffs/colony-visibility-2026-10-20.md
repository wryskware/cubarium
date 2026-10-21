# Colony visibility: handoff to the renderer lane (2026-10-20)

**Priority: low.** Wrysk (2026-10-20): "pass the render work over but tell it its lower priority.
we wanna finish all the renderer rewriting before working on this, especially cuz the particle
effects." Start this only after the renderer rewrite is done, particle effects included.

## What he picked
The tree-guard colony (`Founder::Colony`, one sessile body per vaulttree or vine; plan
`design/colony-plan-2026-10-18.md`) is undrawn today. Four ideas were offered and he picked all
of them: "i actually like all of those ideas combined".
1. **Nest:** a gall on the trunk at mid-crown that swells with the worker count and glows
   faintly at night. **Look: A, a resin bead cluster** ("try A"): glassy droplets in cyan and
   violet, lit from inside at night.
2. **Worker trails:** a thin stream of specks along bark and vine stems, from the nest to the
   hosts it is hunting. The stream thickens with workers, so its territory shows.
3. **Defence:** a shimmer or swarm puff around a browser's mouth when a bite gets deterred.
4. **Budding:** a small swarm cloud drifting from the mother tree to the new one.

## Looks still open (his calls, one question at a time, before drawing)
- The nest's size range over the worker count, its colours within cyan and violet, and the night
  glow's strength.
- Each of these, for the specks, the puff and the swarm: colour, size, density and speed.
- The LED cube's treatment.
- Show each choice as an MP4 (`animations-as-gifs` memory), today | new.
- **Every effect fades or moves continuously; nothing pops** (memory `animation-never-pops`).
  Glows ease on the frame clock. A nest that appears after a bud grows in, and one whose colony
  dies fades out.

## What the sim gives the renderer
On main since 378d417c (package COLONY-SHOW; tests `colony_show_tests.rs`). The interface is in
`crates/cubarium-voxel-fauna/src/colony.rs` (`grounds`, `Ground`, `Hunted`, `ColonyEvent`).
- **To wire:** the GPU snapshot passes `colony_events: &[]` today
  (`crates/cubarium/src/sink/gpu/snapshot.rs`). Copy the events into it when drawing starts.
- `grounds` costs ~0.45 ms at 150 colonies × 300 hosts, so once per tick at 20 Hz is fine.
- **`colony::grounds(&FaunaView, &FloraView, &VoxelView) -> Vec<Ground>`**: per colony, its id,
  home host, nest site, workers, and its territory. The territory is a list of hosts, each with
  its site and `kills_per_h`. It is a pure read with the same territories the hunt uses (trails
  2, their thickness).
- **`FaunaView::colony_events`**: recent `ColonyEvent`s, oldest first and bounded, never saved.
  - `Deterred { tick, colony, biter, factor }` (puff 3, at the biter's mouth).
  - `Bud { tick, mother, daughter, from, to }` (swarm 4).
  - A presenter keeps the last tick it read.
- **The nest's place:** the colony body's pose, from `colony::anchor_pose`. On a vaulttree that is
  the stand's column centre at mid-crown height; on a vine, its root face.
- **Size:** `colony::workers(config, a)`.

## Where the skips are today (remove or replace them)
- `crates/cubarium/src/voxel/figure.rs` ~1257 (no figure, no glyph).
- `crates/cubarium/src/voxel/animal.rs`:
  - ~1014: no pose state;
  - ~1475: no interim glyph;
  - ~1866: no carcass. Keep this one; a colony leaves no remains.
- Law tests: `crates/cubarium/src/voxel/colony_render_tests.rs` (undrawn as a figure and in the CPU
  grid). They change when the nest is drawn.

## Rates seen (24-h soaks on the wide world, `runs/lab/1019-190345-colony-soak-b1df`, 4 seeds)
- **Colonies:** 14 to 151 per world.
- **Buds:** 32 to 217 per world-day.
- **Deterred bites:** 1 to 784 per world-day, so the puff is rare: at most ~33 an hour on the
  whole wide world, and next to none in some seeds.
