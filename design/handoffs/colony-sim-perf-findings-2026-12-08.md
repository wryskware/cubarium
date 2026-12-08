# Sim speed findings and unstarted perf levers, as of 2026-11-30

Moved out of the colony-sim working ledger (design/ledgers/colony-sim.md) on 2026-12-08 so the numbers stay
citable. These are measurements from early November on main; the current speed work is the SIM-3X thread
(design/ledgers/sim-3x.md, study design/7_Research/sim-3x-structural-2026-12-02.md), which supersedes the
lever list below where they overlap. Re-measure before relying on any figure.

## State on main (post-merge green at cf08dfe8, 2026-11-03)
- GPU water is the default. Guard: an agent env without CUBARIUM_GPU, or a test without opt-in, runs CPU water;
  a labd GPU lane's card always wins. All 64-bit maths on u32 halves (no SHADER_INT64).
  World 5 full sim t10: dry tick 46.5 -> 32.8 ms, rain 69.5 -> 41.5 ms. Rain costs +4.9 % a tick on the GPU
  water, so rain-into-the-ground was dropped (Wrysk 2026-11-05; `design/sim-speed.md`, "Plant and water stepping" records it).
- Plant step spread over its 40 ticks in 20 random-tile slices. Costs left: crowns reach index, column index,
  membership scan, beacon copies, W5 Propagate/SeedBank; vines on the slice-0 tick 140-180 ms (not sliced).
- Fauna shared maps stages 1-3 merged. Animals don't scale 2 -> 12 threads (overlap contention ~40 %); GPU water
  freed ~13 ms for them. Not approved: all-1 s cadence (-30 % fauna). A 730-adult bellwing boom put the tick
  at 62 ms (bellwings stay at 0.05 s; their cost is reported in every profile).
- Ecology defaults then: care costs (a28bdda2), solver's meat + Veilhound numbers (a662063e), snails wander
  when thirsty (desiccation deaths ~0.01-0.02 per snail-hour; Wrysk "keep the snails"), healing paid from
  reserve only.

## Perf levers identified, none started (2026-11-23)
- Sim: warm_beacons 2.9 ms; births serial + a 60 ms spike; windows prelude 2.2 ms; act lane tails; a field job
  20-30 ms spike every 10 ticks (in one of 4 jobs, not FaunaField); a per-block animal id list (kills 5
  full-roster scans).
- Water CPU-side: scatter/mirror around the GPU leg; snapshot copy 29-36 ms on the sim thread x 3-5.5 per s.
- Compile time: AMD iGPU sun pipeline 34 of ~55 s cold; a 4K re-time needs a quiet GPU and CPU.

## Experiment branches kept for reference (no worktree; none to merge)
glider-act 7296a249 (net loss), water-restore 8bacafaa (no gain), rb-tick-post-2 4590ab8f (no gain at speed 1),
rb-pack-3-p32 (diagnostic only), shredder-food 16db9e0e (backfired), vh-sleep 271d8b76 (probe),
bw-crowns 5d2c24e8 (superseded by bw-cover).
