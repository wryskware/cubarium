---
status: open
date: 2026-10-15
owner: Opus (medium), worktree `.claude/worktrees/hound-wound`, branch `hound-wound`
---

# HOUND-WOUND: a badly kicked Veilhound starts no new hunt until it heals

## Rules

Read `design/handoffs/behaviour-ai-worker-rules-2026-10-12.md` first (the 2026-10-12 rules hold).
- Make the worktree from main (`git worktree add .claude/worktrees/hound-wound -b hound-wound
  main`), then seed its `target/` with `cp -a --reflink=auto` from the main checkout's. -j 8 or
  lower.
- No tool call over 5 minutes; wrap long commands in `timeout 270`. Never wrap
  `scripts/lab/lab` in `timeout`. Never wait on or poll a job: submit the rerun, make sure its
  outputs and a `DONE` marker land on their own, and hand back.
- Never write "chorister" except where code needs the identifier. The animal is the Veilhound.
- Heuristics read only senses and the body's own state. Shape the situation; never reward a
  behaviour. Tests never pin tuned numbers. Every number is a serde knob with a registry row.
- Leave `.claude/worktrees/hound-kicks` alone (its probe binary is still in use).

## Why

Wrysk, 2026-10-15: "yeah lets do B" (doc `design/behaviour-ai-2026-10-11.md`, the "A kicked
hound stops hunting" bullet under "Calves and family movement"). HOUND-KICKS (main 3cf0f8de,
`design/handoffs/hound-kicks-2026-10-15.md`) found hounds kicked dead at 1.4 a world-year
against topic 8's 0.2–0.5. Where the den sits by the family's beds, a hungry hound lunges at a
calf, takes one kick (wound ~0.35), gives up, then lingers at the edge of the guard's reach and
takes more kicks. Wounded hounds kept starting new tests: the wound check runs only for
committed chases (`tactics.rs` `give_up` ~L926, used at ~L1809).

**His call:** a badly wounded hound starts no new hunt until it heals, and backs away from
the kicker. On the cube: a kicked hound limps off and lies up while the pack carries on.

## What exists

- `crates/cubarium-voxel-fauna/src/tactics.rs`: `Tactics` (~L61; `give_up_wound` 0.34 in
  `VEILHOUND` ~L355), tests begin ~L1937, `commit` ~L2063, `start_give_up` ~L2105, `rest_off`
  ~L2129 (it retreats `retreat_m` from `gave_up_at`, where the target stood), `keep_clear`.
- Healing: `predation.wound_heal_per_s` (0.5 per half hour, `knobs.rs` ~L134). One kick
  (~0.35) falls back under 0.34 within about a minute, so "until it heals" can't mean "under
  `give_up_wound`".
- Rerun spec to copy: `config/scenarios/calves/hound-kicks/rerun-edge.toml`.

## Do

1. **No new hunt while wounded.** At or over a threshold, a hound starts no test and no
   commit, on any prey. It may hunt again only once its wound has healed under a lower resume
   threshold (two knobs, `serde` fields with doc comments and registry rows). Pick the
   defaults and say why in hound terms, for example "a one-kick hound lies up about N minutes".
   It still feeds at its pack's kills and carcasses, rests, and provisions pups. Only starting
   a hunt is barred. Say what a starving wounded hound does, and why.
2. **Back away from the kicker.** After a give-up, the retreat goes away from the kicker
   that hurt it, or the nearest sensed kicker, not from where the target stood. Then it rests.
3. **Tests** (mechanism, thresholds read from config, no tuned numbers):
   - a hound at the no-hunt threshold, sensing a lone calf worth committing to, starts no test
     and no commit; just under the resume threshold, it does;
   - a hound between the two thresholds stays barred while it heals down (hysteresis);
   - after a give-up beside a kicker, its distance to the kicker grows over the next samples.
4. **Rerun:** copy `rerun-edge.toml` to `config/scenarios/calves/hound-wound/rerun-wound.toml`,
   with arm `wound`, your branch's commit as the binary, and seeds 1–8. Seed 4's save loads
   since RESERVE-DUST (main ca81e138). Submit it and hand back.

## Boundaries

- No change to kick strength, wound sizes, healing rate, the loftstrider's defence, or how far
  hounds keep clear of a guarding family (that is option A, not chosen).
- Don't merge (the parent merges). EC2 never. Commit explicit paths, never -a. Trailers:
  `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>` and
  `Claude-Session: https://claude.ai/code/session_01BCL2219aartFBspT73Nfbh`.

## Return (at most 35 lines)

The rule (file:line), the two knobs with their defaults and reasons, what a starving wounded
hound does, the retreat change, test names and results, the rerun job id, where outputs and
DONE land, the read command (`python3 -I scripts/studies/calf-roam-read.py --worlds
runs/lab/<id>`), commits, departures.
