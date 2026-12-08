# labd: jobs that sit unrun (audit and fixes, 2026-12-07)

Wrysk's go (12-07): fix labd in code and build a Claude Code mod that delivers alerts; no periodic model
coordinator (a model only later, woken by `stuck` events, if still needed). Codex/Neon workers submit builds only.

## Done (12-07)
- LAB-GATE + LAB-SCHED merged to main as cda374372 (with independent tests), labd.service restarted on it,
  live queue checked. Worktrees and branches removed.
- `labd-watch` mod: /home/wrysk/wryskware/claude-mods/mods/labd-watch (commit c644c97, not pushed), installed
  user-wide.
- Instructions: WORKING_POLICY.md labd section (98b61c438), /build/cubarium-tools/brief-wave-common.md,
  memory notes.
- Audit reports kept: /build/scratch/labd-audit/opus-audit.md, /build/scratch/labd-audit/neon/neon-audit.md
  (delete once Wrysk has read them).

- LAB-OVERRUN merged 24c8382b6 (running-task overrun / idle / test-failed events, card gate), labd restarted;
  labd-watch 0.2.1 (claude-mods 9340061) delivers them and no longer records jobs from quoted text.
- First real `stuck` event fired 15:24 (sim-bench pinned to eidolon, a timing: not widened, as designed).

## Open
- 12-08 04:07 LABD-STALE merged c940f3b4f + labd restarted: remote cargo-test/tree jobs had built against another
  tree's crates (archive mtimes = commit time, shared target, cargo fresh by mtime). Now one tree at a time holds
  a shared target (.labd-hold.lock, through the whole command) and mtimes come from a per-file sha1 record
  (.labd-sources.json). Cost: different commits' jobs on one host run serially; a held-out job shows as running
  (may raise idle). Follow-up idea: release after the build (run from copied binaries). Older remote passes
  may have run stale code. First job per host rebuilds the workspace once.
- labd tests read the real machine's idle CPU: test_pause_independent (LaneStarvation) and
  test_reserve_spread (DesktopOnly) fail on main when the desktop is quiet (load ~11) and passed under
  load ~20. Came with the lab-idle merge (another session); needs a conftest switch like LABD_GPU_IN_USE.
- Watch the first real stuck/widened events and the mod's first real alerts; the mod's events path and the
  merged VRAM sum in gpuguard.py (double-count fix + lab-idle's default budget) have no test of their own.
- Known gaps, left as built: `lab wait --job` misses a stuck event written before it started; widening is
  tried once, at the first threshold; a cancelled job on an unreachable host not yet marked down can stay
  in aborting; `lab history --waits` shows no separate dependency class.
- Old scripts that read the LAST stdout line of `lab submit` as the id (scripts/terrain-*, founding-fast-b)
  and stored specs in config/lab/specs that pin `hosts` will fail or be refused if reused.
- cargo-slot.sh still deletes its output folder right after `lab cancel` (harmless now: labd finishes at once).
- 12-07 17:30 merged + labd restarted: `lab submit` refuses a whole-machine timing held > `[lab] timing_wait_max_h` (1 h), `wait = "allow"` accepts (189f930fa); a VRAM-watchdog-stopped task re-queues for any card, `[lab] watchdog_requeues` = 2, never timing/same_host (d7a8feaf5). Flaky under a full-suite run only: test_lab_overrun_independent WaitTests, test_ec2_sim preflight_only.
- 12-08 02:25 (seen by the rimling-skewgaze thread): a requeued render shard fails at resume: "labd-resume-nextest.toml:
  profile labd-resume inherits from an unknown profile render" (jobs 1208-021550-mc-rs-draw-render-1of4-b7e7, -2of4-49fe).
  The resume config must carry the repo's nextest profiles (or inherit default). Not fixed.
