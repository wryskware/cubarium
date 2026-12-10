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
- The workbench's water carrier (maybe a yoke for two jugs). Wrysk 2026-12-07. Status: waits.
  Detail: design/demo-loop-checklist-2026-12-07.md row 15.
- Colonist models at x32: base body with thin undergarments, clothes as generated layers, one man's and one
  woman's body (Wrysk 2026-12-08: "we only really need one male model"), anatomy first rather than the round-2
  outfits' shapes; hair and beards own pieces, held items separate. Wrysk 2026-12-07/08. Status: round 4's two
  bodies are the base (Wrysk 2026-12-08: "still terrible but lets move on"; /build/scratch/BODY-ART/round-4/);
  skin: option C, five tones c8a797 b28f7b 9b7760 7d5942 5b3e30 with regional colour and per-voxel variation
  (Wrysk 2026-12-08; /build/scratch/SKIN-TONE/). Drawn in the game since ef97ac96b (plan step 2, BODY-DRAW):
  the two bodies with stand-in heads, 1.00 m, rest and walk; on by default since 02cbdaca6 (Wrysk 2026-12-08;
  render.fine.colonist_bodies false keeps the old figure). Dressed since 82dfc9065 (Wrysk 2026-12-09): the
  cartographer's shirt, trousers and coat made once on the man and fitted to each build at art time
  (art/gen/tools/colonist-fit, then colonist-body's install). Next in the plan: LOOK-BUILD, fitting in the engine,
  when heights or outfits vary by person. Faces drawn on (A) for now: both methods look poor (Wrysk 2026-12-08); a
  better face is still open. Detail: design/colonist-pieces-plan-2026-12-07.md (all eight choices answered); row 31.

## Planned
- Demo build order: 1 weather (merged 0ac1bdd3c), 2 cistern, 3 grill + cooking + spear + weak bare hands, 4 goal
  line (merged c3ef0f925), 5 cistern and grill models, 6 colonist bodies with worn pieces. Agreed with Wrysk
  2026-12-07. Detail: design/demo-loop-checklist-2026-12-07.md.
- Voxel models for the grill and the cistern, following the material built from. Wrysk 2026-12-07. Grill: model
  A, the fieldstone ring, 5 x 5 cells (Wrysk 2026-12-08: "looks more hewn together"; no metalworking off the ship
  yet; better stoves later). Status: grill model merged (64ce1b889); the cistern pit has no model yet.
  Detail: design/demo-loop-checklist-2026-12-07.md row 18.
- Ores, mass conserved, deposits richer than natural; they come with the tech tree. Wrysk 2026-10-25. Status:
  later. Detail: design/colony.md "Buildings and materials".

## Parked
- Soil seepage rate, a porous middle ground layer, and wells (one plan, in that order). Wrysk 2026-12-08. Until
  Wrysk raises it; not in the demo. Detail: design/wells-ground-plan-2026-12-08.md.
