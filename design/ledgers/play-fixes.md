# Play fixes (thread cubarium-76, started 2026-12-01 22:10): Wrysk's play session on the desktop 5080
Other render/colony work: colony-game.md (thread cubarium-5e). `lab wait --job ID` (one job; full id from sqlite).
Main is past REMAINS 459b060b5 (other threads move it). Fixtures meaning the old picture ask for four samples by name
(CoreLook::four_samples()); under Smooth every frame redraws. One app-extension build at a time, never while the app runs.
Fixtures: a vine now has up to half a voxel of depth; flat marks need light.vine_fine = false. Rebuild: copy
/build/scratch/PLAY-FIXES/app-ext-build-1a0a1d701.json with the new sha, `lab submit`, wait; it refuses
while the app runs. Played save copy: /build/scratch/PLAY-FIXES/save/World 5 (autosave) (tick 168841).

## Decided, not shipped (never park these)
- QUIT-COMPILE 6ff4b3d77 IN THE APP (ext rebuilt at 31c24179b, 12-05). Never run: Wrysk to try a quit mid cold compile; no independent test.

## In flight
- CAM-ZOOM MERGED (603e3de62). Open with Wrysk: is the 139-voxel opening too close? (/build/scratch/CAM-ZOOM/*.png; delete once answered)
- CAM-COLLIDE MERGED (a41ab99da). OPEN WITH WRYSK (look/feel, one at a time): (b) clearance 4 voxels feels right?
  (c) rise vs tilt-steeper. Fixture rule: default Collide is Clear; fixtures needing the old camera select Lift/Off.
- CAM-ANCHOR MERGED (00f917319, GDScript). Switch ANCHOR_GLYPH in game/world/world_view.gd. Not verified headless: real
  pointer capture under Hyprland. OPEN WITH WRYSK: keep/drop/size after play (/build/scratch/CAM-ANCHOR-PICS, delete after).
- ECO-C2/C3 REVIEWED (reviews in design/handoffs/ecology-tuning-audit-review-2026-12-02.md, untracked). OPEN WITH WRYSK:
  how a year is shown (asked: a light cycle, or another driver?).
- ECO BALANCE: MINE NOW (Wrysk 12-03 07:10: "i dont like the back and forth. maybe you should take over
  orchestrating"; "you can still use neon agents on it tho" = codex-lane engine antigravity, model neon). Do not ask
  Wrysk to pick between tuning dials or hand them prompts to relay: decide from the budget, report results.
  The eco-balance series is on main (see the Ecology/Veilhound state line). Worker tools: /build/cubarium-tools. Method: balance from the food pyramid down.
  BELLWINGS (Wrysk 14:15-14:40, direction.md ed52da1c7 + 57de8d9e3): few, bird-like; a NEW swarming pest species is its prey
  (colony loop: pesticide sinks bellwings -> pest swarms eat crops). PROPOSALS IN, read by me, summary given to Wrysk 15:20:
  /build/scratch/SPECIES/proposal-astra.md (rimling) and proposal-fable.md (latchmote). REVIEW UNDER WAY 12-03 night (direction.md 'Pest review'): RIMLING kept (name, ~1 g live, 3 stages, count-per-host sim, any leaf); BELLWING STAYS THE POLLINATOR; the ~80 g territorial rimling hunter is a NEW bird species (unnamed, own art). Also settled: bellwing = hummingbird life (flower-patch territory, one nest, no larvae); swarm trigger (crowding + dense planting); bird eats rimlings + fruit; seedporter/tree-guard/lanternjaw/littershredder eat rimlings. OPEN: the bird's name and both looks (Wrysk's), counts (pyramid). NOTE WRITTEN: design/rimling-bird-bellwing-2026-12-03.md (on main, exploration). Wrysk: 2 % leaf share; pesticide harms bellwings too. Astra's budget fixes read (/build/scratch/SPECIES/budget-fixes-astra.md): nectar 1,234 kg was POTENTIAL not real (TODO: pyramid tool reads FloraLedger::nectar_made); larva food loss is small; spray via nectar residue. OPEN DESIGN ITEM (Wrysk): the lanternjaw's niche (must still lure bellwings; lure also draws capgnawers; hunting it for orbs must have a consequence). Then update
  BIRD ART (Wrysk decides every look; promote nothing; follow the picture Wrysk reacted to; concept images = transparent PNG, NO glow): 4 jay-size voxel models + new small bellwing KEPT in art/gen/runs/bird-candidates-2026-12-04/ (untracked; working copies /build/scratch/BIRD/models/<label>/). Spoon tips OUT. SLAT-THROAT = Wrysk's favourite (keep offset pupils + tongue). THROAT (described in models/brief-slat-throat-scales.md): ONE oblong piece tapering into the breast (shape of concept G), raised scale-stitch-crochet scales (ref r4/ref/wrysk-scale-pattern-reference.png), growing out of the body. BUILT on the model and SHOWN 12-04 (slat-throat-throat-closeup.png, slat-throat-sheet.png; ball version in throat-ball/); Wrysk: 'looks good ... basically there', scales too uniform (script-made pinecone); NO more nitpicking on the rough models, an artist's pass comes later. Slat-throat = the bird's working look (favourite, not canon); bird NAME still open. BELLWING (bell 10.5 cm, vanes 23 cm, models/bellwing/): palettes = cobalt-cyan and cobalt + magenta lip (vivid-plum OUT); colour from DIET ONLY (pigment from pink flowers, like flamingos; no inherited lines), shown as BLUSH-LIP (Wrysk's pick: lip, underside, band above lip, vane edges go cyan->magenta; bell stays cobalt; bellwing-blush-sheet.png, blush_bellwing.py). PARKED FOR WRYSK, proposal ready to say: pigment 0..1 per body; only BLOOMCROWN nectar carries it (hot pink vanes, the main nectar plant: nectar_per_s 6.3e-5 vs lanternberry 3.4e-5, blue leaves/orange lantern, no pigment; latticevine tiny); gain per unit bloomcrown nectar drunk, fade with a half-life of a few world days, young start at 0; knobs; renderer: one number per animal blending two palette rows. Throat concept pick 'probably J' (r4/gpt-r7-slat-throat-crochet-1.png) sent to the model worker. Siphon built 8 cm vs picture 5.8: ask. In-game bellwing model + sim body NOT changed yet. 256-voxel model limit = face packing (crates/cubarium-gpu/src/fine.rs:49), raisable.
- **Ecology/Veilhound state (12-07 04:30, all on main, tip 9807b2e53):** arrival counts only prey at breeding size (c6014ecc4) and only prey the arriving group can take; Veilhounds arrive as ONE PAIR (`pack.arrival_size` 2, ce3d31b69, Wrysk "a pair is fine"); meeting keep-off points (bffe4daf7); click on grass/moss/building picks the ground (2e048d36c; between a load and the first frame it still says sky); lanternjaw young feed like adults once shed (`fauna.hatchling_ramp_end_fraction`, 9807b2e53; laying gap stays main's 14 days, life 80: Wrysk "sure"); ten Godot script tests fixed (b668d279f); merge-check Godot job isolated from the real user folder (90847b9e8). OWED: app extension rebuild (app closed, on Wrysk's word; last built 9a05823aa 12-06); `graft build`; regenerate design/parameters.md against main to confirm my hand-merged row count (the params example could not get a slot); full merge checks not rerun after tonight. World 5 day-26 save kept at /build/scratch/BONDS/world5/long-gpu/run/world-5-bonds/ (copy only if Wrysk asks). Bellwing profile (/build/scratch/BONDS/bw-profile/run/run/): 8,121 bellwings = 208 of 255 ms/tick, linear; births.decide 91 ms, sensing 76 ms; report only, redesign is thread 8f's. OPEN, small: `prey_of` still counts prey refused for juveniles-only/ashore-only; riders grow slower than free hatchlings (11 vs 3 days to shedding); cover plants and ripe bloomcrowns not nameable by click; leftover test folders in Wrysk's real app folder (ask before clearing). Scratch to delete once Wrysk is done with the save: /build/scratch/{BONDS,TO-MAIN,GD-TESTS,PICK-SKY,VH-POINTS,ARRIVAL-ADULTS,VH-PAIR,ECO-READ,LJ-GROW}.
  dossiers on settled decisions only. No bellwing life-history tuning meanwhile. cubarium-57: branch bellwing-t1 (no behaviour
  change, not merged), pods wait on Wrysk.
  PARKED: loftstrider pair, bellwing boom (who eats them?), recruitment run, STONECUSHION,
  independent tests for the pyramid tool (census window reader, vitals pooling, founding scaling, land rescale).
- SIM-3X STUDY MERGED 13:40 (doc only: design/7_Research/sim-3x-structural-2026-12-02.md; worktree/branch removed).
  Headline: World 5 (512x512) headless 31.7 ms; biggest lever = plant clock 2 s -> 8-10 s (est -10 ms, existing knobs);
  best stack est ~10 ms at 20 Hz; 5 Hz advised against. Its batched measurement (8 arms, ~10 min, one 5090 job) is NOT
  run: Wrysk's go needed. ITS SIX QUESTIONS go to Wrysk one at a time (first asked 13:40: may the plant clock slow?).
- ECO history: clocks decided by Wrysk with neon (12-min day, 8-h year, lengthening dry seasons); never edit that
  direction.md section on main (the series extends it).

## Qs for Wrysk (one at a time)
2. Open (asked, unanswered): how a year is shown (direction.md, 12-02); the World 5 opening distance; 5080 at 4K unmeasured.
- FROM cubarium-a7 (sim-3x thread), Wrysk 12-03 ("id rather it do it when its ready"): fold STONECUSHION into
  the rebalance when ready. It is meant as an alien succulent (direction.md "Stonecushion is an alien
  succulent"). Assessed: already slow + dry-site; missing: transpiration down several-fold, reserve_cap up
  ~2x, cure_* on (long cure_after_s, low upkeep), light_half/establish_light_min up, defence_per_bite up
  mildly; optional small rock-support gate. flora lib.rs stonecushion() ~2768. Look redraw is separate (MOSS-3).
- TOP BAR merged 8f8b48d5d (+ rounding 3273ea42e); extension installed at 8f8b48d5d. Open look calls for Wrysk: words vs icons on speed buttons, the Paused label, bar in plan view / screensaver.
- FONT: full Gridlite (Wrysk's Adobe copy) at game/fonts/gridlite-pe-vf-all.ttf, 4e3aa1637; dot lattice ORIGIN half a cell, baselines moved; picture /build/scratch/FONT-SWAP/out/. Wrysk curious about Punctum + home-made grid (not started).
- LABD (Wrysk 12-07): lab-idle merged 6cfbf3a18 (any-card shares, idle holder joined after gpu_idle_join_min, learned thread bookings, idle threads lent to CPU). WRYSK TO RESTART labd. Hidden captures: the 5080 cannot present to Xvfb; name the 5090.
