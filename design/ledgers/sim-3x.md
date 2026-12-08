# SIM-3X: the world at 3x, the 60 pictures/s push, labd (state at 2026-12-08 05:50)
Study: design/7_Research/sim-3x-structural-2026-12-02.md. Worker rules: /build/cubarium-tools/
(cargo-slot.sh, slot-mirror.sh, brief-wave-common.md). Workers commit every step.

## Decided, not shipped (never park these)
- CARD TIME (Wrysk 12-07, furious about 3 h of card holds): before ANY GPU job state its total card time
  (all shards, re-runs); over a few minutes = fix the slowness first. Before any job, name the decision its
  result changes; none = don't run it (Wrysk 12-07 on a pointless tick timing).
- RENDER CHECK: render-par 5373ac405 + render-fast d66b9d8e6 merged. Warm ~6-8 card min on the 5090
  (extrapolated), cold ~58; Wrysk 12-07 "sure accept": 6-10 min warm, only on merges touching the renderer.
  Left: indep tests for the cache-save rule (`superseded`), instance flags, setup-script env,
  render_threads; nothing measured warm on vesper/wardian; pipelines on first use (structural, not now).
- 60 PICTURES/S PUSH (Wrysk: work proportional to change, assets resident on the GPU; "care more abotu
  overall optimization of the game generally"). RULES: presenter CPU ms/picture + stage timers from
  `hosted_pace --view game`, game class (chrt -o 0), never GPU time alone; desktop load swings 20-30 %.
  Captures: light.antialiasing = four_samples, log must say "the sun is traced in hardware from now on",
  never pinned to the 5090.
  NOW (pres-prof eb9b64826, day-12 world, shared 5090): presenter CPU 14.2-14.6 ms a picture after the
  fix (15.3-15.8 before); ~1.5 ms of that is hosted_pace's own picture copy the game never pays.
  Profile /build/scratch/PRES-PROF/profile.txt: no single big item left. World feed ~4 ms (glow 0.8-1.1,
  encoder finish 0.8, plant expansion 0.5, emit 0.45), fine prepare 3-3.7 on a move, submit ~3,
  vine select 2 on a move, animal mesh prepare ~1.3.
  GPU side: free_gpu_ms 14.4 a picture on the 5090 (orbit-tip1.json): pictures/s 47-56 is GPU + pacing,
  not only the presenter. IN FLIGHT: GPU-PROF (renderer-worker, worktree GPU-PROF, branch gpu-prof): GPU ms
  per pass, CPU/GPU overlap, fix non-proportional passes, look calls left to me. <= 25 card min.
  NEXT candidates, ranked: glow re-evaluated every picture (a LOOK call: ask Wrysk before slowing it);
  hosted_pace emulating the GPU handoff (tool honesty, mine to do); still-camera mesh cull cache (0.5);
  12-13 bind groups + 2-4 buffers made a picture (0.3); wgpu TLAS/indirect checks (0.7, library).
  Fine-pass untested: tile-mask replay, life tips swap, wind over a kept frame, cap other than default.
  EXTENSION installed at 5c3584f7f (another thread, 12-07 21:56): holds every merge above.
  Rebuild: `python3 scripts/app-ext-remote.py submit HEAD` -> `lab wait` -> `install <out dir>`.
- SIM TICK: no timing planned. The old probe world no longer loads; the day-12 world
  (/build/scratch/PROBE-WORLD/world5-day12) is too young to say anything. Time the tick only on a mature
  world on the new bellwing life, if Wrysk wants it (offered 12-07, not taken up).
- WRYSK'S SAVES: World 5 saves do not load on main. See memory: World 6 kept no longer loads either (12-08).
- NOTED FOR LATER (Wrysk): UI scale; default AA rerun with FXAA/SMAA/FSR. Unasked looks, one at a time:
  mint band sprigs, thin stonecushion, glowcap crosses, moss far view, lively sheen; still-sight x0.7;
  lanternjaw give-up 60 s halved.
- 3x SPEED (<= 16.67 ms/tick). Unfixed: hunter waypoint rebuild 8-13 ms, wrap_join corner roll. Bunch
  gaps: a bunch starts only if its own vine can pay; leftover nectar by face count; give-up offer ignores
  handful > 1.
- LABD: other threads own labd now (submit gate, stuck watch, card-hold refusal, requeue, stale target).
  WRYSK TO DO: delete old labd folders on eidolon + vesper (`cd ~/cubarium-train/lab && chmod -R u+w trees
  target artifacts jobs rustup cargo; rm -rf trees target artifacts jobs rustup cargo`; my rm was
  permission-blocked, never work around). ASKED 12-07: enforce timeout_h on vesper?
- Left, small: far plain-tile vines lack the drift; ~17 % identical vine re-bakes; orthographic capture
  binds the vine cap; HURRIED never clears; set_option half-apply.

## Moved out
- Parked by Wrysk: smooth-mode flicker -> design/parked-smooth-mode-flicker-2026-12-03.md.
- Unmerged reference branches -> design/parked-sim3x-branches-2026-12-08.md.
- Rimling pod system -> thread cubarium-bb.
