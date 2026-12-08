# Bellwing boom profile (World 5, 2026-12-07)

Moved from the play-fixes ledger on 2026-12-08. Report only; the bellwing redesign belongs to thread 8f
(design/ledgers/bird-year-stonecushion.md).

- Run: /build/scratch/BONDS/bw-profile/run/run/ (World 5 long GPU run, bonds series on main at 9807b2e53).
- 8,121 bellwings cost 208 of 255 ms a tick; the cost grows linearly with their number.
- Biggest parts: births.decide 91 ms, sensing 76 ms.
- For scale: a 730-adult boom put the tick at 62 ms in November
  (design/handoffs/colony-sim-perf-findings-2026-12-08.md).

World 5 day-26 save from the same series: /build/scratch/BONDS/world5/long-gpu/run/world-5-bonds/ (copy it
only if Wrysk asks).
