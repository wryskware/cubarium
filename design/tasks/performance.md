# Performance tasks
How fast the game draws and simulates. Format and rules: design/tasks/README.md.

## Planned
- Reach 60 pictures/s at 1440p on the 3070 (Wrysk 2026-12-07). Keep assets on the GPU and update what changes.
  Status 2026-12-13, mature forest, Smooth, mapped shadows, world at 1x: 27-29 pictures/s. The limit is
  the picture thread's CPU (32.5 ms a picture; ~19 ms rebuilds the plant, cover and vine lists every picture);
  the card takes 26.6 ms at 100 % scale, 19.6 at 67 %. Both must about halve: lists off the picture thread, and a
  render scale below 100 % that does not flicker. [Measurements](../handoffs/renderer-performance-2026-12-13.md).
- Run the world at 3x (<= 16.67 ms a tick). Wrysk 2026-12-02 (a leaning; first calls on the study). Status: not
  reached. 2026-12-13, day-12 forest, GPU water on the 5090, sim alone, after three cuts (a9657a2de, c0ed9a338,
  68590026c): 23.6 ms a tick on the 1x/2x plant clock (2x needs 25; was 27.2) and 19.4 ms on the 3x clock. In
  play 1x holds on the desktop only: the 3070 machine runs 8.5-12 ticks/s, and 15 with every render helper off
  (step 53.7 ms in the app, 38.5 less water in the probe at four threads), so the step itself must lose about a
  quarter there. That world has no Veilhounds and no colonists, so the hunter waypoint rebuild (8-13 ms)
  is still unmeasured there; wrap_join corner roll unfixed. Time plant and animal changes with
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
