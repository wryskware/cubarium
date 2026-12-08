# Performance tasks
How fast the game draws and simulates. Format and rules: design/tasks/README.md.

## Planned
- 60 pictures a second (wanted at 1440p on the 3070): work proportional to change, assets resident on the GPU,
  overall game optimisation. Wrysk 2026-12-07 and earlier. Status: in progress (presenter CPU ~14 ms a picture;
  GPU side being profiled). Detail: design/render-followups-plan-2026-12-08.md; design/direction.md Renderer and app look.
- Run the world at 3x (<= 16.67 ms a tick). Wrysk 2026-12-02 (a leaning; first calls on the study). Status: not
  reached; hunter waypoint rebuild (8-13 ms) and wrap_join corner roll unfixed. Detail:
  design/7_Research/sim-3x-structural-2026-12-02.md; design/handoffs/colony-sim-perf-findings-2026-12-08.md.
- About 17 % of vine re-bakes are identical (wasted work). Status: unverified. Detail: this entry.

## Parked
- The sim-3x branches (water-facts, sim3x-physio, gc-convert, field-probe, decide-spread, decide-cost) are kept
  unmerged, for reference only. 2026-12-08. Detail: design/parked-sim3x-branches-2026-12-08.md.
