# Working policy

The working rules beyond the always-loaded page, [AGENTS.md](AGENTS.md). Each says what Wrysk wants and why, so
that you can judge the case it did not foresee; AGENTS.md says what to do when a rule fits badly. Commands, paths
and tools are in [WORKING_REFERENCE.md](WORKING_REFERENCE.md). Model choice, effort and briefs for workers are in
`~/.claude/CLAUDE.md`. Read the sections for the work in front of you.

## Merge and iterate

Cubarium is a personal project, made to be watched and played. Speed of iteration comes first: clean code, light
process.

- Merge a branch to main once it builds and its tests pass. Say what it does and what failed, then start the
  next round. Study results steer the next round; they are not merge gates. Wrysk says so when something should
  not merge.
- Fix forward. When a merged default misbehaves, diagnose it and fix it. Do not offer reverts, kill switches,
  stopgaps or per-machine workarounds. An ecological failure is evidence for the next round and never a reason to
  hide a feature; a healthy frame rate does not excuse an ecology in decline.
- Wrysk is the only player. App defaults show them the new thing, new behaviour is reachable through ordinary
  controls, and ecological balance is not a condition for access to a feature.
- For work on how the game looks and feels, the test is Wrysk playing it. Merge, rebuild the app extension, and
  tell them it is ready. Keep automated checks to what stops a crash or a broken build, then fix from their list.
- Build toward the end state. Skip in-between steps and do not polish code the next stage deletes.
- A target Wrysk gives is to be reached. State it in their terms, against the baseline they meant. A sweep goes on
  until it brackets the target; then take the lowest value that meets it. If the target cannot be reached, say so
  and why, and do not present the best miss as the pick.
- When Wrysk calls a world number unrealistic, ship a budgeted first value as the default at once. A search may
  refine it later.
- Test worlds, snapshots and run output are disposable: reset, redeploy and delete them without asking. Ask before
  generating more than 1 GiB of new data. History lives in git; old captures and frozen binaries are not
  deliverables.
- No code for old versions: no load-time converter, compatibility branch or fallback whose only purpose is an
  older world. A change old worlds cannot follow says so, and a new world is founded. A one-off conversion is
  fine as a cheap throwaway script outside the game. Tell Wrysk how a change alters save size, or that it does not.

## Fast iteration

- A test checks that a function works: the smallest setup, a few frames, nothing stepped past a few hundred
  ticks. A long run someone wants is an `#[ignore = "study: run by name"]`. `.config/nextest.toml` flags any test
  over 2 s.
- Tests check mechanisms on hand-built inputs, against values read from the config. They do not pin tuned
  numbers (a default, a ratio, a population, a score) or hashes of worlds and configs: those change with every
  retune and then block merges for nothing. Comparing two runs with each other is fine.
- Nothing has to be identical: not bits, not pixels, not tick-by-tick behaviour. The same seed should give the
  same kind of behaviour and statistics, and the mass and energy ledgers must close. An exact comparison is a
  diagnostic a worker may use; it is not a requirement, a merge gate or a reason to pick the more complex design.
  A change to what an animal is meant to do is still told to Wrysk.
- Run only the crate you touched, and run it once. The integrator runs the full suite once at merge.
- A meaningful behaviour change gets an independent test pass (`~/.claude/CLAUDE.md` "Tests").
- The commit message is the report. No evidence tables or report files unless Wrysk asks.

## Workers and other sessions

- Workers implement; design and look decisions stay with the parent and Wrysk. A brief gives the plain one-line
  model of the thing, the decisions already made and what is left to the worker, and it points at files instead
  of retyping them. A worker reports an ambiguity instead of settling it. The shared worker sheet is
  `/build/cubarium-tools/brief-wave-common.md`.
- Before merging, read the worker's diff and its list of deviations against what Wrysk asked for, and look at the
  pictures yourself. A reasoned deviation from Wrysk's mechanism is still a deviation: ask, or redo it their way.
- Anything a worker would wait on for more than a few minutes is a labd job. The worker writes the spec and hands
  back, or submits it when the brief says so. The parent waits, then briefs a fresh worker from the hand-back; a
  finished or cold worker is not resumed, because resuming re-reads its whole context.
