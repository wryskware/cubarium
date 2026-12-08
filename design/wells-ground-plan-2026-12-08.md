---
design_status: exploration
decision_refs: []
---

# PARKED (Wrysk, 2026-12-08): soil seepage, ground layers and wells; not to start until Wrysk raises it

Wrysk, 2026-12-08: "add a pinned plan to fix soil seepage and ground composistion along with wells".
Not in the demo. Wrysk's words on each part are in `design/archive/direction-2026-12-08.md`, Colony, the 2026-12-08 water
entries. This note is a plan and its evidence; it decides nothing.

One plan with three parts, in this order. Wells cannot work until part 2 is done.

## 1. Soil seepage

Wrysk: "the soil seems very high".

- Measured through one 12.5 cm cell face: soil passes 0.27 L a second.
- From the settings: conductivity = `permeability_per_s` x pore x 0.25 m = 0.2 x 0.35 x 0.25 = 0.0175 m/s.
  That is 12.6 m a game day (720 s): a coarse sand. The loam it is labelled as would be 10 to 100 times
  slower.
- Two things were built on the present rate, so check both before changing it:
  - rain soaking in during a short storm on the 12-minute day;
  - the plant water numbers (`design/parameters.md`: "derived: a loam (voxel-plant-viability W)").

## 2. Ground composition

Wrysk: "we might need to change the ground to have more porous layers instead of going from soil
straight to bedrock".

- Rock: 0.001 x 0.02 x 0.25 = 5e-6 m/s, which is 0.06 L a game day through a cell face, about 4 mm a game
  day. That is the tight end of real fractured bedrock, and believable.
- Soil to rock is a 3,300-fold jump with nothing between.
- Proposal: a middle material (weathered rock or gravel), thickest under low ground. Real hand-dug wells
  are dug in that layer.
- The water table is one flat level for the whole map (`crates/cubarium-voxel/src/water.rs`: "the aquifer
  is a single number, not a field"), and its store assumes `world.aquifer_porosity` 0.35 everywhere, while
  rock holds 0.02. A porous layer makes the ground match what the table already assumes.
- It touches world generation (new worlds only), the water balance and the Core season's draw budget.

## 3. Wells

- In rock, a shaft yields 1 to 6 L a game day. Three colonists using 8 L each need about 24 L. So no well
  works in today's ground except where the table stands in soil.
- Decided if a well is built (design/colony.md, "Water", 2026-12-08):
  - the well and the cistern are separate buildings;
  - it is built as A: a wide pit with steps cut in its side, a stone lining built up from the bottom as a
    column, the pit backfilled round it, then a curb, a rope and bucket, and a pump slot;
  - it may stand away from camp on lower ground.
- Raised in the design review, not decided:
  - a plain dig order plus a well-head building, since any hole below the table already fills;
  - a ladder, which would also fix colonists being unable to climb out of any pit;
  - lining only through soil, since rock needs none.
- Open: well depth as a parameter; surveying and records of high and low water marks (ideas, later);
  hoses over the virtual pipes (later).

## Measurements (512 planned map, the terrain of the save "World 6 kept")

- At the save: head 3.11 m; median depth to water 2.77 m; 86 % of the land has rock at the table; 17 % of
  the land has the table within 0.5 m. Files: `/build/scratch/WATER-TABLE/out/start.json`, `start.png`.
- Through the first dry season (the demo-loop thread's run: world and plants, no animals, cancelled at day
  8.22 once wells were pinned): head 3.109 m at day 2.45, 3.098 m at the dry season's start (day 6.21),
  3.088 m two days in. The table falls about 1 cm in a dry season; the lake's surface falls 1.5 cm and its
  area stays at 810 m². Files: `/build/scratch/WATER-TABLE/out/long/table.csv`, `deepest.png`.
- Tool: branch `water-table`, `crates/cubarium/examples/water_table.rs` (`fauna=empty` loads a schema-103
  save's world and plants). Not merged.
