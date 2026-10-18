# HUNT-PROBE brief (2026-10-18)

## Why

PG-V3-HUNGRY (job 1016-204524-pg-v3-vh-hungry-9556, design/behaviour-ai-2026-10-11.md, "PG-V3's
training worlds were blind too") ran 118 generations with no learning, and even its hunting
generations carried no held-out signal. CHOICE-PROBE on the Veilhound clone found no headroom at
random forks. Only 7 of its 64 forks were hunting moments, and the spreads there were large
(5–117). The question now: **at a moment when a hungry hound is hunting, does any top-layer
choice beat the clone's past the noise floor?** If yes, the PG should be able to find it and the
problem is in the training; if no, the menu/bottom layer can't express a better hunt and the
problem is upstream.

## Deliverable

Branch `hunt-probe` in worktree `.claude/worktrees/hunt-probe` (from main). Two knobs on the
choice probe plus a lab spec. Commit with explicit paths; never merge, never push.

1. `ProbeKnobs.held_only: Vec<String>` (intent names; empty, the default = today's behaviour).
   The focal picker (`pick_focal`, crates/cubarium-search/src/es/voxel/probe/run.rs:91) only
   considers bodies of the lineage whose currently held intent is in the set. If none qualify,
   it behaves like the "no body decided" case: the trunk steps on and retries (run.rs:148-200).
   Parse names against `intent::menu_of(founder)` (crates/cubarium-voxel-fauna/src/intent.rs:192);
   an unknown name is an error at startup, never a silently empty filter.
2. `ProbeKnobs.fullness: Option<f64>` (None, the default = the save's stores). Right after a
   start is opened and the lineage installed (run.rs:~135-141), set the probed lineage's stores
   with `two_layer::check::set_lineage_fullness` (crates/cubarium-search/src/es/voxel/two_layer/check.rs:97)
   and print one `# start N: <name> stores set to <f> (<n> bodies)` line. Only the probed
   lineage changes.
3. If it is cheap: put the focal's chosen **subject** (prey id + species) in each fork line next
   to the trunk decision, and the rules' (teacher's) intent + subject for the same state if the
   probe can already query the teacher (`choice_probe_read.py --score teacher` suggests it reads a
   teacher score; check whether a teacher label exists at the fork). This feeds the owed readout
   "why the clone eats bellwings/seedporters where the rules take frondgrazers". If it is not
   cheap, don't build it; report what it would take.
4. `config/lab/specs/hunt-probe-vh.toml`, modelled on `config/lab/specs/choice-probe-vh.toml`:
   - binary: this branch's commit, `choice_probe` example (same `binary = {...}` form);
   - centre: `/home/wrysk/wryskware/cubarium/runs/lab/1016-143426-vh-brain-deaths-56e7/run/run/clone/chorister-two-layer.json`
     (the clone PG-V3 started from);
   - the same 8 CALF-ROAM m240 starts and kin file as choice-probe-vh.toml;
   - `fullness=0.3`, `held_only=search,stalk,test,drive,cut_off,intercept,encircle,harry,give_up`;
   - 12 forks a start (96 forks), `spacing_s=60`, `warmup_s=60`, horizons 10,30,120,300,600
     with every 8th fork long and `short_s=120`, perturb_sigmas 0.01,0.01, repeat_every 4;
   - threads 12, hosts ["desktop"], mem_gb 16, est_h from your smoke's ms/tick; done_marker
     `probe/DONE`; a header comment saying what it is and how to read it
     (`python3 -I scripts/studies/choice_probe_read.py <out>/probe [--by-situation]`).

## Tests (write these; they are the spec, don't weaken them)

- With `held_only` set, `pick_focal` never returns a body whose held intent is outside the set,
  and returns None when no living body of the lineage holds one.
- An unknown intent name in `held_only` fails at knob parse/startup with a message naming it.
- With `fullness = Some(f)`, every body of the probed lineage has fullness f right after the
  start opens, and another lineage's stores are untouched.
- Defaults (`held_only` empty, `fullness` None) leave fork picking as before: the existing probe
  tests pass unchanged.
- No test pins a tuned number (no default ratios, no expected verdicts).

## Constraints

- Never write "chorister" except as a code identifier (`Founder::Chorister`, `lineage=chorister`,
  file names that already exist). Prose, comments, commit messages and new file names say
  Veilhound.
- Every number is a serde knob; these two are probe knobs, document them in the doc-comment style
  of `ProbeKnobs`.
- No `unsafe`. cargo at `-j 8` or lower. No worktree or target under /tmp. Seed the worktree's
  `target/` from main's first (`cp -a --reflink=auto /home/wrysk/wryskware/cubarium/target
  .claude/worktrees/hunt-probe/`) so the build is incremental.
- **No tool call over 5 minutes, ever.** Wrap builds/tests in `timeout 270`. If one would run
  longer, launch it detached (`setsid nohup … &`, writing a DONE marker) and hand back; never
  wait, poll, sleep-loop or Monitor. Don't submit lab jobs; the parent does.
- Smoke (only if it fits in `timeout 270`): one start, 1 fork, horizons 10 s, held_only and
  fullness set. Show the fork line's held intent is in the set and the stores line printed.
  Report ms/tick.
- Commit with explicit paths, never `-a`, with the trailers
  `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>` and
  `Claude-Session: https://claude.ai/code/session_01BCL2219aartFBspT73Nfbh`.

## Decision authority

Yours: the code shape, where the filter sits, how the subject/teacher fields are named, whether
item 3 is cheap. Not yours: changing the clone, the menu, the horizons/noise-floor method, or
any ecology default.

## Return (≤40 lines)

Commit hash; the diff's file list; test names and their raw pass/fail output; smoke output lines
(fork held intent, stores line, ms/tick) or why no smoke; item 3 done or what it would take;
anything that surprised you, with file:line.