- A return is about 40 lines: the commits, the numbers that changed a decision, the defects with their evidence.
- When several of Wrysk's answers change the same area, brief one worker for the batch.
- A review by a second model (Astra, Gemini) is opt-in, on Wrysk's say-so or a standing go. It is read-only, and
  its verdict steers the next round; it is not a gate. A research job may write
  `design/7_Research/<model>-<topic>-<date>.md`.
- Feedback on routing applies to the next dispatch. A running worker is not stopped in order to reroute it.
- Sessions can message each other. Do your own task with your own workers, rather than handing pieces of it to
  another thread. Message another session to tell it something it needs to know (you are about to edit a file it
  uses), to give it a result it is waiting for, or when Wrysk asks you to pass something on or to get it to do
  something.

## Notes

Notes hold the state now, never the conversation. Write them at stopping points: when a discussion has settled,
before you hand off, before you stop. Do not write after each message and do not quote the exchange. Delete what
is finished.

- **Working notes** for your thread: `.claude/ledgers/<topic>.md` in the main checkout (local, not in git). They
  hold what is in flight (branches, jobs, workers), what waits on whom, Wrysk's answers to task questions, the
  facts the work depends on, and the next steps. Keep one to about 60 lines and delete it when the work is done.
  The session-start hook lists the ledgers, so a new or compacted session can find its own.
- **Game work that must outlive your thread**: one to three lines in `design/tasks/<area>.md` (in git) with what
  it is, its status, and the design document that holds the detail. This covers changes decided but not shipped,
  plan items, and parked work with the condition for picking it up. Remove the line when the work ships or Wrysk
  drops it, and commit the file by itself (`tasks(<area>): what changed`). No session names, job ids or branches
  go there, and nothing in it binds.
- **A design decision** goes into the design document for its topic (`design/README.md` is the map, and Lore
  finds the rest). Where no document covers the topic, use the plan or design document your work follows; if
  there is none, start a short document named for the topic. Write the decision in a few lines of plain words, at
  the strength Wrysk gave it: an idea stays an idea and a leaning a leaning. Keep a short quote only where
  Wrysk's wording carries the point. Leave out who was offered which option, remarks about how agents work, and
  one-off answers to task questions (those are working notes). A decision lives with its topic: there is no
  general log of decisions, and none is to be started.
- **`design/direction.md` is frozen.** It is a dated log of Wrysk's direction that grew too large, and it is to be
  split into the topic documents. Read the relevant section before design or look work, since much standing
  direction is still only there. Add nothing to it.
- **Detail** longer than a few lines is a design document (`design/<topic>-plan-YYYY-MM-DD.md` or the topic's
  existing one). Measurements other work will cite are a handoff in `design/handoffs/`. Long descriptions of
  deferred features are in `design/backlog.md`.
- **Memory** holds how to work with Wrysk and facts about their machines and worlds. It does not hold task state,
  game design, or anything true only for today, such as a remark about quota or a busy machine.
- Tooling work (labd, hooks, agent workflow) is not the game: its plans live in its own design documents, such as
  `design/lab-daemon.md`.

## Jobs go through labd

Every build, test, sim, capture, study and timing runs through labd, so that nobody coordinates the machines from
memory and nothing outside its accounting loads the desktop. How to write and submit a job: WORKING_REFERENCE.md
"Jobs (labd)".

- A job needs a use. Before you submit, requeue or report on one, name the decision its result changes, and check
  that its input (world, save, scene) can answer it. A cancelled or stuck job is a prompt to ask whether it is
  still needed.
- A job says what it needs, and labd picks the machine and the card. When `lab submit` refuses a spec, fix what it
  names. `confine = "allow"` is for a job that truly needs one machine, with its reason.
- CPU work goes to eidolon first, which keeps the desktop's cores free for its cards. Work that needs no card does
  not wait on one, and a busy 5090 is no reason to wait: there are other cards.
- Workers write the spec and hand it back, or submit it when the brief says so. Codex and Gemini workers submit
  builds only. Nobody starts `systemd-run`, `setsid`, `nohup`, `run-study.py` batches or `ab.py` runs by hand.
- Whoever submitted a job watches it and acts when it is stuck, overrunning, idle or failing. A follow-up that
  depends on a job needs that watch in place before the session goes idle.

## Verification runs

Aim to answer one ecological change in under 30 minutes. Long runs have hidden broken setups for hours, and most
verdicts are clear within an hour or two.

