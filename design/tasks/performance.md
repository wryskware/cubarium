# Performance tasks
How fast the game draws and simulates. Format and rules: design/tasks/README.md.

## Planned
- Reach 60 pictures/s at 1440p on the 3070 (Wrysk 2026-12-07). Keep assets on the GPU and update what changes.
  In a mature forest, Smooth with mapped shadows takes ~30 ms on the 3070 GPU alone, half on plants and figures.
  The 5090 app delivers 53–56 pictures/s with 4× AA and tracing. [Measurements and next steps](../handoffs/renderer-performance-2026-12-13.md).
- Run the world at 3x (<= 16.67 ms a tick). Wrysk 2026-12-02 (a leaning; first calls on the study). Status: not
  reached. 2026-12-13, day-12 forest, GPU water on the 5090, sim alone: 28.7 ms a tick on the 1x/2x plant clock
  (2x needs 25) and 21.8 ms on the 3x clock; the first cut since (a9657a2de) takes about 2 and 1 ms off. That
  world has no Veilhounds and no colonists, so the hunter waypoint rebuild (8-13 ms) is still unmeasured there;
  wrap_join corner roll unfixed. Time plant and animal changes with `scripts/sim-bench/submit.py --in-place`.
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
