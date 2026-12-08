# Colony tasks
The colony, its colonists, buildings and the demo scenario. Format and rules: design/tasks/README.md.

## Decided, not shipped
- The first dry season is a gate the player must prepare for: everything comes to the water. With animal thirst
  the lake edge fills with prey and the Veilhound pack, and fruit stops as the rain thins, so the cistern (safe
  water in camp), the food store and the spear each answer part. Wrysk 2026-12-08 ("A is good"). Status: thirst
  shipped unbalanced; fruit stopping not built; no run yet shows a pack at the lake. Background: an unprepared
  colony is unhurt today, /build/scratch/DRY-CHECK/findings.md.
- The lake falls in the dry season, in the first demo ("we arent in a rush for the demo. looking good is
  important for the marketing goal"): about 0.6 m in the first one (the lake at 58 % of its area), further in
  later ones toward a metre; back in about two game days, in step with the restarting stream; later a little
  less each cycle until the Core is repaired. Wrysk 2026-12-08. Status: planned, not built.
  Detail: design/lake-drawdown-plan-2026-12-08.md; design/water.md "The water cycle".
- A leaning from the same answer, not decided: stagnant water once the Core's stream stops (bad water, sickness).
  Not in the demo, where lake water stays ordinary; decided when sickness is designed (Wrysk 2026-12-08).
- A way for the player to order meals at the grill and spears at the workbench in the app (the sim takes the
  orders since 79b472d7a; the app has no control for them): one crafting panel for every crafting building,
  each with its own recipes; an order is either "make N" or "keep N in the store" (both, Wrysk 2026-12-08).
  Where (Wrysk 2026-12-08): the colony's crafting overview (every crafting building, mock-up option C) in the
  centre of the screen; clicking a crafting building in the world opens it on that building's panel. Status:
  mock-up done (design/ui/round7-crafting/). The same window gets an Inventory tab: an overview row and a row
  per store showing what is in it (Wrysk 2026-12-08, "try this for now"; unsure it scales to many stores).
  Status: being built (CRAFT-SIM game side, COLONY-WINDOW app side). The sim takes
  "make N" only; "keep N", a made count, cancel and who is crafting need sim work.
- The ship's stock is counted: plastic film (the cistern's liner) and scrap metal (the grill's grate; a generic
  metal that other early buildings and crafts can need too) come in the landing's store, building uses them up,
  and later crafting makes more. Wrysk 2026-12-08. Status: being built (CRAFT-SIM).
- The workbench's water carrier (maybe a yoke for two jugs). Wrysk 2026-12-07. Status: waits.
  Detail: design/demo-loop-checklist-2026-12-07.md row 15.
- Colonist models at x32: base body with thin undergarments, clothes as generated layers, two builds (man, woman)
  first, hair and beards own pieces, held items separate. Wrysk 2026-12-07. Status: not built. Faces drawn on (A)
  for now: Wrysk 2026-12-08, both methods look poor, A is easier; faces still need a better look. Detail: design/colonist-pieces-plan-2026-12-07.md; checklist row 31.

## Planned
- Demo build order: 1 weather (merged 0ac1bdd3c), 2 cistern, 3 grill + cooking + spear/carrier + weak bare
  hands, 4 goal line, 5 cistern and grill models, 6 colonist bodies with worn pieces. Agreed with Wrysk
  2026-12-07. Detail: design/demo-loop-checklist-2026-12-07.md.
- Voxel models for the grill and the cistern, following the material built from. Wrysk 2026-12-07. Grill: model
  A, the fieldstone ring, 5 x 5 cells (Wrysk 2026-12-08: "looks more hewn together"; no metalworking off the ship
  yet; better stoves later). Status: grill model going in (GRILL-MODEL); the cistern pit has no model yet.
  Detail: design/demo-loop-checklist-2026-12-07.md row 18.
- Ores, mass conserved, deposits richer than natural; they come with the tech tree. Wrysk 2026-10-25. Status:
  later. Detail: design/colony.md "Buildings and materials".

## Parked
- Soil seepage rate, a porous middle ground layer, and wells (one plan, in that order). Wrysk 2026-12-08. Until
  Wrysk raises it; not in the demo. Detail: design/wells-ground-plan-2026-12-08.md.