- Look first. What changes on screen matters more than a long ecology run, so validate with short runs and
  pictures.
- Check t = 0. If the founding state already decides the question (no root water, zero growth, numbers out of
  band), do not run.
- Predict before you run. Do the whole-web budget first (production per stock, who eats it, Wrysk's target
  abundances; `design/webmodel/README.md`), give each change a predicted number, and check gain against loss
  before merging. Probe a mechanism in minutes on hand-built inputs; a behaviour change gets its predicted number
  from a short probe on the real sim, because the budget model has no space in it.
- Seed count and run length are your call for each test: as short as answers the question, with several seeds
  when the verdict rests on a spread. A single seed's end count is noise, and 12 h counts differ by 30 to 50 %
  between seeds. Pass the hours to `voxel_census`, which may default to 6. Stop a seed once its verdict is settled.
- A long run needs a reason, such as a slow clock the change touches (lifespan, seed banks, dead wood). In a
  series, each branch gets short checks; after the set has merged, plan one long probe on the merged tip that
  answers all of them. A run of several days waits for Wrysk to ask.
- Ecology checks fork from grown saves. Both arms load the same library save of main (about 4 h and 12 h old,
  several seeds), run 1 to 3 h, and are read on rates and fluxes against a measured noise band. Founding and
  world-shape changes start fresh. An arm that changes a rate or a capacity is founded under its own config or
  run to steady state, and a falling stock is compared with a no-consumer control before the consumer gets the
  credit. Colony tests start from a matured world.
- Each arm is built from its own checkout, and the comparison fails unless the binaries differ.
- Every run is staged, with a checkpoint each segment, so it can be paused, resumed and branched. After each load
  and after the first segment, a scripted liveness check confirms that animals move and eat, that the mechanism
  under test fires, and that the ledgers conserve. Read the first segments before continuing, and stop arms that
  are clearly out.
- Pick the map for the question. Small maps suit plant and grazing questions; predators need larger ones. A
  Veilhound pack first hunts around minute 200, so its A/Bs need at least 4 h of sim time.
- Decide on readouts that separate early (rates, fluxes, stores) rather than on population counts. When the
  optimum will move anyway, settle on a value. Before you report balance numbers, check whether they rest on a
  change that is decided but not yet shipped (`design/tasks/ecology.md`).
- Profile before speed work. A performance lane starts with a critical-path profile of a real save, and each
  package gets a short timing before the next builds on it. When a measurement contradicts the plan, stop
  dispatching, profile again and tell Wrysk. On a shared machine, show a speed change by counts (items, calls,
  bytes, cells) and name the timing job that will confirm it.

## Ecology and simulation code

- **Tune the whole ecosystem together.** Search work is bounded: measure throughput before choosing a budget. No
  unbounded parameter search, and no predators tuned against a frozen ecology.
- **Every number is a knob.** Each ecological number is a named, serde-visible config field with a doc comment
  (unit, meaning) and a row in its crate's registry table (`cubarium_voxel::registry`; the coverage test fails
  without one). Only pure numerics (tolerances, epsilons) stay `const`. Give plausible defaults, not ones tuned to
  today's ecology. Do not ask Wrysk to pick a constant: ship a default and note the alternative.
- **A new knob is not a new save format.** Saves carry each layer's config by field name
  (`cubarium_voxel::savedoc`): a missing knob takes its default, and an unknown one is dropped with a note. Only a
  change to the state's layout, or to what a field means, bumps `SCHEMA`.
- **Changing a default: saves follow.** A save stores its whole config, so it holds the old default as if someone
  had chosen it. When you change a knob's default, add the old value to its registry row (`.retired(&[old])`, or
  `.retired_at(&["element"], &[old])` for a wildcard) and regenerate the parameter table (WORKING_REFERENCE.md
  "Tools"); each layer's tests flag a changed default until you do. A save holding a retired value then loads at
  the new default. A structural knob whose saves should keep the old value gets no entry.
- **Balance through roles.** When a stock grows or shrinks unchecked, ask what would thrive on it, whether that
  role exists, and why it is not answering (it breeds too slowly, cannot find the food, has the wrong diet). Fix
  the behaviour or add the role; rates come last. An abstract regulator (crowding, density death, caps) ships
  only as a switch that is off by default. A new organism is pitched by its job first, and its look is Wrysk's.
  An ecology report names the unchecked stocks and the role that should answer them.
