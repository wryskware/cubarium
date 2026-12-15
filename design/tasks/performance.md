# Performance tasks
How fast the game draws and simulates. Format and rules: design/tasks/README.md.

## Planned
- Reach 60 pictures/s at 1440p on the 3070 (Wrysk 2026-12-07). Keep assets on the GPU and update what changes.
  Status 2026-12-13, mature forest, Smooth, mapped shadows, world at 1x: 27-29 pictures/s. The limit is
  the picture thread's CPU (32.5 ms a picture; ~19 ms rebuilds the plant, cover and vine lists every picture);
  the card takes 26.6 ms at 100 % scale, 19.6 at 67 %. Both must about halve: lists off the picture thread, and a
  render scale below 100 % that does not flicker. [Measurements](../handoffs/renderer-performance-2026-12-13.md).
  Tried with the lists simply not rebuilt (`CUBARIUM_FINE_HOLD`, a timing probe): 24 -> 36.5 pictures/s at 100 %
  (the card's limit), 25 -> 49 at 67 %, and 12 -> 15-16 ticks/s. Being built: a lister thread that makes those
  lists beside the picture thread (FINE-ASIDE). After it, 60 at 67 % still needs the card under ~15 ms a picture
  (17.9 now) and the world feed's upload (4-5 ms of every picture) cut.
- Run the world at 3x (<= 16.67 ms a tick). Wrysk 2026-12-02 (a leaning; first calls on the study). Status: not
  reached. 2026-12-13, day-12 forest, GPU water on the 5090, sim alone, after five cuts (a9657a2de, c0ed9a338,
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
  Detail: design/7_Research/simulation-engine-audit-2026-12-12.md ("Where the game stands, 13 December");
  design/7_Research/sim-3x-structural-2026-12-02.md; design/handoffs/colony-sim-perf-findings-2026-12-08.md.
- The game runs on Macs, eventually. Wrysk 2026-12-03. Status: first MacBook (M3) build ran 28-33 ms a tick on
  World 5 with the water on the CPU; the GPU crate needs naga's SPIR-V writer switched on to compile on macOS,
  and the GPU water asks for a Vulkan device only. Detail: this entry.
- Avoid unnecessary vine mesh builds. In one live 1440p forest run, 2,817 of 11,792 builds matched an earlier
  mesh. Only 3,111 had a previous mesh at the same level to compare. Measure worker time before changing the
  rebuild rules. See design/render-followups-plan-2026-12-08.md.

## Parked
- The sim-3x branches (water-facts, sim3x-physio, gc-convert, field-probe, decide-spread, decide-cost) are kept
  unmerged, for reference only. 2026-12-08. Detail: design/parked-sim3x-branches-2026-12-08.md.
