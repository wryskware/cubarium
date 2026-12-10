---
design_status: evidence
---

# labd: a second job of the same commit on one machine waits for the first job's whole run

Hand-off from the drone HUD thread, 2026-12-10. Wrysk asked for this to become its own topic so the fault
gets fixed (card 20261210-8cby5). Nothing here is fixed yet.

## What happened

Three long `command` jobs were submitted within one second from one worktree at commit cd5fe1e9e
(`/build/scratch/OPENING-WORLD/grow-job-{4,6,23}.toml`: 12 threads, `l3 = true`, `mem_gb = 10`, `est_h = 12`):

| Job | Placed | What it did |
|---|---|---|
| 1210-102519-opening-world-seed-4-76fb | eidolon g0 | built and ran normally from 10:25 |
| 1210-102519-opening-world-seed-6-8478 | eidolon g1 | **never started its command in 3 hours** |
| 1210-102520-opening-world-seed-23-e68d | vesper g0 | built and ran normally from 10:25 |

For the whole three hours `lab status` showed the seed 6 task as `running`, `up 3.0h`, with the same placement
reason as the others. It held 12 threads, one L3 group and 10 GB of eidolon in labd's books. No `stuck` or
`idle` event came, and the labd-watch mod reported nothing. I found it only because its outputs folder at
home stayed empty.

## Evidence (read on eidolon at 13:25, before the cancel)

- The job's run folder held only empty `stdout.log` and `stderr.log`, both dated 10:25; `.lab/run/wrap.log`
  was empty.
- Processes: seed 4's `snaprun.py` (pid 3526433) with its `grow.sh` child and a `cubarium-world` at 556 % CPU;
  seed 6's `snaprun.py` (pid 3527527, 10 879 s old) with **no child** and 0 % CPU.
- Both `snaprun.py` command lines named the same commit and `--trees /build/cubarium-lab/tools/../trees`,
  so both used the per-commit tree `trees/cd5fe1e9ee5637a8`.
- After the three jobs were cancelled (13:26), the shared targets' holder records read:
  - `/build/cubarium-lab/target/.labd-holder.json`: pid 3526433, since 1796927123 (10:25:23, seed 4);
  - `/build/cubarium-lab/target-2/.labd-holder.json`: pid 3527527, since 1796938012 (13:26:52, seed 6).
  So seed 6 took the second shared target only when seed 4 was killed, 10 889 s after seed 4 took the first.
  It was not waiting for a free target: `target-2` was free all along.

## My reading (not proved)

The second job waited on something the first job holds for its whole command and that is keyed by the
commit's tree, not by the target: most likely the exclusive per-tree lock in
`scripts/lab/labkit/snaprun.py` (`tree_lock`, line 264; the header says the build and the seeding run "under
the tree's lock"). Whoever takes this should confirm which lock it was by reading the order of locks in
`snaprun.py` between `tree_lock` and the target hold (`HOLD_LOCK`, line 416, `shared_targets`, line 466), or
by reproducing with two five-minute jobs of one commit on one host.

A second worry, separate from the cause: labd counts a task that is waiting inside its wrapper as running.
The existing comment at `snaprun.py:466` records an earlier case of the same kind (a long run held eidolon's
only shared target for about five hours and every other job waited), which was answered by adding a second
target, not by making the wait visible.

## What a fix should give (for the taker to design)

1. Two jobs of one commit on one machine both run, when the machine has the threads and a free target.
2. A task whose wrapper is waiting (for a tree, a target or a lease) says so in `lab status` with what it
   waits for and who holds it, and does not count as running: its threads and memory are not held, or the
   scheduler does not place it there until the thing is free.
3. A task that has used no CPU and written nothing for a long time raises the `idle` or `stuck` event that
   labd-watch already passes on.

## To reproduce cheaply

Submit two copies of a `command` job from one worktree, each `sleep 240` after a trivial cargo build, pinned
to one host with two free L3 groups; watch whether the second starts before the first ends.

## Files

- `scripts/lab/labkit/snaprun.py` (locks, leases, shared targets), `scripts/lab/labkit/daemon.py` (task
  state, mirror), `scripts/lab/README.md`, `design/lab-daemon.md`, tests in `scripts/lab/tests/` and
  `scripts/lab/test_lab.py`.
- The job specs and script: `/build/scratch/OPENING-WORLD/grow-job-4.toml`, `grow-job-6.toml`, `grow.sh`
  (kept for now; scratch, so copy what you need).
- The thread note `.claude/ledgers/labd-fixes.md` belongs to an earlier labd thread ("jobs that sit unrun",
  2026-12-07) and may cover related ground.
