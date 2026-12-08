# SIM-3X: the world at 3x, the 60 pictures/s push, labd (state at 2026-12-07 17:20)
Study: design/7_Research/sim-3x-structural-2026-12-02.md. Worker rules: /build/cubarium-tools/
(cargo-slot.sh, slot-mirror.sh, brief-wave-common.md). Workers commit every step.

## Decided, not shipped (never park these)
- CARD TIME (Wrysk 12-07, furious: "who thought 3 hours of tying up the gpu with one-off runs like this
  was acceptable?"): before ANY GPU job state its total card time (all shards, re-runs); over a few
  minutes = fix the slowness first; no whole render check from me until it takes minutes. My RENDER-PAR
  measurement used ~1 h 40 min against a stated 30-40: told Wrysk. Never estimate cold passes low.
- RENDER CHECK: merged render-par 5373ac405 + render-fast d66b9d8e6 (no shader debug info, tests' own
  driver + wgpu pipeline caches under ~/.cache/cubarium-test-shaders, several at once, 4 flakes fixed,
  submit.py prints card time). Warm ~6-8 card min on the 5090 (extrapolated), cold ~58. Wrysk 12-07
  "sure accept": 6-10 min warm, only on merges touching the renderer. Never run it cold without saying.
  Left: indep tests for the cache-save rule (`superseded`), instance flags, setup-script env,
  render_threads; nothing measured warm on vesper/wardian; pipelines on first use (structural, not now).
- 60 PICTURES/S PUSH (Wrysk: work proportional to change, assets resident on the GPU; "care more abotu
  overall optimization of the game generally"). RULES: presenter CPU ms/picture + stage timers from
  `hosted_pace --view game`, game class (chrt -o 0), never GPU time alone; desktop load swings 20-30 %.
  Captures: light.antialiasing = four_samples, log must say "the sun is traced in hardware from now on",
  never pinned to the 5090.
  MERGED today: fruit bunches + fixes + indep tests; fine-pass frame reuse + cap knob
  (CUBARIUM_FINE_ENTRIES) + 13 indep tests + shadow fix; fine-move be677d48b (cover walk keeps rows, runs
  on helper threads: walk 3.0-3.2 -> 0.8-1.4 ms, fine prep 4.5 -> 2.2-3.9 ms orbiting; stills identical).
  NOW: presenter CPU still 16-20 ms a picture orbiting on a loaded desktop (thread p50 11-15 ms).
  NEXT: re-profile the presenter thread on main (what is the other 10 ms); TLAS per-use check is wgpu's
  validation, not a small fix. Indep test pass for fine-move (kept rows, partial upload, helper pool).
  Fine-pass untested: tile-mask replay, life tips swap, wind over a kept frame, device-level cap.
  Cap raised to 65,536 (Wrysk "yes raise it to 65k", 266fa51d9). 8 indep tests + refresh fix bcaff1161.
  Suite failures from bellwing-life all fixed (367c96292 mine, d2a346cd9 bird thread); suite not re-run.
  EXTENSION installed at 266fa51d9 (lacks only the refresh one-liner). Rebuild: `python3
  scripts/app-ext-remote.py submit HEAD` -> `lab wait` -> `install <out dir>`; refuses while the app runs.
- SIM TICK. Old probe world no longer loads (fauna schema 103). New: /build/scratch/PROBE-WORLD/
  world5-day12 (young: ~1,200 animals, 16 bellwings). Timing resubmits itself when the
  bird thread's 60-day run frees eidolon (shell bksoauirl) -> /build/scratch/PROBE-WORLD/tick2/table.txt. Old world:
  275 ms/tick, sensing 104 ms unprofiled. Need a mature world before profiling sensing.
- WRYSK'S SAVES: World 5 saves do not load on main; "maybe just play world 6". Never write to originals.
- NOTED FOR LATER (Wrysk): UI scale; default AA rerun with FXAA/SMAA/FSR. Unasked looks, one at a time:
  mint band sprigs, thin stonecushion, glowcap crosses, moss far view, lively sheen; still-sight x0.7;
  lanternjaw give-up 60 s halved.
- 3x SPEED (<= 16.67 ms/tick). Unfixed: hunter waypoint rebuild 8-13 ms, wrap_join corner roll. Bunch
  gaps: a bunch starts only if its own vine can pay; leftover nectar by face count; give-up offer ignores
  handful > 1. Parked: decide-spread 0ceb8b94f, decide-cost 8b184b9dc (worktree DECIDE-COST to remove).
- LABD: other threads landed the submit gate, stuck watch and card-hold refusal (24c8382b6).
  WRYSK TO DO: restart labd (archive fix: remote cards still fail ~24 texture tests); delete old labd
  folders on eidolon + vesper (`cd ~/cubarium-train/lab && chmod -R u+w trees target artifacts jobs
  rustup cargo; rm -rf trees target artifacts jobs rustup cargo`; my rm was permission-blocked, never work
  around). ASKED 12-07: enforce timeout_h on vesper? Left: 4 old failures in test_needs_independent.py.
- Left, small: far plain-tile vines lack the drift; ~17 % identical vine re-bakes; orthographic capture
  binds the vine cap; emitter glow; HURRIED never clears; set_option half-apply.
- Pod system for the rimling: MOVED to the rimling+skewgaze thread cubarium-bb (Wrysk 12-07 gave it both species).

## Pinned by Wrysk 12-03 (do NOT start until they raise graphics performance or ask)
Smooth-mode flicker: animal outlines, ledge edges, terrace-edge crawl on pull-back. Map:
art/gen/runs/sunmap-stale-2026-12-02/smooth-mode-flicker-map.png.

## Parked, do not merge
water-facts 5ae2e1717; sim3x-physio 495a53a34; gc-convert; field-probe.
