# Demo loop (thread cubarium-92, started 2026-12-07 weekly check-in)
Sheet: design/demo-loop-checklist-2026-12-07.md (uncommitted). Wrysk's words: design/direction.md Colony
(uncommitted, shared with other threads; commit via temp index of my lines only). Scope settled 12-07.
Year/seasons belong to cubarium-8f: leave evaporation, day temperature, Weather::cloud_cover / RainMode /
feed.rs eased weather alone (their seasons-year branch); tell them before changing any.

## Decided, not shipped (never park)
- Demo scope: rows of the sheet. Build order agreed: 1 weather, 2 cistern (go 12-07), then 3 grill +
  cooking + spear/carrier + weak bare hands, 4 goal line (HTML mock first), 5 cistern/grill models,
  6 colonist base bodies with worn pieces (after face pick).
- Colonists: x32; base body + thin undergarments; clothes = layers generated over the body (any build);
  two builds (man, woman) first; hair and beards own pieces; held items separate.

## In flight (Wrysk asleep from ~22:00 12-07: "do whatever you can that doesnt need me")
- LABD-STALE MERGED c940f3b4f, labd restarted 04:07, 8f told. Details in labd-fixes.md.
- BODY-ART-2 done: /build/scratch/BODY-ART/colonist-bodies-sheet-2.png (distinct builds, 3 neutral tones). Wrysk to judge.
## Done, waiting for Wrysk
- CISTERN-GRILL-MODELS: a32227276 on cistern-grill-models; sheet /build/scratch/CISTERN-GRILL-MODELS/
  cistern-grill-sheet.png. Cisterns read small (120-160 L): compare with CISTERN's capacity before showing.
  In-engine capture spec /build/scratch/CISTERN-GRILL-MODELS/job.toml (unsubmitted).
- GOAL-LINE: design/ui/round6-goal-line/index.html (uncommitted); /build/scratch/GOAL-LINE/*.png. A/B/C, W/S, E1/E2.
- COLONIST-HEAD-2 done: /build/scratch/COLONIST-HEAD/colonist-head-both-ways-sheet-2.png (A drawn vs B relief).
- WORN-PIECES-PLAN: design/colonist-pieces-plan-2026-12-07.md (uncommitted); 8 owner questions in its section 8.
## After each: look at pictures/diffs, test-author pass, merge tested work, rm worktree (scripts/remove-worktree.sh).

- CISTERN MERGED d441e3602 (+ 5fe40214c wrap fix; 79ac327fb fixed main's session test broken by weather's
  retired default). Worktree removed. Capture: /build/scratch/CISTERN/capture/cistern-close-half-and-full.png.
  Wrysk 12-08: block tank (A), had pictured round; leaning: partly underground on/below the water table
  (a hole below the table fills from it through the floor, water.rs water_table). Climb half body height:
  leaning, not now. SUPERSEDED 12-08 by CISTERN-3 (Wrysk: covered, sunk, lined; "A is fine" = ~70 L).
- CISTERN-3 running: opus-high, worktree /build/cubarium-worktrees/cistern-3, brief /build/scratch/CISTERN/
  brief-6.md: 3x3x4 lined pit, stone kerb, plank lid + draw hatch; drink 3 L/day. Then test-author, merge.
  Not in it: cooking water (grill pkg), load_m3 (jug size ASKED), liner as ingredient ("maybe"), new model.
  Wells PINNED: design/wells-ground-plan-2026-12-08.md. Block-tank models superseded (grill models open).
- Wrysk 12-08: never count water in bottle trips; colonists fill large jugs.
## For Wrysk (one at a time, when back), in this order
- Pick: face method (head sheet); grill candidate; goal line variant; weather defaults (chart).
- Rebuild (./scripts/build-godot-ext.sh, app closed) brings x32 shredder, weather, cistern, but breaks World 6 kept.
- Found (not ours): littershredders in velvetpad mats show only their top cm; none walked in 200 s.
