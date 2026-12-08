# Working policy

The one home for Cubarium's project working rules, for every agent. Quotes with dates are the owner's own
words. Model routing, effort, briefs and "workers never wait" live in `~/.claude/CLAUDE.md`; AGENTS.md holds
the always-on rules (canon, Veilhound name, `art/`, plain-game check, windows).

## The development build

- Run the latest development checkout with its normal assets, never art or executables from `captures/`
  release copies. Rebuild and restart after relevant checks when shipping changes. Keep an accurate build ID,
  but do not use it to justify keeping an old program. Expose usable new behaviour through ordinary
  development controls; ecological balance is not a gate for access to features.
- Ecological failures are evidence for iteration, never a reason to hide a feature. Git is the recovery; no
  production-release gates. Never hide ecological decline behind a healthy process, audits or frame rate.
- **Worlds and snapshots are disposable.** Reset, redeploy and delete run output without asking. Restarts
  keep the world and need no go: stop a live world with SIGTERM (it saves first), never `kill -9`.
- History lives in Git commits and tags; old captures, experiment data and frozen binaries are not
  deliverables. Clean task-owned temporary files at the end; ask before generating over 1 GiB more. Cleanup
  of existing data needs explicit scope; never erase the repository or unrelated user files.

## Fast iteration

Wrysk, 2026-09-16: "a zero stakes art project ... little pixels wiggling around on a screen for me to watch".
Iteration speed is priority one. Clean code, fast and dirty process.