- **Shape the situation, don't script the behaviour.** A wanted behaviour comes from a world that makes it pay.
  If animals never have to move to eat, fix supply, regrowth and layout, not the animal. Score outcomes
  (survival, condition, energy, breeding, stock balance) and never a behaviour; movement shares and bonuses for
  bites or kills are diagnostics. Fix an absurd world at the world, not with a rule patch, and fix rule bugs
  first (stuck bodies, wrong perception, readouts that lie). Colonists' choices and temperament follow the same
  idea.
- **Nothing leaves the world.** The map is the whole world. Surplus animals stay on it and end by the deaths the
  sim already has, and mass is conserved.
- **Write discipline.** Per-body sim code (rules, births, colonists' jobs) reads a frozen view plus its own body,
  returns its own writes as values, and pushes shared effects as claims applied in a short serial pass in body
  order, so that results never depend on the thread count. No rule takes `&mut Fauna`.
- **Fast hashing on the sim path.** Maps and sets in sim, voxel, flora, fauna, core, search and per-tick host code
  use `rustc_hash::FxHashMap` and `FxHashSet`. Prefer dense per-cell arrays where the key is a cell index.
- A Veilhound pack question starts from how wolves do it in the wild
  (`design/7_Research/veilhound-wolf-reference-2026-12-05.md`); give Wrysk the wolf answer first, then options
  that follow it. Other species start from their own Earth analogue.
- In a sim profile, report the bellwing rows (their count and their share of FaunaStep). Bellwings decide every
  0.05 s, and a swarm could make that cost matter.

## Renderer, app and interface

- The renderer is wgpu (`crates/cubarium-gpu`). The CPU renderer stays a PNG diagnostic and gets no parity work.
- A render performance or memory change ships when nobody could see the difference; put the numbers in the merge
  note. Bring Wrysk only visible changes: a shape or colour shift, a style change, shimmer, pops.
- A frame-rate claim needs the app measured with the sim running, not GPU time alone (WORKING_REFERENCE.md
  "Renderer").
- The normal display stays free of analytical UI. Diagnostics belong in explicit tools, captures and logs.
- Interface work follows `design/ui/design-language.md`; update it when Wrysk changes something. Mock-ups are
  local HTML pages, checked with headless Chrome before Wrysk sees them.

## Art direction

`design/art-direction/Cubarium_Art_Direction_v0.1.md` is the art direction. Briefs that touch the presenter, the
renderer, palettes, glyphs, organism bodies or motion cite it; agents implement it and make no taste calls.

- When work needs a look the art direction does not cover, ask Wrysk with the options side by side (an HTML page
  or a labelled sheet), one or two questions at a time. Meanwhile ship a placeholder named as interim.
- When a look moves to its next stage (a model, a variant, a sprite), the picture Wrysk reacted to is the
  reference. Change only what they named.
- Image and 3D generators produce; they do not direct, judge or run rounds. Production art is generated on
  Wrysk's direction and chosen by Wrysk.
- The voxel autotile presenter and the interim glyphs are the dev mode, and stay available as a diagnostic.

## No unsafe code

No `unsafe` block, fn or impl and no raw-pointer tricks in shipped code unless Wrysk approved that specific use.
Use safe wrapper crates, and ask before any new FFI need. The workspace sets `unsafe_code = "forbid"`
(`Cargo.toml`). An approved use gets a narrow `allow` in its one module, with only the FFI call in the block and a
`// SAFETY:` invariant. A third-party crate's internals are outside this (do raise licence obligations), and so
are debug-only tools that never ship.

Approved uses, each exactly that scope:
- `crates/cubarium-godot/src/lib.rs`: the one `unsafe impl ExtensionLibrary` that gdext requires.
- `crates/cubarium-gpu/src/pipeline_cache.rs`: only `Device::create_pipeline_cache` handing a saved blob back.
- `crates/cubarium-gpu/src/rtx_token.rs`: the single `wgpu::ExperimentalFeatures::enabled()` call for ray queries,
  behind a switch, with an app setting to turn it off and fall back to the march.
- `crates/cubarium-gpu/src/handoff_vk.rs`: the Vulkan external-memory frame handoff into Godot, with the CPU path
  kept as the fallback.
