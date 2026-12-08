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
- Measured on a copy of World 6 kept (`design/lake-drawdown-outlines-2026-12-08.png`, geometry only):

  | Fall | Lake area left | Shore moves in (median, most) | Reeds left dry | Film sites left dry |
  | --- | --- | --- | --- | --- |
  | 0.3 m | 85 % | 0.5 m, 7 m | 450 of 2,482 | 31 % |
  | 0.6 m | 58 % | 3.4 m, 12 m | 2,477 of 2,482 | 52 % |
  | 1.0 m | 37 % | 6.5 m, 14 m | all | 69 % |

  The lake stays one body at every level: no cut-off pools worth the name. Every reed stands on the shelf,
  so any fall past about 0.4 m leaves the whole reed bed dry. (20 % of film sites are already outside
  standing water today, by this count.)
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
   a low-water floor. Wrysk 2026-12-08: about 0.6 m in the first dry season. That is about 0.24 m a game
   day, which reaches a floor near 1 m when dry seasons are a little over four days long (the fourth or
   fifth). Both numbers are settings.
3. **The return runs with the stream, at a fixed speed.** Wrysk 2026-12-08: about two game days, driven by
   the stream's flow; full return early, less later, until the Core is repaired. The stream cannot carry the
   water itself: at 1 L/s it raises the lake under a millimetre a game day, and half a metre in two days
   would take a river of several hundred litres a second down the fall. So the Core returns the bulk
   underground only while its pump runs, in step with the stream, and the restarting stream (swollen for the
   first days, as far as its channel carries without flooding) is what the player sees drive it. Late in the
   game a three-day wet season cannot return a six-day fall, so the high-water line starts to creep down by
   itself. With only a fixed speed the creep stops about a quarter metre down; a fall that keeps worsening
   needs the Core's own decline, which belongs with the Core's story.
4. **Water changes needed:** a low-water floor for the Core's seasonal draw, separate from the stream's; the
   intake rate and reservoir sized for the fall; a return path from the reservoir to the ground; a floor
   link some 20 to 30 times stronger so the lake stays within a voxel of the table (Wrysk would rather leave
   the lake's drain rate alone, and allows changing it if the numbers need it: they do, since today's link
   takes about a game week to bring the lake level with the table; nothing changes on screen in the wet
   season); the tarn's feed paused in the dry season so the
   fall stops. All are settings or small changes to code that exists. No save-format change is expected, to
   be checked; World 6 kept must keep loading.
5. **The shore: the reed gets a rootstock.** Wrysk 2026-12-08. Every reed stands on the 0.4 m shelf, so a
   0.6 m fall leaves the whole bed on mud, and reeds spread too slowly to chase the water (a front of about
   0.3 m a game day against a shore moving 1.4). So under each reed is a rootstock that survives dry mud and
   deep water. Shoots die back when the water leaves them or drowns them and come up again where the water
   is right; runners lay rootstock across the bed even where no shoot can stand yet. Over a few cycles a
   green fringe follows the waterline down and back. In the code's terms: for this species, no water and too
   much water end the foliage, not the stand; a stand without foliage costs little; its reserve pays for the
   new shoots.
6. **The rest of the shore is measured, not redesigned.** Film returns from the wet middle. Velvetpad moss
   does not use the water table; it will probably take the damp mud and drown when the lake returns.
   Umbrellafronds do depend on the table: the shallow-rooted ones stop earning for the season and live on
   reserve, and whether they come through is not known. Run two full cycles on the game's settings and count
   reeds, film, snails and umbrellafronds before changing anything else.

## Consequences

- **The whole lowland feels it, not just the shore.** A quarter of the land has the table within a metre of
  its surface, and plants there root into it. In a dry season they lose that water and their soil drains.
  This is probably the dry season biting as wanted, but it is the largest unmeasured effect.
- **Every pond that is the table showing dries**, and the lake's shallow arms go first: the shore moves up
  to 7 m there in the first 0.3 m. The lake itself stays one body down to a metre.
- **Animals.** Everything drinks at a shrinking bank, which is the gate Wrysk chose ("everything comes to the
  water"). The thirst balance pass should carry on now and repeat its seasonal check once the shore moves.
- **Colonists.** The walk to water lengthens through the season. Building on the exposed bed needs the
  high-water line shown at placement. A well must reach below the low table, so this raises the value of the
  parked ground and wells plan without needing it.
- **Speed.** While the lake falls and rises, about 50,000 lake columns are awake instead of asleep. Measure
  tick time against the same world at rest before settling the rates; the 3x target leaves 16.7 ms a tick.
- **Maps.** At a metre down the lake is still 1.2 m deep in the middle, so this map needs no deeper basin.
  A low-water floor much under a metre would.

## Stages, and what Wrysk would see

All of it is in the first demo, rootstock included (Wrysk 2026-12-08: "we arent in a rush for the demo. looking
good is important for the marketing goal").

1. The outline picture: the lake at 0.3, 0.6 and 1.0 m lower (made; Wrysk chose 0.6 m).
2. One dry season and return on a copy of World 6 kept, water only: the fall stops, the bank widens, the
   lake comes back. Tick times and the water totals come with it.
3. The reed's rootstock, then two cycles with plants and animals on the game's settings: what the shore
   looks like when it returns, and the counts of reeds, film, snails and umbrellafronds.
4. Colonists on the moving bank: drinking, hauling, the high-water line when building. The thirst balance
   repeats its dry-season comparison here.
5. Later, each its own piece: wells and the porous ground layer; the Core's own decline.

Stages 2 and 3 touch different code (water; flora) and can be built side by side.

## Choices still open (Wrysk's)

None. Standing water going bad is not in the demo; it stays a leaning, decided when sickness is designed
(Wrysk 2026-12-08).

## Where Astra's plan differs

Its report: `/home/wrysk/.cache/codex-lane/cx-mxf9d6qlxcpw/last.md` (local, may be cleared).

- **Return speed.** Astra spreads the return over the whole wet season. This plan refills in about two game
  days, so the shore has a long steady high water to regrow in; Wrysk chose about two days.
- **Reeds.** Astra starts with seed and runners alone and adds dormancy only if two cycles show the need.
  The picture shows no reed keeps its water past 0.4 m, so this plan gives the reed its rootstock from the
  start, which Wrysk chose.
- **Demo.** Astra includes the retreat in the first demo once colonists can reach the moving bank, with wells
  and bad water after. Wrysk put all of the falling lake in the demo, rootstock included.
- **Depth.** Astra suggested half a metre first and a metre only for a failing Core. Wrysk chose 0.6 m first,
  toward a metre later.
- Taken from Astra: pausing the tarn's feed, sizing the floor link from the wet area at low water, and
  testing a save made in mid-drought through reload and recovery.
