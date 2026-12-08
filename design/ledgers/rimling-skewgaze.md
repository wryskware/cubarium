# Rimling + skewgaze (this thread, started 2026-12-07; moved here from cubarium-8f by Wrysk 12-07)
Design (exploration, Wrysk's words): design/direction.md "Pest review, first answers" + bird name bullets;
design/rimling-bird-bellwing-2026-12-03.md (budget, loop, roster changes). Proposals: /build/scratch/SPECIES/.
Skewgaze rough model (slat-throat, Wrysk "basically there", artist pass later): /build/scratch/BIRD/models/slat-throat/.

## State at start (12-07)
- Nothing built for either species. Bellwing hummingbird life merged c146aad06: bellwing larvae retired, the larva
  field (crates/cubarium-voxel-fauna/src/larva.rs) has no lineage by default -> seedporters/tree-guards lack animal food.
- No pod system exists (sim-3x had pencilled it; moved here, see In flight).
- Rimling has no art yet (Wrysk wants artwork; dots except closest range).

## In flight (Wrysk 12-07 night: "im go sleep. do all the things" = AFK, take all open work)
- PLAN: /build/scratch/RIMLING-PLAN/plan.md. 1 SEAMS -> 2 RIMLING (Opus xhigh) || 3 SKEWGAZE (Opus high) -> 4 ARRIVAL ||
  5 DRAW; 6 MODEL any time. Each with an independent test-author pass. Then small-world run, then one 512 run.
- 1 SEAMS MERGED to main 333b01add (fauna schema 104: older saves incl. World 6 kept no longer load; tell Wrysk).
  FaunaConfig no longer Copy (founder table + ledger on the heap; a load had hit the 2 MiB stack).
- 3 SKEWGAZE MERGED to main a4e1c68c8 (25 skewgaze tests; carrier flies round the crown's leaf layer).
- 2 RIMLING MERGED to main 78b80cf2b (suite fixes: colony-trail fixture hunt_home_only off; wrap guard pods.rs 2).
- 4 ARRIVAL MERGED to main 61796a7a2. Terrarium 15d (/build/scratch/RS-ARRIVAL/founding-15d): rimling arrives ~day 2
  and grows (eggs 387, young 108, landed 273 at day 15); seedporters take ~194/h, lanternjaw ~11/h, colony 0; NO
  skewgaze: pyramid says emergence 0.532 kg/yr x 25% feeds 0.38 pairs (a pair needs 0.351 kg/yr). Confirmation on the
  512 planned map (World 6's: terrain-stack-512, seed 4009029148522639350, tropical_jungle) 15d: job
  1208-022004-rs-verify-512-15d-0993, out /build/scratch/RS-VERIFY/out-512-15d (census + pyramid.txt).
  Follow-up: webmodel solver yardstick defaults to every founded lineage (problem.rs:354).
- 5 DRAW tip b8ad926ae (indep tests 17/17 merged, main+arrival merged). Merge checks mc-rs-draw (incl. render x4) running.
  Captures done: /build/scratch/RS-DRAW/rimling-dots-{swarm-on-plant,overview}-side-by-side.png (true size invisible).
  Then merge checks incl. render. Look calls for Wrysk: dots at true 1.5 cm are near invisible (grey 0x9A9A9A interim); flutter; which dot
  vanishes on a catch; settled dots on sim crown (narrower than the drawn plant).
- Skewgaze RISK: indep fixture bird() installs no controller: stepped-world indep tests step resting birds.
- 6 MODEL MERGED 93aeb850e: assets/fine-rigs/skewgaze (+ perched/), FineRig::skewgaze() unmapped; tool
  art/gen/tools/skewgaze_rig.py. Sheet /build/scratch/RS-MODEL/skewgaze-rig-sheet.png. Interim motion for Wrysk: 0.20 s
  beat, +/-32 deg shoulder, 0.40 s landing. DRAW must pick perched/ mesh at touchdown; FRIG1 has no emission.
- Interim picks while Wrysk sleeps (tell them; knobs, reversible): skewgaze nests in a crowned vaulttree; nothing
  hunts it deliberately (existing reach rules only); rimling dots neutral interim colour.
- ART round 1: brief /build/scratch/RIMLING-ART/brief.md (6 concepts A rim-cup .. F burr, mine from Astra's 12-03 looks + new),
  DONE (12/12 alpha ok): rimling-concepts-sheet.png, rimling-concepts-game-size.png. Drifts: D got eyes, E got head +
  antennae, F long plates. SHOWN to Wrysk 12-07, waiting on their reaction (picks are theirs).
- Pod system ownership moved from sim-3x to here (noted in sim-3x.md line 50).
