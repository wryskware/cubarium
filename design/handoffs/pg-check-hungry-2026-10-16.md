---
status: open
date: 2026-10-16
owner: Opus (medium), worktree `.claude/worktrees/pg-check-hungry`, branch `pg-check-hungry`
---

# PG-CHECK-HUNGRY: the PG paired check founds hungry packs, and can read a saved centre

## Rules

Read `design/handoffs/behaviour-ai-worker-rules-2026-10-12.md` first (the 2026-10-12 rules hold).
- Make the worktree from main (`git worktree add .claude/worktrees/pg-check-hungry -b
  pg-check-hungry main`), then seed its `target/` with `cp -a --reflink=auto` from the main
  checkout's `target/`. cargo at -j 8 or lower.
- **No tool call over 5 minutes.** Wrap long commands in `timeout 270`. Never wrap
  `scripts/lab/lab` in `timeout`. Never wait on, sleep on or poll a job. Launch anything longer
  detached, then hand back with what runs where and what is left.
- labd: a command job whose argv is a local path pins `hosts=["desktop"]`. Every job at 12
  threads or fewer.
- Never write "chorister" except where code needs the identifier (`chorister` is the
  Veilhound's code name). Say Veilhound in prose, file names and commit messages.
- Every number is a serde knob or a CLI option with a stated default. No `unsafe`. Tests never
  pin tuned numbers.
- Commit explicit paths, never `-a`. Trailers:
  `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>` and
  `Claude-Session: https://claude.ai/code/session_01BCL2219aartFBspT73Nfbh`. Don't merge.

## Why

PG-V3 (job `1016-155737-pg-v3-vh-744b`, spec `config/lab/specs/pg-v3-vh.toml`, main 45874f05)
is running. Its paired brain-vs-rules check (`crates/cubarium-search/src/es/voxel/two_layer/check.rs:552`,
`check`) founds fresh check worlds, where the Veilhound pack starts with the founding's own
(full) stores. In the 10-minute check every hound rests under both arms (gen 0: 12 seeds,
deaths 0/0, parked 1.00/1.00, idle 1.00/1.00, hungry 0.00), so the check can't see a single
hunting decision. It can't tell whether PG is learning or whether clone-driven hounds die when
hungry. VH-BRAIN-DEATHS (merged 45874f05) found that the hungry-only clone parked fed hounds
inside the loftstriders' guard reach and they were kicked to death; the reverse risk (hungry
hounds under the brain) is unread.

`two_layer_clone` already has the mechanism: `founded_fullness=` (list of fractions or `own`,
`parse_founded_fullness` / `founded_fullness_of`, `crates/cubarium-search/examples/two_layer_clone.rs`),
applied with `Fauna::set_reserve_fraction` and `Fauna::set_arrival_stomach` to the lineage's
founded bodies.

## Do

1. **Hungry checks.** Add `--check-founded-fullness LIST` to `voxel-live-train`
   (`crates/cubarium-search/src/main.rs` ~1106, the check fields; the check spec ~2346): the
   same list form as the clone's, split across the check seeds (seed i takes item i mod n), set
   on the learned lineage's founded bodies in both arms alike, so pairs stay matched. Unset
   means today's behaviour. Print each check seed's fullness in the check record.
2. **Read a saved centre.** The running job can't take the new flag. Give a way to run the
   same paired check (both arms, the same readouts the `# check` line and `checks.jsonl`
   carry) on a saved centre, for example the run's `run/run/centres/*.json` or its checkpoint,
   with the new fullness option. Use a `voxel-live-train` sub-mode, a small subcommand or an
   example, whichever is smallest and reuses `check`.
3. **Smoke it** on the clone itself (the PG-V3 centre at gen 0:
   `runs/lab/1016-143426-vh-brain-deaths-56e7/run/run/clone/chorister-two-layer.json`), with
   the run's world and ecology (`--world runs/reclone-v3-2026-10-15/inputs/config/desktop/terrarium-wide.toml`,
   `--ecology runs/reclone-v3-2026-10-15/inputs/config/training/pg-v3-vh-founding-2026-10-15.toml`)
   and kin file (`runs/pg-v3-vh-2026-10-15/inputs/pg-v3-vh-2026-10-15.toml`). Use 2 seeds at
   fullness 0.3, under 5 minutes or detached. Show that hungry hounds hunt in it (non-zero
   test/drive/feed shares, or diet entries). Report the brain-vs-rules deaths you see.
4. **Side question, report only:** the check line's `scenes brain/rules` is empty although the
   spec passes `--check-scene-seeds 101,102,103,104`. Say why in one or two lines (file:line).
   Fix it only if it is a plumbing slip, not a design gap.

## Boundaries

- No change to rules, senses, defaults, presets, the judge, the reward or the PG update.
- Don't touch the running job. EC2 never. Don't merge.

## Return (at most 40 lines)

What you added (file:line), the exact command to check a saved centre hungry, the smoke's
check line(s) and what they show, the scenes answer, the tests a separate pass should write,
commits, departures.
