# Performance tasks
How fast the game draws and simulates. Format and rules: design/tasks/README.md.

## Planned
- Reach 60 pictures/s at 1440p on the 3070 (Wrysk 2026-12-07). Keep assets on the GPU and update what changes.
  Status: not reached; paused 2026-12-14 on Wrysk's word (each cut left is under 1 ms of card), open list at the
  end of this entry. Day-12 forest at the app's opening view, Smooth (FSR), mapped shadows, 1x, the real app on
  the afternoon's main of 12-14: 44 pictures/s at 67 % scale (31.5 at 100 %), 12.7 ticks/s. The card takes 21 ms
  a picture at 67 % (about 13 that does not shrink with render scale, 8 that does); at 50 % the picture thread is
  the limit, so render scale alone does not reach 60.
  - That evening main read 36.9 pictures/s and 11.7 ticks/s where the afternoon's main read 44.2 and 13.2, back
    to back on the 3070 (same card time; picture thread and sim step both longer). Merged between: the vine
    slope rule (c8c759366) and root-water tracking (c2f26ace6). Whether it fades once dropped vines settle is
    not measured.
  - First to measure on pickup: the app on the 3070 after the plant-spacing light rule merges (fewer uprights;
    plants are the largest card pass), and whether that slowdown is still there.
  - Built, off: plants changing with the world's ticks (`[light] life_step = "tick"`, about 1 ms of card and 1 ms
    of picture thread). Wrysk left it off 2026-12-14; a new ask needs a film of plants visibly growing.
  - Sized, not built: a second cull of hidden models against the plants' depth; the sky pass before the upscale
    (a look risk); incremental sun-shadow bookkeeping for fading plants. Each under 1 ms.
  Detail: [handoff, "State at 15 December"](../handoffs/renderer-performance-2026-12-13.md).
- Run the world at 3x (<= 16.67 ms a tick). Wrysk 2026-12-02 (a leaning; first calls on the study). Status: not
  reached; paused 2026-12-14, open list at the end of this entry. 2026-12-13, day-12 forest, GPU water on the 5090, sim alone, after five cuts (a9657a2de, c0ed9a338,
  68590026c, 01869620e, 8a42c5718): 24.1 ms a tick on the 1x/2x plant clock on a busy desktop (2x needs 25; the
  same job's three-cut control read 25.9) and 18.3 ms on the 3x clock. Wrysk's own world (fixture
  `runs/sim-bench/fixtures/world6-day8-103347`) is lighter: sim alone on the 5090 with the sixth cut (95da1ca31,
  the lanternjaws' repeated route search) it reads 17.4 ms on the 2x clock and 13.2 on the 3x clock, so both fit
  alone. In the app on the 5090 it reaches 28.6 ticks/s of 40 at 2x and 43.9 of 60 at 3x (step 30.9 and 19.8 ms:
  about half as long again as alone, on cores shared with the picture side's helpers). Since then the plants
  step every 80 ticks at 2x (Wrysk 2026-12-13, 147119d38: 17.5 to 14.3 ms alone on Eidolon; in the app
  on the 5090, main 536c49ce2: 2x runs 36.7 to 38.7 ticks/s of 40, where it ran 28.6; 3x 44.7 of 60, step 19.3
  ms against 16.67). The births step's three long ticks are cut (c410ce357: the pods' lift tick 53 to 8 ms, the colony's survey
  10 to 7, the nesting step 7.4 to 2.5; the slowest leg in 960 ticks 70 to 34 ms). The longest tick left there is a
  15 ms rebuild of the fliers' open-air ledges, once in 48 seconds. On the 3070 machine
  1x does not hold: it runs 8.5-12 ticks/s, and 15 with every render helper off
  (step 53.7 ms in the app, 38.5 less water in the probe at four threads), so the step itself must lose about a
  quarter there. The hunter waypoint rebuild (8-13 ms) is still unmeasured: the day-12 world has no
  Veilhounds, and the two on Wrysk's world did not hunt in the window timed; wrap_join corner roll unfixed. Time plant and animal changes with
  `scripts/sim-bench/submit.py --in-place`, and warm 2,400 ticks for a figure against a budget.
  Paused 2026-12-14 (the cuts are in diminishing returns; the effort goes to fewer plants and the ecology
  rebalance). Open, for whoever picks it up:
  - 3x in the app: 44.7 of 60 ticks/s, step 19.3 ms against 16.67, on labd's half of the desktop's processor. The
    rate in Wrysk's own launch (the other half) is unread: the dev panel's "Sim N ticks/s" at 3x. Read it first.
  - A mother held before her site makes no site search (025bc223f): merged, same results, saving NOT timed. Time
    c2f26ace6 against it with `--in-place --fine` on the world-6 fixture, with both `flora.step_every=120` and
    `flora.plant_slices=120` on each arm (the 3x clock needs both).
  - The 15 ms rebuild of the fliers' open-air ledges, and a Veilhound hunt, which no timing has seen.
  - Next cuts: exact ones on the animal side are nearly used up (0.7 ms at most; splitting the roster copy over
    the pool, perhaps 0.3). The larger ones change behaviour and have Wrysk's yes of 12-08 in design/sim-speed.md,
    unbuilt: animal upkeep once a second (about 1.9 ms; about thirty saved tick counters, saves must still load)
    and smell fields every 2 s (0.3 at most). The plant-side list is in the audit, "What is left for 2x and 3x".
  Detail: design/7_Research/simulation-engine-audit-2026-12-12.md ("Where the work stopped, 14 December");
  design/7_Research/sim-3x-structural-2026-12-02.md; design/handoffs/colony-sim-perf-findings-2026-12-08.md.
- The game runs on Macs, eventually. Wrysk 2026-12-03. Status: first MacBook (M3) build ran 28-33 ms a tick on
  World 5 with the water on the CPU; the GPU crate needs naga's SPIR-V writer switched on to compile on macOS,
  and the GPU water asks for a Vulkan device only. Detail: this entry.
- Avoid unnecessary vine mesh builds. Measured 2026-12-14 on the 3070 machine, where the vine bakers hold about
  one core: a larger store of spare meshes (256 MB, merged b3eff7b50) removed every asked-again bake, a quarter of
  baker time; skipping bakes whose input did not change saves only 4 % more (branch `vine-bake`, unmerged). What
  is left is real leaf and flowering revisions; reading leafiness in steps would cut them (a small look change).
  See design/render-followups-plan-2026-12-08.md and the renderer handoff's "State at 15 December".

## Parked
- The sim-3x branches (water-facts, sim3x-physio, gc-convert, field-probe, decide-spread, decide-cost) are kept
  unmerged, for reference only. 2026-12-08. Detail: design/parked-sim3x-branches-2026-12-08.md.
