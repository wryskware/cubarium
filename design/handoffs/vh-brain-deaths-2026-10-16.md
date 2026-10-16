---
status: open
date: 2026-10-16
owner: Opus (high), worktree `.claude/worktrees/vh-brain-deaths`, branch `vh-brain-deaths`
---

# VH-BRAIN-DEATHS: why Veilhounds driven by their clone die within 2 minutes

## Rules

Read `design/handoffs/behaviour-ai-worker-rules-2026-10-12.md` first (the 2026-10-12 rules hold).
- Make the worktree from main (`git worktree add .claude/worktrees/vh-brain-deaths -b
  vh-brain-deaths main`), then seed its `target/` with `cp -a --reflink=auto` from the main
  checkout's `target/`. cargo at -j 8 or lower.
- **No tool call over 5 minutes.** Wrap long commands in `timeout 270`. Never wrap
  `scripts/lab/lab` in `timeout`. Never wait on, sleep on or poll a job. If a step needs a run
  longer than that, launch it detached (a labd job, or `setsid nohup` writing a `DONE` marker),
  then hand back with what runs where, where outputs land, and what is left.
- labd: a command job whose argv is a local path pins `hosts=["desktop"]`. Size every job at 12
  threads or fewer (a 14-thread job never starts on the desktop).
- Never write "chorister" except where code needs the identifier (`chorister` is the
  Veilhound's code name). Say Veilhound in prose, file names and commit messages.
- Heuristics read only senses. Every number is a serde knob with a registry row. No `unsafe`.
  Tests never pin tuned numbers.
- Commit explicit paths, never `-a`. Trailers:
  `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>` and
  `Claude-Session: https://claude.ai/code/session_01BCL2219aartFBspT73Nfbh`. Don't merge.

## What happened

The PG-V3 smoke (job `1016-140420-pg-v3-vh-smoke-0bb1`, spec
`config/lab/specs/pg-v3-vh-smoke.toml`, main ddef52a5) ran `voxel-live-train` on the wide preset
with the new Veilhound clone (`runs/lab/1015-214712-reclone-v3-vh-885a/run/run/clone/chorister-two-layer.json`).
Its paired checks (seed 21, 2 minutes, outputs in `runs/lab/1016-140420-pg-v3-vh-smoke-0bb1/run/run/checks.jsonl`
and `run/stdout.log`):

| arm | deaths of 4 | energy | intents held |
|---|---|---|---|
| rules | 0 | 3457 → 3455 | rest 100% |
| clone (gen 0) | 2 | 3457 → 1702 | give_up 49%, search 39%, rest 7%, feed 5% |
| clone (gen 1) | 1 | | give_up 62%, search 27%, den 7%, drive 4% |

Two suspected causes, possibly both:
1. **The clone never saw a fed hound.** RECLONE-V3 labelled with `founded_fullness=0.3` only
   (`crates/cubarium-search/examples/two_layer_clone.rs:110`, `:354`): a hungry pack in a
   prey-rich world. Held-out labels: feed 3749, give_up 799, test 342, drive 291, rest 240,
   search 76, stalk 6. The check's founded pack is fed and rests under the rules; the clone,
   off its training distribution, picks give_up and search.
2. **Something kills a hound within 2 minutes when it holds give_up or search with no hunt.**
   That's the bigger worry: no choice of intent should kill a healthy hound that fast. Suspects
   (not verified): HOUND-WOUND's retreat after any give-up (`retreat_from`,
   `crates/cubarium-voxel-fauna/src/tactics.rs:2241`, merged 5d7a713c) when there is no kicker
   or prey; the bottom (skill) layer steering an intent the rules never pair with this state
   (into deep water, off a drop); or a cost charged per tick of give_up.

## Do

1. **Find what kills them.** Reproduce the smoke's check (seed 21, 2 minutes, clone driving)
   in the smallest way that gives a per-body trace: death cause, intent, position, water depth,
   energy, wounds. Name the cause with evidence (file:line and trace lines).
2. **Fix it at the cause** if it is a rule, skill or plumbing bug: what an intent does when it
   has no subject, a death path that shouldn't exist. Keep fixes small. Get tests for any rule
   change from a separate test-writing pass by the parent; say what they should cover.
   - If the deaths come only from the clone being off its distribution (any intent the rules
     never pick here would kill a hound just as fast), still find what kills it. A hound
     that gives up when there's nothing to give up should do nothing harmful.
3. **Make the clone see fed hounds.** Let `two_layer_clone` label a mix of fullness (for
   example `founded_fullness=0.3,0.9` split across the train seeds, keeping the single-value
   form), so rest, den, search and stalk get labels. Re-run the Veilhound clone with the
   885a recipe (its argv is in `runs/lab/1015-214712-reclone-v3-vh-885a/.lab/run/launch.json`
   and `scripts/studies/reclone_v3_chain.sh`) on your branch's binary, then the PG smoke
   on that clone, chained in one detached labd job that writes `DONE`. Hand back.

## Boundaries

- No change to the judge, the PG update, the reward, or ecology defaults and presets (the
  ecology thread owns those). Rule fixes only where step 1 names a bug.
- EC2 never. Don't merge; the parent merges.

## Return (at most 40 lines)

The cause of death with evidence (file:line, trace lines), what you changed (file:line), what
tests the change needs, the clone change, job ids with what each runs and where `DONE` and
outputs land, the exact read commands (`python3 -I scripts/studies/clone_agreement_read.py
<old> <new>`; the smoke's `run/stdout.log` check lines), commits, departures.