- **Tests check that a function works**: the smallest thing, a few frames at most. **Never bake tuned numbers
  into a test** (a default, a current ratio, population or score, a verdict on today's defaults): check the
  mechanism on hand-built inputs against whatever the config says. No pinned hashes, no provenance /
  migration / regression suites, no test past a few hundred ticks; a wanted long run is an
  `#[ignore = "study: run by name"]`. `.config/nextest.toml` flags any test over 2 s.
- **Run only the crate you touched**; the integrator runs the full suite once at merge.
- **The commit message is the report.** No evidence tables or report files unless Wrysk asks.
- **Astra review rounds are opt-in** (Wrysk's say-so or a standing go). The brief says read-only, no edits or
  commits (codex-lane runs under `danger-full-access`), findings ranked by severity with evidence. A research
  job may write `design/7_Research/astra-<topic>-<date>.md`.
- Ecology training tooling (`cubarium-search`) stays in the workspace and may be rewritten as the ecology
  changes.

## Builds

- **Agent builds are gentle** (Wrysk, 2026-10-10: "can our rust builds maybe not run at like -j 32?"). Cargo
  hooks from `scripts/host/install-cargo-hooks.sh` set `jobs = 4` and run rustc and tests at idle priority
  (`~/.local/bin/rustc-gentle`, `run-gentle`) whenever `CLAUDECODE`, `CODEX_*` or `LABD_TASK` is set. Never
  pass a larger `-j`.
- **Every agent cargo build or test goes through labd**, never a raw `cargo` from the session shell:
  `/build/cubarium-tools/cargo-slot.sh cargo <...>` (a `lab quick` wrapper; it sends CPU-only work to eidolon
  first) or `lab quick -- CMD...`. Merge checks: `scripts/merge-checks/submit.py`.
- Dev builds carry line tables only (`[profile.dev] debug = "line-tables-only"`).

## Build drive and worktrees

Cargo targets live on the btrfs build drive at `/build`. Each tree's `target` is a symlink to its own subvolume
`/build/targets/cubarium/<main | worktree-name>`; labd's cache is `/build/labd`.

- **New worktrees go in `/build/cubarium-worktrees/<label>`**, never beside the checkout in `~/wryskware`.
- **Seed its target with `scripts/seed-target.sh <worktree> [--from <tree>]`** (an instant snapshot;
  `scripts/host/migrate-target-subvol.sh` converts an old non-subvolume target). **Never
  `cp -a target <worktree>/target`** (two trees then share one target) and never `git worktree move` one.
- **Remove it with `scripts/remove-worktree.sh <worktree> [--force]`**, never a bare `git worktree remove`.
- **Delete every worktree as soon as it is done**: merged, parked, a probe once read, a Codex tree, a labd
  slot (Wrysk, 2026-10-31: "we need to be deleting worktrees!"). A branch keeps the work; never keep a tree
  "for later timing". The parent says which trees it kept and why; `.keep-worktree` protects one. Untracked
  files worth keeping go to `/archive/keep/<project>/<YYYY-MM-DD>-<topic>/` first; the rest is trash.
- Measure space with `btrfs filesystem usage /build` (`du -x` misses subvolumes). The nightly
  `build-cache-sweep.timer` (`scripts/host/sweep-build-cache.sh`) is only a backstop; its deletes run with
  `ionice -c 2 -n 7` in `background-build.slice`, which builds no longer use.
- Scratch goes in `/build/scratch/<label>/`, deleted at merge; never `/tmp` (it is RAM).

## Jobs go through labd

Every sim, test, build, capture and study runs through `scripts/lab/lab` (`design/lab-daemon.md`,
`scripts/lab/README.md`).
- **The one rule for a job (2026-12-07).** Copy `scripts/lab/templates/job.toml` (or `capture-job.toml`,
  `timing-job.toml`), fill `tree` (a committed worktree), `files` (inputs outside the tree), `argv`,
  `threads`, `mem_gb`, `est_h`, and `gpu = true` + `vram_gb` if it opens a device. Run `lab submit job.toml`.
  It prints the job id on the first line, then where and when the job will start, or it refuses and says
  what to change: change that and submit again (`lab submit --dry-run` asks without submitting). Put the
  job id and the placement line in your hand-back.
- **labd refuses a job only one machine can run** (`local_only`, a literal `cwd` or local paths, `hosts`,
  a named card, a memory ask only the desktop meets), and a cache-pinned (`l3`) task too wide to ever start.
  Only a timing job (`timing`, `same_host`) names a host or card. Anything else that truly needs one machine
  says `confine = "allow"` and `why = "<reason>"`; never add that just to get past the refusal. Wrysk,
  2026-10-28: "jobs should be pinned by resource requirements, not by hostname"; 2026-12-07: "STOP
  CONFINING JOBS TO A SINGLE MACHINE". A job's script is an input: list it in `files` and run
  `$LAB_FILES/<name>`, never a literal `/build` or `/home` path.
- **labd refuses a whole-machine timing that would wait over `[lab] timing_wait_max_h` (1 h) for its host.**
  The refusal says who holds the host and for how long: submit later, name the free host it names, or
  accept the wait with `wait = "allow"`.
- **What the daemon owns:** pinned commits, one build per (commit, arch) in a snapshot tree, placement across
  the desktop, eidolon, wardian, vesper, space-puter and approved EC2, preflight, tripwires, liveness and
  `DONE`. A task that waits gets a `stuck` event
  at `[lab] stuck_after_min` (30, 120, 360 minutes); at the first one labd lifts a named card or host pin
  from a non-timing job by itself (`widened`).
- **A running job is watched too (2026-12-07).** labd writes `overrun` when a running task passes 2x and 5x
  its expected time, `idle` when it uses almost no CPU or holds a card it is not using (15 and 60 minutes),
  and `test-failed` the first time a running test job logs a failure; `lab status` shows them and
  `lab wait --job` returns on them. Whoever submitted the job reads its log then and cancels it if the rest
  no longer matters. A test job never holds a card for a whole-workspace suite or for more than an hour:
  `lab submit` refuses both; device tests go in their own job (`-p <crate> --lib --tests`, or
  `scripts/merge-checks/submit.py`), the rest with `gpu = false`.
- **Workers** write the spec and hand it back, or submit it when their brief says so. They never launch
  `systemd-run`, `setsid`, `nohup`, `run-study.py` batches or `ab.py` runs themselves, and never wait on a
  job. Codex and Gemini workers submit builds only (Wrysk, 2026-12-07).
- **Knowing a job is stuck or done:** in a Claude session the `labd-watch` mod records each submitted job
  and tells the submitting agent, or its parent session, when it is stuck or has ended (`/labd` lists them).
  Otherwise the parent keeps one waiter: `lab wait --job ID` (exit 0 done, 2 failed, 3 on a `stuck`,
  `overrun`, `idle` or `test-failed` event; it takes a unique prefix) or `lab wait --any-new --no-quick`.
  `lab status` shows whole ids, each pending task's waited time and its reason.
- **Quick jobs:** a check of minutes goes through `lab quick [--name N] [--threads T] [--mem-gb G] -- CMD...`
  (or `quick = true`). It runs in the caller's tree and is killed at `[lab] quick_timeout_min` (15). A check
  with `est_h` at most 2 stuck behind long studies may take `preempt = true` and a higher `priority`
  (`lab priority JOB N --preempt` once queued); never long studies.
- **EC2:** each launch needs Wrysk's go, given as `lab approve ec2 ID --max-hours H --max-usd D`; labd tears
  the host down when the queue drains.
- **A/B checks** (main against a branch) are a lab `ab` job, never a hand-written chain. Each arm names its
  tree; `expect` (the keys the parameter diff must show) and `expect_metric` (the early identical-results
  tripwire at `early_minute`) guard it. Ecology A/Bs fork from the saved-start library (below).
- labd's host budgets set threads and memory. Training and parameter search keep their wall-time and episode
  limits; the voxel episode trainer is capped at 16 workers.

### Cache placement for simulations

Keep each multithreaded simulation instance within one shared L3 group; separate instances of one batch may
use different groups. Never rely on the scheduler for this.
A one-instance task asks `l3 = true` (at most 12 threads on the desktop). A batch launcher inside a job pins
each child, not itself, with `scripts/run-study.py --slot N -- <headless command...>` on the execution host
(`--list` shows the topology), and sizes each pool to its group. Independent episode training is exempt.

### GPU cards

**Ask for a card, never name one** (Wrysk, 2026-12-06: "they shouldnt even be asking for a specific card..
the jobs should just be assigned. thats the whole point of labd"). `gpu = true` (plus `vram_gb`, the peak)
asks for any card: labd gives the first that can run it now (the 5090 when free, else the 5080 under its
rules, else vesper's 3080 Ti or wardian's 3070), never one the owner is using. Through `cargo-slot.sh` a GPU
command sets no `SLOT_GPU`. Never set `MESA_VK_DEVICE_SELECT` yourself.
- **Only timings and benches name a card** (exclusive on the 5090: `gpu = "5090"`, `SLOT_GPU=5090`), or a job
  needing one card's feature (ray tracing, VRAM size). Small jobs may share with `gpu_share = true`.
- **The 5080 is Wrysk's display card.** labd uses it only while `/build/cubarium-tools/allow-5080` exists and
  the Godot app is closed: headless stills and captures at <= 1440p and GPU unit tests. **Never a timing.**
  Never experimental GPU paths, 4K free-camera runs or VRAM-stress studies. A watchdog kills a task below
  1.5 GiB free; labd requeues it on any open card up to `[lab] watchdog_requeues` (2) times (never a timing),
  then `lab revive JOB` runs it again. Other GPU processes (vLLM, ComfyUI) are never stopped.
- Restarting `labd.service` leaves running tasks running; compare `lab status` before and after.

## Lean orchestration

- **Fresh workers from a handoff, never resumed.** Wrysk, 2026-10-26: "we dont
  want to waste cold cache reads resuming long context workers. almost no reason
  to every do that instead of a proper handoff". A finished worker's handback is
  the compaction; the next package goes to a fresh worker briefed from it.
- **Briefs by pointer.** A brief names the review item or design section and states the decisions made; it
  does not restate them. Shared worker rules: `/build/cubarium-tools/brief-wave-common.md`.
- **Returns capped at about 40 lines**: commits, the numbers that changed a decision, defects with evidence.
- **Effort** follows `~/.claude/CLAUDE.md`. Tests for meaningful behaviour changes come from a separate pass
  (`~/.claude/CLAUDE.md` "Tests").
- **The integrator reads skeletons and diff stats, not source.** Reading a whole file into the top-level
  context is the most expensive single act.

## Ledgers and tasks

Two layers with different content (Wrysk, 2026-12-08: "one affects the game itself, the other is a different
layer entirely"). Never mix them.

**Working ledgers: the working layer, local.** `.claude/ledgers/<topic>.md`, gitignored, not indexed. A thread's
memory across compactions and new threads: sessions and workers, branches and jobs in flight, scratch paths,
Wrysk's one-off answers to task questions, the facts current work depends on, next steps. The SessionStart hook
(`.claude/helpers/ledgers.sh`) prints every ledger touched in the last 3 days from the main checkout (worktree
sessions included) and names the task files.
- Update it whenever a decision, branch, job or open question changes, and before handing off.
- Prune on every update: delete merged branches, answered questions, finished jobs, superseded facts. State now,
  not history: at most 60 lines and 6000 bytes, lines under 160 characters. Delete the ledger when its work is done.

**Game tasks: the game layer, in git.** `design/tasks/<area>.md`, tracked and indexed by Lore. What the game itself
still has to get: changes to the game decided but not shipped, and plan items. One to three lines each: what,
who decided and when (Wrysk + date, or a D-entry), status, and the design doc that holds the detail. No session
names, job ids, branches or scratch paths: those are ledger state.
- **An item goes here** when it must outlive the thread, or another checkout or a future thread needs it.
  Everything else stays in the ledger.
- Remove an item when it ships (name the commit in the commit message) or Wrysk drops it.
- Commit once per turn that changed it, alone, by explicit path:
  `git commit -m "tasks(<area>): <what changed>" -- design/tasks/<area>.md`.
- Nothing here binds: decisions go through `design/0_Canon/`.
- Detail lives in design docs. A plan or design longer than about 3 lines goes to a design doc
  (`design/<topic>-plan-YYYY-MM-DD.md` or the topic's existing doc); the task line points to it.
- Parked or pinned game work ("not now", "don't start until I raise it") gets its own design doc headed
  `PARKED (Wrysk, date): <the condition>` and one line in `design/parked.md`, not a task line.
- Measurements and findings other work will cite go to a handoff in `design/handoffs/`.
- Lasting game-design direction from Wrysk goes to `design/direction.md`, in their words. A one-off answer to a
  task question ("yes raise it to 65k") is ledger state. Wrysk, 2026-12-08, on such quotes: "these are all random
  esotera. idk why they even get recorded".
- Tooling work (labd, hooks, agent workflow) is not the game: its state stays in ledgers, its durable plans in its
  own design docs (`design/lab-daemon.md`).

Memories hold rules, never task state.

## Art direction

`design/art-direction/Cubarium_Art_Direction_v0.1.md` is the art direction. Every brief touching the
presenter, the GPU renderer, palettes, glyphs, organism bodies or motion cites it; agents implement it and
make no taste calls. The voxel autotile presenter and interim glyphs are dev mode (stage 1) and stay available
as a diagnostic. A package needing a look the document does not cover stops and asks, shipping an interim
glyph named as interim. Assets are AI-generated and selected by Wrysk; workers never generate production art
on their own.

## Verification runs

Wrysk, 2026-10-04: "we absolutely cannot be doing multi-hour runs without doing pause or checking in or
reevaluating." Target: one ecological change answered in under 30 minutes.

- **Check t = 0 first.** If the founding state already decides the question (no root water, zero growth,
  stay-or-go numbers out of band), don't run.
- **Seed count and run length are the agent's call per test** (Wrysk, 2026-10-26: "really depends whats
  being tested so its up to the agent how long it thinks"). Run as short as answers the question; stop a
  seed once its verdict is settled; use several seeds when the verdict rests on a spread (single-seed end
  numbers are noise). `voxel_census` may default to 6 h, so pass the hours.
- **A long run needs a stated reason**: a slow clock the edit touches (lifespan, seed banks, dead wood).
  Long runs are soaks (8 seeds x 8 h on eidolon, overnight or per merge batch) and never block an edit.
- **Ecology checks fork from grown saves** (Wrysk, 2026-10-28: "go with A"). Both arms load the same library
  save of main (about 4 h and 12 h old, several seeds), run 1-3 h, and read rates and fluxes against a
  measured noise band: the `ab` kind's `start_library = { ages = [240, 720] }` (`lab library` lists saves).
  Generational questions are projected from rates and confirmed by the overnight soak of main. Founding and
  world-shape changes start fresh. 12 h count differences between 2 seeds are A/A noise (±30-50 %).
- **Every run is staged**: a checkpoint each segment; it can be paused, resumed and branched. A scripted
  liveness check after every load and after the first short segment checks that animals move and eat, each
  mechanism under test fires (nonzero counters) and the ledgers conserve; if it fails, the run stops and
  reports. Read the first segments before continuing; stop arms that are clearly out.
- **Pick the map for the question.** Small maps suit plant and grazing questions; predators
  need larger ones.

## Ecology and simulation code

- **The plain-game check** binds every design, brief and merge; its full text is in AGENTS.md. Put the plain
  one-line model at the top of every brief.
- **Tune the whole ecosystem together.** Search work is bounded: measure throughput before choosing a budget;
  never an unbounded parameter search, never predators tuned against a frozen ecology alone.
- **Every number is a knob** (Wrysk, 2026-10-01: "gotta be thinking of every magic number as like a tunable
  knob"). Every ecological number is a named, serde-visible config field with a doc comment (unit, meaning)
  and a row in its crate's registry table (`cubarium_voxel::registry`; the coverage test fails without one).
  No inline literals or new `const`s for them; only pure numerics (tolerances, epsilons) stay `const`. Give
  plausible defaults, never tuned to today's ecology. Regenerate with
  `cargo run -p cubarium-voxel-sim --example params -- --write design/parameters.md`. A user-configurable knob
  gets a row in `design/backlog.md`. Never ask Wrysk to pick a constant: ship a default, note the alternative.
- **A new knob is not a new save format.** Saves carry each layer's config by field name
  (`cubarium_voxel::savedoc`): a missing knob takes its default, an unknown one is dropped with a note. Only a
  change to the state's layout or to what a field means bumps `SCHEMA` (and refuses older saves).
- **Changing a default: saves follow** (Wrysk, 2026-11-30: "yes existing saves take new
  defaults"). A save stores its whole config, so it holds the old default as if someone had
  chosen it. When you change a knob's default, add the old value to its registry row,
  `.retired(&[old])` for a scalar or `.retired_at(&["element"], &[old])` for a wildcard
  (one display key per wildcard, integer literals for integer knobs). Run
  `cargo run -p cubarium-voxel-sim --example params -- --write design/parameters.md`
  to refresh both the Markdown and `crates/cubarium-voxel-sim/params/defaults.txt`.
  Each layer's tests flag changed defaults until the record is refreshed and ask whether
  saves should follow. A save holding a retired value then loads at the new
  default, one stderr line per knob moved (`old -> new`), applied the way a live change of
  that knob is; any other saved value is kept, and so is anything a map file or config TOML
  names. A value someone set to exactly the old default moves too. Only knobs a loaded layer
  can take changed and that are not rescaled with the voxel may list retired defaults; a
  default whose saves should keep the old value (a structural knob) gets no entry.
- **Balance through roles** (Wrysk, 2026-10-05: "something should be thiving that eats them because theyre so
  abundant. this idea should go for everything"). When a stock grows or shrinks unchecked, ask what would
  thrive on it, whether that role exists, and why it isn't answering (breeds too slowly, can't find the food,
  wrong diet, no diet switching or breeding faster when fed). Fix the behaviour or add the role; rates come
  last. An abstract regulator (crowding, density death, caps) ships only as an off-by-default switch. A new
  organism is pitched by its job first, then several alien takes; the look is Wrysk's. Every ecology report
  names the unchecked stocks and the answering role; every ecology brief restates this.
- **Shape the situation, don't script the behaviour** (Wrysk, 2026-10-08: "we really need to stop "telling
  them what to do" and construct situations which naturally push towards the desired behaviour").
  - A wanted behaviour comes from a world that makes it pay. If animals never have to move to eat, the food
    is too abundant or too even: fix supply, regrowth and layout (roles first), not the animal.
  - Never reward or score a behaviour. Score outcomes (survival, condition, energy, breeding, stock balance);
    movement shares, pace, bonuses for bites, kills or births are diagnostics only.
  - Fix an absurd world model at the world, not with a rule patch. Each rule is a plausible response to what
    the animal senses; tuning one so a score looks right is telling it what to do. Rule bugs (stuck bodies,
    wrong perception, lying readouts) come first.
  - Colonists' choices and temperament follow the same rule; every training, ecology or colony-behaviour
    brief restates it.
- **ECS write discipline** (Wrysk, 2026-10-19: "why i kept suggesting ecs, cuz it woulda forced us to better
  organize write access"). Per-body sim code (rules, births, colonists' jobs) reads a frozen view plus its own
  body, returns its own writes as values, and pushes cross-body or shared effects as claims applied in a short
  serial pass in body order. Results never depend on the thread count. No rule takes `&mut Fauna`.
- **Fast hashing on the sim path** (Wrysk, 2026-09-22: "anywhere thats in the game/sim path, we should optimize
  for speed in hashmaps"). Maps and sets in sim, voxel, flora, fauna, core, search and per-tick host code use
  `rustc_hash::FxHashMap` / `FxHashSet`, never std SipHash. Prefer dense per-cell arrays where the key is a
  cell index.

## No unsafe code (hard rule)

Wrysk, 2026-10-08: "NO unsafe code allowed in the repo without my approval. external library code excluded."

- No `unsafe` block, fn or impl and no raw-pointer tricks in shipped code unless Wrysk approved that specific
  use; use safe wrapper crates, and ask before any new FFI need. The workspace sets `unsafe_code = "forbid"`
  (`Cargo.toml`); an approved use gets a narrow `allow` in its one module, only the FFI call in the block,
  with a `// SAFETY:` invariant.
- A third-party crate's internal `unsafe` is outside the rule (do raise licence obligations). Debug-only tools
  that never ship may use it (2026-10-26).
- **Approved uses, each exactly that scope:**
  - `crates/cubarium-godot/src/lib.rs`: the one `unsafe impl ExtensionLibrary` gdext requires (2026-10-08).
  - `crates/cubarium-gpu/src/pipeline_cache.rs`: only `Device::create_pipeline_cache` handing a saved blob
    back (2026-10-12, "i approve caching with the unsafe call").
  - `crates/cubarium-gpu/src/rtx_token.rs`: the single `wgpu::ExperimentalFeatures::enabled()` call for ray
    queries, behind a switch, with an app setting to turn it off and fallback to the march (2026-10-20).
  - `crates/cubarium-gpu/src/handoff_vk.rs`: the Vulkan external-memory frame handoff into Godot, CPU path
    kept as fallback (2026-10-24, "we should definitely be doing that").
- Every brief touching Rust restates this rule.
