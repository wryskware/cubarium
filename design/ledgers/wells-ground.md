# Wells, soil seepage, ground composition (design-review thread, started 2026-12-08)
Wrysk's words: design/direction.md Colony, the 2026-12-08 water entries. This thread reviews design; it builds nothing.

## Decided 12-08, not shipped (demo; the cistern build belongs to the demo-loop thread, not yet told)
- CAMP WATER: drinking up from 1.725 to about 3 L a colonist a game day; cooking a meal at the grill takes
  water; total near 6-8 L. Only the drinking share is lethal to miss. Washing waits for sickness.
  Three colonists x 8 L x 2.5-day dry season = 60 L; the staged goal (half) = 30 L = 60 trips with the
  0.5 L bottle, so the water carrier matters as the spear does.
- CISTERN: a dug pit, a liner from the ship's stock as an ingredient (no seep), a low stone kerb, a plank
  lid with an open draw hatch that shows the water (Wrysk: "A is fine"). Size: 60 L or the full ~146 L.
  The lid ends evaporation and stops rain: rain needs the planned collector. The block-tank models and
  the merged above-ground tank (d441e3602) are superseded. Open: how much liner the ship brings.

## PINNED by Wrysk 12-08 (do NOT start until they raise it): soil seepage, ground layers, wells
Not in the demo. One plan with three parts, in this order.
1. SOIL SEEPAGE. Wrysk: "the soil seems very high". Measured per 12.5 cm cell face: soil 0.27 L/s.
   From the settings: conductivity = permeability_per_s x pore x 0.25 m = 0.2 x 0.35 x 0.25 = 0.0175 m/s,
   12.6 m a game day (720 s) = coarse sand; the loam it is labelled as would be 10-100x slower.
   Depends on it: rain soaking in during a short storm on the 12-minute day, and the plant water numbers
   (parameters.md: "derived: a loam (voxel-plant-viability W)"). Check both before changing it.
2. GROUND COMPOSITION. Wrysk: "we might need to change the ground to have more porous layers instead of
   going from soil straight to bedrock". Rock: 0.001 x 0.02 x 0.25 = 5e-6 m/s, 0.06 L a game day a face,
   about 4 mm a game day (tight fractured bedrock, believable). Soil to rock is a 3,300-fold jump.
   Proposal: a middle material (weathered rock or gravel), thickest under low ground, where real
   hand-dug wells go. The water table is one flat level for the map (water.rs: "the aquifer is a single
   number, not a field") stored at aquifer_porosity 0.35 everywhere while rock holds 0.02: a porous
   layer makes the ground match the table. Touches world generation (new worlds only), the water
   balance and the Core season's draw budget.
3. WELLS. In rock a shaft yields 1-6 L a game day against a camp need near 24 L: no well without part 2.
   Decided if built (direction.md): well and cistern separate; built as A (wide stepped pit, stone
   lining column from the bottom, backfill, curb, rope and bucket, pump slot); may stand away from camp.
   Raised here, not decided: a plain dig order plus a well-head building; a ladder (also fixes pit
   climbing everywhere); lining only through soil. Open: depth as a parameter; surveying and water-mark
   records (ideas, later); hoses over the virtual pipes (later).

## Facts (512 planned map, World 6 kept's terrain)
- Head 3.11 m; median depth to water 2.77 m; 86 % rock at the table; 17 % of land within 0.5 m of it.
  /build/scratch/WATER-TABLE/out/start.json, start.png. Dry-season fall: .../out/long/run-summary.md
  (demo-loop thread's job 1208-043054-water-table-dd81; unread by this thread).
- Measured 12-08 (demo-loop thread, GPU water, save's world+plants, no animals; run cancelled at day 8.22 once
  wells were pinned): head 3.109 m at day 2.45, 3.098 at the dry season's start (6.21), 3.088 two days in:
  the table falls ~1 cm in a dry season (lake surface -1.5 cm). Depth-to-table map at the save:
  /build/scratch/WATER-TABLE/out/start.png (median 2.77 m; 86 % rock at the table). Tool: branch water-table
  (crates/cubarium/examples/water_table.rs, `fauna=empty` loads 103 saves' world+plants), not merged.
