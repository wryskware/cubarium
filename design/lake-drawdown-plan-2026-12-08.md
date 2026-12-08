---
design_status: proposal
last_reviewed: 2026-12-08
decision_refs: []
---

# Plan: the lake falls in the dry season and comes back

A proposal. Only the lines marked "Wrysk" are their direction; everything else is the planning thread's
suggestion. Brief: `design/handoffs/lake-drawdown-planning-brief-2026-12-08.md`. A competing plan from Astra
agrees on most of it; the differences are in the last section.

## What it plainly is

The Core stops its pump for the dry season. The stream and the fall run dry, and the lake's waterline drops
over the season, leaving a ring of bare bed round a smaller, still lake that everything alive comes down to.
When the Core restarts, the water rises back through the lake's floor.

## What exists today (512 map, checked in the code)

- The Core already takes groundwater into its reservoir in the dry season and gives it back afterwards
  (`Config::core`, `core_pump` in `crates/cubarium-voxel/src/water.rs`). It is tiny: 2 L/s in, a 21.6 m3
  reservoir, and it may not draw the table more than about 0.4 m under the lake's level.
- The lake is joined to the water table through its whole floor (`lake_drain`), so it follows the table. The
  link passes 0.1 m3/s per metre of difference: enough for today's centimetre, too weak for a fast fall.
- The table is one level for the whole map. Half a metre of it is about 1,100 m3 (ground and lake together), a
  metre about 2,000. The first dry season is 1,800 seconds long.
- The lake bed is 0.4 m deep at the shore and about 2.2 m at its deepest.
- Siphonreed needs 0.1 to 0.5 m of standing water on or beside it; without it the stand lives on its reserve
  and then dies back. It spreads by runners, and by seed carried on water that lasts about 50 game days.
  Glassfilm lives under 0.01 to 3.5 m of water, dies where its site dries, and spreads back from wet
  neighbours.

## The plan

1. **The water goes into the Core and comes back underground.** In the dry season the Core takes groundwater
   at a steady rate into a reservoir big enough for the deepest fall. Afterwards it returns the water to the
   ground at a steady rate, so the lake rises through its floor with no flood down the fall; the spring
   restarts at its ordinary size. Nothing leaves the world.
2. **The fall grows with the season.** At a steady rate a longer dry season falls further by itself, down to
   a low-water floor. Suggested: about 0.2 m a game day, so 0.5 m in the first dry season and the floor,
   near 1 m, by the fifth or sixth. Both numbers are settings.
3. **The return is a fixed speed** (suggested: about two game days for the first season's half metre). Late in
   the game a three-day wet season cannot return a six-day fall, so the high-water line starts to creep down
   by itself. Wrysk 2026-12-08: full return early, less later, until the Core is repaired. With only a fixed
   speed the creep stops about a quarter metre down; a fall that keeps worsening needs the Core's own decline,
   which belongs with the Core's story.
4. **Water changes needed:** a low-water floor for the Core's seasonal draw, separate from the stream's; the
   intake rate and reservoir sized for the fall; a return path from the reservoir to the ground; a stronger
   floor link so the lake stays within a voxel of the table; the tarn's feed paused in the dry season so the
   fall stops. All are settings or small changes to code that exists. No save-format change is expected, to
   be checked; World 6 kept must keep loading.
5. **The shore is left to regrow, and measured.** Reeds on the exposed shelf die back; the stands still in
   water, runners and banked seed bring them back. Film returns from the wet middle. Land seedlings may take
   the mud and drown when the water returns. Run two full cycles on the game's settings and count reeds, film
   and snails before adding anything. If the reeds do not come back, the next step is a dormant rootstock
   that lives through the dry spell; only after that, any new rule.

## Consequences

- **The whole lowland feels it, not just the shore.** A quarter of the land has the table within a metre of
  its surface, and plants there root into it. In a dry season they lose that water and their soil drains.
  This is probably the dry season biting as wanted, but it is the largest unmeasured effect.
- **Every pond that is the table showing dries**, and the lake's shallow arms go first. Whether a metre
  leaves one lake or cut-off pools is what the outline picture shows
  (`/build/scratch/LAKE-OUTLINES/out/outlines.png`, being made).
- **Animals.** Everything drinks at a shrinking bank, which is the gate Wrysk chose ("everything comes to the
  water"). The thirst balance pass should carry on now and repeat its seasonal check once the shore moves.
- **Colonists.** The walk to water lengthens through the season. Building on the exposed bed needs the
  high-water line shown at placement. A well must reach below the low table, so this raises the value of the
  parked ground and wells plan without needing it.
- **Speed.** While the lake falls and rises, about 50,000 lake columns are awake instead of asleep. Measure
  tick time against the same world at rest before settling the rates; the 3x target leaves 16.7 ms a tick.
- **Maps.** New maps could have a deeper middle or a channel joining the hollows so a late lake stays one
  body. A look call, for new worlds only.

## Stages, and what Wrysk would see

1. The outline picture: the lake at 0.3, 0.6 and 1.0 m lower. Choose the depth from it.
2. One dry season and return on a copy of World 6 kept, water only: the fall stops, the bank widens, the
   lake comes back. Tick times and the water totals come with it.
3. Two cycles with plants and animals on the game's settings: what the shore looks like when it returns.
4. Colonists on the moving bank: drinking, hauling, the high-water line when building.
5. Later, each its own piece: standing water going bad; wells and the porous ground layer.

## Choices still open (Wrysk's)

- How fast the lake returns (asked).
- How far the first dry season falls, and the low-water floor (after the picture).
- What a returned shore looks like: gaps and young reeds, or the same stands back in place.
- Whether the falling lake is in the first demo or after it.
- Standing water going bad as a second gate.
- A deeper lake middle on new maps.

## Where Astra's plan differs

Its report: `/home/wrysk/.cache/codex-lane/cx-mxf9d6qlxcpw/last.md` (local, may be cleared).

- **Return speed.** Astra spreads the return over the whole wet season. This plan refills in about two game
  days, so the shore has a long steady high water to regrow in.
- **Demo.** Astra includes the retreat in the first demo once colonists can reach the moving bank. This plan
  leans after the demo.
- **Depth.** Astra suggests half a metre first and a metre only for a failing Core; this plan takes the same
  shape and leaves the numbers to the picture.
- Taken from Astra: pausing the tarn's feed, sizing the floor link from the wet area at low water, and
  testing a save made in mid-drought through reload and recovery.
