# Rimling + skewgaze (this thread, started 2026-12-07; moved here from cubarium-8f by Wrysk 12-07)
Design (exploration, Wrysk's words): design/direction.md "Pest review, first answers" + bird name bullets;
design/rimling-bird-bellwing-2026-12-03.md (budget, loop, roster changes). Proposals: /build/scratch/SPECIES/.
Plan: /build/scratch/RIMLING-PLAN/plan.md (SEAMS, RIMLING, SKEWGAZE, ARRIVAL, DRAW, MODEL).

## Shipped (all on main, 12-08; Wrysk AFK since 12-07 night "im go sleep. do all the things")
- SEAMS 333b01add, SKEWGAZE a4e1c68c8, RIMLING 78b80cf2b, ARRIVAL 61796a7a2, MODEL 93aeb850e, DRAW 099f09dee.
  Each had an independent test-author pass; worktrees and branches removed.
- Fauna save schema 104: older saves, World 6 kept included, no longer load. Tell Wrysk.

## Interim picks made while Wrysk sleeps (knobs, reversible; tell them)
- Skewgaze nests in a crowned vaulttree; nothing hunts it deliberately (existing reach rules only).
- A widow finishes the brood but lays no clutch alone; chases are non-lethal.
- Rimling dots: neutral grey [particles.rimling] interim_srgb 0x9A9A9A, dot_vox 0.06.
- Skewgaze rig motion: 0.20 s beat, +/-32 deg shoulder, 0.40 s landing (sheet /build/scratch/RS-MODEL/skewgaze-rig-sheet.png).

## Findings
- Terrarium 15d (/build/scratch/RS-ARRIVAL/founding-15d): rimling arrives ~day 2 and grows (day 15: eggs 387, young 108,
  landed 273); seedporters take ~194/h, lanternjaw ~11/h, colony 0. NO skewgaze: emergence 0.532 kg/yr x 25% feeds
  0.38 pairs (a pair needs 0.351 kg/yr). Rimling leaf supply 18.97 kg/yr vs need 1 kg/yr: predation-limited.
- 512 confirmation (World 6's map: terrain-stack-512, seed 4009029148522639350, tropical_jungle) 15d running:
  job 1208-022004-rs-verify-512-15d-0993 on eidolon, out /build/scratch/RS-VERIFY/out-512-15d (census + pyramid.txt).
  When read: write design/handoffs/rimling-skewgaze-founding-2026-12-08.md and point here.

## Waiting on Wrysk (one at a time, morning report)
- Look: dots at true 1.5 cm near invisible (/build/scratch/RS-DRAW/rimling-dots-{swarm-on-plant,overview}-side-by-side.png);
  dot colour; flutter; which dot vanishes on a catch; settled dots sit on the sim crown (narrower than the drawn plant).
- Rimling art pick: /build/scratch/RIMLING-ART/rimling-concepts-sheet.png + -game-size.png (A rim-cup .. F burr;
  drifts: D got eyes, E head + antennae, F long plates). Shown 12-07, no reaction yet.
- Skewgaze absent on the terrarium (and 512 if so): raise the food it can take, or accept it as a big-map bird.

## Follow-ups (no decision needed)
- Webmodel solver: a yardstick with no species list reads every founded lineage (problem.rs:354), rimling and
  skewgaze included; a static one then errors loudly ("no typical day") if they have none. Fix when the solver next
  runs: filter like Params::searched, or give them typical days.
- (Checked 12-08: the skewgaze indep tests that need flight install a controller; the rest test decisions directly.)
- Lanternjaw young are never prey.
- labd: a resumed render shard aborts (labd-resume-nextest.toml inherits unknown profile render); noted in labd-fixes.md.
