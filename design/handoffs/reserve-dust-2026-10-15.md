---
status: open
date: 2026-10-15
owner: Opus (medium), worktree `.claude/worktrees/reserve-dust`, branch `reserve-dust`
---

# RESERVE-DUST: rounding can leave a reserve a hair below zero, and the save then won't load

## Rules

Read `design/handoffs/behaviour-ai-worker-rules-2026-10-12.md` first (the 2026-10-12 rules hold).
- Make the worktree from main (`git worktree add .claude/worktrees/reserve-dust -b reserve-dust
  main`), then seed its `target/` with `cp -a --reflink=auto` from the main checkout's. -j 8 or
  lower.
- No tool call over 5 minutes; wrap long commands in `timeout 270`. Never wrap
  `scripts/lab/lab` in `timeout`. Quick lane only (`quick = true`, `hosts = ["desktop"]`, `cwd`
  set, under 15 minutes). Never wait on or poll a job.
- Never write "chorister" except where code needs the identifier. The animal is the Veilhound.
- The ecology thread works in fauna code too (now LS-MESA: physics, routes, placement). Keep
  your diff small and local to the reserve arithmetic and the snapshot check.

## Why

Four CALF-ROAM arm runs died at load, all on seed 4's settled save:
`runs/lab/1015-112648-calf-roam-arm-a-s3-4-r2-3edf/batch-task/batch/a/s4/err.log`:
"fauna: invalid voxel fauna snapshot — animal #318's reserve is -0.000000000021712496065659476,
not a finite nonnegative stock". The save is
`runs/lab/1015-080850-calf-roam-saves-s3-4-17e2/batch-task/batch/settle/s4/run/ckpt/m000240`
(written by main c507ad00; fauna schema 89). The sim wrote a value its own load refuses, so
any staged run can die this way.

## What exists

- The load check: `crates/cubarium-voxel-fauna/src/snapshot.rs` `validate` (L344–530; the
  reserve at ~L351–362).
- Writes that lower a reserve: `step.rs` `take_from_reserve` (~L604, `a.reserve -= organic`;
  callers gestate, whelp, lay, `pack.rs` `pass_reserve`, and `nurse.rs` ~L254, which splits one
  `give` across several young by `room / rooms`); `step.rs` ~L545 `Budget::upkeep(&mut
  a.reserve, …)`; `step.rs` ~L1462 `build_from(&mut a.reserve, …)`. Check for any others.

## Do

1. Find the path that made #318's reserve negative (its species and state are in the save;
   read the fauna.bin without the check, or reason from the arithmetic). Say what you found and
   how sure you are.
2. Fix it at the source so rounding can never take a reserve below zero, with every stock
   still conserved exactly (whatever isn't taken stays where it was and is booked as such).
   Guard the other lowering paths the same way if they can do it too.
3. Make the load treat rounding dust as zero: a negative stock within a tiny tolerance of
   zero (scaled to the animal, a named const with a doc comment; this is float dust, not an
   ecological number) loads as 0. A clearly negative stock is still refused.
4. Tests (mechanism, no tuned numbers): a split ration that rounds past the reserve leaves it
   at or above zero with the books balanced; the load takes a dust negative as 0 and still
   refuses a real negative.
5. Prove the seed-4 save now loads: one short `voxel_census` run from it with `load=` (a few
   world-minutes, `timeout 270`) on your build.

## Boundaries

- No change to behaviour, rates, defaults or the schema version.
- Don't merge (the parent merges). EC2 never. Commit explicit paths, never -a. Trailers:
  `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>` and
  `Claude-Session: https://claude.ai/code/session_01BCL2219aartFBspT73Nfbh`.

## Return (at most 30 lines)

The cause (path, file:line, evidence), the fix (file:line), the tolerance and why, test names and
results, the seed-4 load result, commits, departures.
