---
status: open
date: 2026-10-15
owner: Opus (high), worktree `.claude/worktrees/hound-kicks`, branch `hound-kicks`
---

# HOUND-KICKS: why the pack keeps fighting the loftstrider family until its grown hounds die

## Rules

Read `design/handoffs/behaviour-ai-worker-rules-2026-10-12.md` first (the 2026-10-12 rules hold).
- Make the worktree from main (`git worktree add .claude/worktrees/hound-kicks -b hound-kicks
  main`), then seed its `target/` with `cp -a --reflink=auto` from the main checkout's. -j 8 or
  lower.
- No tool call over 5 minutes; wrap long commands in `timeout 270`. Never wrap
  `scripts/lab/lab` in `timeout`. Never wait on or poll a job: submit the runs, make sure the
  outputs and a `DONE` marker land on their own, and hand back.
- Never write "chorister" except where code needs the identifier (columns, `Founder::Chorister`).
  The animal is the Veilhound, in prose, file names and commit messages too.
- Heuristics read only senses. Shape the situation; never score or reward a behaviour.
- Another worker (RESERVE-DUST) is fixing reserve rounding in `step.rs`/`snapshot.rs`; the
  ecology thread is on LS-MESA. Keep out of their code.

## Why

Topic 8 (`design/behaviour-ai-2026-10-11.md` §0 row 8) targets a hound kicked dead about once in
a few years (0.2–0.5 per world-year; a world-year is 10 h) and a standoff every 1–2 h that
usually ends with the pack giving up. CALF-ROAM (4 arms × 7 wide worlds × 4 h, 28 world-h per
arm, binary 368d2eda) read 1.4–2.5 hounds kicked dead per world-year, 3–12× the target:
- **Seed 2 lost every grown hound in every arm.** In arm base
  (`runs/lab/1015-112648-calf-roam-arm-base-s1-2--3ba5/batch-task/batch/base/s2/vitals/life.csv`)
  hounds 108–111 die `killed_by_loftstrider` at m268, 293, 307, 333, and four pups (born m217)
  are left. They were hungry (min fullness 0.07–0.57, 0–1 meals), and the family was awake.
  Kicks landed went 0 → 17 over m250–340. That world's family beds as near as 3.4 m from the den.
- Outside seed 2: base 0 in 24 world-h, arms a/b/c 2/2/3.
- "Standoffs" read 8–11 per world-h, but the column (`hound_give_ups`, `tactics.rs`
  `start_give_up` ~L2071 and `test_step` ~L2183) counts every hound's break-off on any prey, so
  topic 8's standoff rate can't be read from it.

Earlier: VH-FEED-KICK (a2c7cb4f) read 2 hounds dead in 8 × 2 h. Since these runs, main gained
VH-PUPS 48d79e5c (one feeding return feeds several pups) and LIFESPAN dc762c5b.

## What exists

- Hound tactics: `crates/cubarium-voxel-fauna/src/tactics.rs` (test, commit, chase, give up,
  shun, rest-off). Pack bookkeeping and pup provisioning: `pack.rs`. Kicks: doc §3.3 and
  `step.rs` (search `kick`). Wounds, `Lame`: doc §3.2.
- All CALF-ROAM job ids: `runs/calf-roam-chain/arm-jobs-r2.txt`. Read:
  `python3 -I scripts/studies/calf-roam-read.py --worlds <job dirs>` (seed 4 is missing in every
  arm: its save fails to load, RESERVE-DUST's bug).
- Settled saves (m240, schema 89): `runs/lab/1015-080850-calf-roam-saves-s*-*/batch-task/batch/
  settle/s*/run/ckpt/m000240`. Arm specs: `config/scenarios/calves/calf-roam/arm-base.toml.in`.

## Do

1. **Diagnose seed 2** from the outputs and the code: why the hungry pack keeps re-engaging a
   family that is kicking its members, what a wounded or lame hound does, whether the give-up
   and shun rules fire, and what hunger and the pups change. Use a short probe if the outputs
   can't answer it (under 5 min, or detached through labd). Say how sure you are.
2. **A standoff readout:** a census column (or columns) counting pack hunts on loftstriders
   that end with the pack giving up, counted once per hunt, not per hound. Add a test of the
   counting mechanism (no tuned numbers). Make `calf-roam-read.py` print it per world-h beside
   the target.
3. **The fix depends on the cause.**
   - A plain bug (a rule that should end the fight never fires): fix it, with a test.
   - A design choice (how much risk a hungry pack takes, how wounds feed into giving up): don't
     build it. Write 2–3 options in plain words, with what each would change on the cube and the
     predicted hound deaths per world-year, and hand back.
4. **Rerun on your branch:** arm base (calves placed, 4 h) from the m240 saves of seeds 1–3 and
   5–8, as the CALF-ROAM arm specs do but on your branch's binary. It reads the new standoff
   column and whether VH-PUPS changed seed 2. Submit it and hand back with job ids.

## Boundaries

- No change to kick strength, wound sizes, the loftstrider's defence, plant growth, or
  defaults outside the cause you fix. A tactics change that is a design choice waits for the
  parent.
- Don't merge (the parent merges). EC2 never. Commit explicit paths, never -a. Trailers:
  `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>` and
  `Claude-Session: https://claude.ai/code/session_01BCL2219aartFBspT73Nfbh`.

## Return (at most 40 lines)

The seed-2 account with evidence (file:line, rows, minutes), the cause and how sure you are, a
fix (file:line, test) or the options, the standoff column and its test, the rerun's job ids,
where outputs and DONE land, the exact read command, commits, departures.
