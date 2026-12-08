# Sim speed, water, ecology, labd: working ledger (pruned 2026-11-23; full old text /archive/keep/cubarium/2026-11-23-ledgers/colony-sim.md)
Colony game, render and what is in flight today: colony-game.md. Merged detail is in git log.
HIS TARGETS: ≥60 fps 4K on the 5080 (~8 ms); VRAM ≤4 GB 1080p, 6-8 GB 4K; DLSS/FSR only for weak GPUs.
Game day = 2 h real. Fork A/Bs are read by sign agreement across pairs (noise band too tight for rare events).
GPU jobs: 5090 lane, gpu_share unless timing; labd doesn't see ComfyUI/Blender/vLLM on the card: check
`nvidia-smi --query-compute-apps=pid,name,used_memory --format=csv` before any timing or 4K job.

## State on main (all post-merge green as of cf08dfe8, 11-03)
- GPU water is the default (guard: agent env without CUBARIUM_GPU, or a test without opt-in → CPU; a labd GPU lane's
  card always wins). All 64-bit maths on u32 halves (no SHADER_INT64). W5 full sim t10: dry tick 46.5→32.8 ms, rain
  69.5→41.5. Rain costs +4.9 % a tick on the GPU water, so rain-into-the-ground is DROPPED (Wrysk 11-05).
- Plant step spread over its 40 ticks in 20 random-tile slices. Left costs: crowns reach index, column index,
  membership scan, beacon copies, W5 Propagate/SeedBank; vines on the slice-0 tick 140-180 ms (not sliced).
- Fauna shared maps stages 1-3 merged. Animals don't scale 2→12 threads (overlap contention ~40 %); GPU water
  freed ~13 ms for them. Not approved: all-1 s cadence (−30 % fauna). Bellwings stay at 0.05 s; report their cost
  in every profile (a 730-adult boom put the tick at 62 ms).
- Ecology defaults: care costs (a28bdda2), solver's meat + Veilhound numbers (a662063e), snails wander when thirsty
  (desiccation deaths appear ~0.01-0.02/snail-h: Wrysk "keep the snails"), healing paid from reserve only.
- wardian: World 3 (640x128x192) as screensaver on cf08dfe8. eidolon: no GPU lane (3070 gone), labd showed it DOWN
  on 11-23.

## Next perf levers (none started)
- In-app bench after GPU water + plant spread: running 11-23 (colony-game.md); decides render step 3 vs sim.
- Sim: warm_beacons 2.9 ms, births serial + 60 ms spike, windows prelude 2.2, act lane tails, field job 20-30 ms
  spike every 10 ticks (in one of 4 jobs, not FaunaField), per-block animal id list (kills 5 full-roster scans).
- Water CPU-side: scatter/mirror around the GPU leg; snapshot copy 29-36 ms on the sim thread × 3-5.5/s.
- Compile time: AMD iGPU sun pipeline 34 of ~55 s cold; 4K re-time needs a quiet GPU and CPU.

## Qs for Wrysk still open (one at a time; after colony-game.md's queue unless he asks)
- Food Book (https://claude.ai/artifact/M9NVmqgyBu7RVcqYoEMcaQ): his read, then bellwing eggs, capgnawer young.
- VH-CLOCK e6dd4f6f (branch vh-clock, held): merge only on his say. Wounded Veilhound at reserve 0 lies up for good.
- Bellwing feed-before-laying: decided 11-30, in work (ECO-BW, colony-game.md). Hostless lanternjaw young ALREADY scavenge free on main (checked 11-30: 33 of 38 alive at hour 12, 0 starved; grow 6x slower than riders; tests on branch eco-lj-young).
- Regurgitated meal shares the provision rate (rule Q). Snail young gap (8 h needs values out of band).
- Water card choice, noB2, 192-deep framing on wardian; raising the water still-threshold.
- labd advisor step 3 waits on his Q3 answer (design/labd-advisor-2026-10-28.md).

## Parked branches (kept, no worktree): glider-act 7296a249 (net loss), water-restore 8bacafaa (no gain),
rb-tick-post-2 4590ab8f (no gain at speed 1), rb-pack-3-p32 (diag only), shredder-food 16db9e0e (backfired),
vh-sleep 271d8b76 (probe), bw-crowns 5d2c24e8 (superseded by bw-cover).
