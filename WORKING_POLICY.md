# Working policy — Wrysk's correction, 2026-09-13

This records the owner's explicit working preferences, not a new ecological design.
It overrides older agent-authored plans that assume indefinite retention, repeated
independent reviews, or a permanently pinned release workflow.

- The cube is a development display: run the latest development checkout with
  normal `assets/atelier`, not art or executables from `captures/` release copies.
  Rebuild/restart after relevant checks when shipping changes. Keep an accurate
  build ID, but do not use it to justify retaining an old program. Expose usable
  new behavior through ordinary development controls; ecological balance is not
  a gate for access to features on this development display.
- Source history belongs in Git commits and lightweight tags. Old captures,
  disposable experiment data, frozen binaries and redundant build caches are not
  archival deliverables. Use one normal build cache; clean task-owned temporary
  artifacts at the agreed end of the task. Ask before generating over1GiB more.
- Preserve uncommitted authored work before removing any worktree. Verify that a
  cleanup target is not needed by a live process. Existing-data cleanup still needs
  explicit scope; do not erase the repository, shim, or unrelated user files.
- World continuity is useful, not sacred. Wrysk reports that the current world has
  lost variety and vegetation and expects a fresh run. A requested reset must not
  be blocked by an agent-invented preservation requirement. Do not hide ecological
  decline behind a healthy process, passing numerical audits or smooth frame rate.

Wrysk subsequently authorized the cleanup and fresh-world deployment. Use
`./scripts/run-cube.sh` to rebuild the current checkout and launch normal assets;
stop the existing owner first. It does not silently erase state or auto-watch
source files. Old raw captures are deliberately discarded, not missing backups;
historical reports must not imply they can still be revalidated from local data.

## Development access and ecology — correction, 2026-09-14

Wrysk wants new features available to try as this young project evolves. Add
ordinary controls when an action should be explicit: apex spawning should offer
one or two predators at random locations and enable their complete lifecycle.
Do not require users to discover internal experimental policies before using
implemented features. Ecological failures are evidence for iteration, not a
reason to hide the feature. Preserve meaningful correctness checks and use Git
for recovery; do not invent production-release gates.

Tune the whole ecosystem together. The next research direction is fast headless
simulation with genetic search over ecological parameters, evaluated on
sustainability and variety across the world. Keep search work bounded and
measure throughput before selecting a compute budget; do not launch an
unbounded parameter search or tune predators against a frozen ecology alone.

## Fast iteration — correction, 2026-09-16

Wrysk: this is "a zero stakes art project ... little pixels wiggling around on a
screen for me to watch", closer to prototyping a game than to systems
engineering. Iteration speed is priority one. Clean code, fast and dirty process.

- **Tests check that a function works**: build the smallest thing, run a few
  frames at most. **Never bake tuned numbers into a test.** That means no assert on a
  default value, a current ratio, population or score, or a pass/fail verdict on
  today's defaults. Check the mechanism on hand-built inputs, against whatever the
  config says, so retuning never breaks a test. No pinned hashes of worlds or configs, no provenance /
  adoption / migration / regression suites, no test that steps a world past a
  few hundred ticks. A long run someone wants is an `#[ignore = "study: run by
  name"]`. `cargo nextest run --workspace --exclude cubarium-gpu` is the check
  and should stay under a few seconds; `.config/nextest.toml` flags anything over
  two seconds. (The 2026-09-16 cull: 2,019 tests / 154 s serial → 1,502 / 2.3 s.)
- **Run only the crate you touched.** Never the full suite for a doc or plan
  commit.
- **The commit message is the report.** No evidence tables, no report file per
  package unless Wrysk asks. Briefs stay short.
- **Astra is a work lane too; Sol first.** Wrysk, 2026-11-23: "i would use astra
  for some work too now, but sol is more efficient. but the way quotas work is
  that im having a lot of extra each week so i think we can start taking better
  advantage of load balacing." Astra got smarter (Wrysk the same day: "smarter
  than opus by a bit now") and runs at the same effort levels as Opus.
  - Sol stays the default Codex worker. Astra may take implementation,
    debugging and design work of the kind that would get `opus-high`, through
    codex-lane `dispatch` with `model: "astra"` at the effort Opus would get.
  - Quota is left over every week: spread work across Opus, Sol and Astra by
    the quota line (the lane furthest below its pace), instead of saving a lane.
  - **Astra review rounds stay opt-in**: only when Wrysk says a thread should
    use that workflow, or under a standing go. Effort `high` (`xhigh` for the
    hardest reviews) and a self-contained brief. A review brief says: read-only,
    don't edit or commit (this workspace runs codex-lane under
    `danger-full-access`), and return findings ranked by severity, each with its
    evidence. A research job may write its report to
    `design/7_Research/astra-<topic>-<date>.md`.
- **Worlds and snapshots are disposable.** Do not ask whether it is OK to reset
  a world; reset, redeploy, delete run output freely. Nothing on the cube or
  the panel is a production run.
- The ecology training tooling (`cubarium-search`) stays in the workspace; it
  may be reused or rewritten when the ecology changes. Live knobs and hot
  reload are undecided; restarting to reload is fine.

## Training resources — correction, 2026-09-18

### Agent Rust builds are gentle — Wrysk, 2026-10-10

"can our rust builds maybe not run at like -j 32? my machine gets bombed with rust-lld and it
hammers IO and gets less responsive." Since 2026-10-18 this uses Cargo's own hooks, not a PATH
wrapper (Wrysk: "do we need a cargo wrapper? ... so we dont break on updates"), installed by
`scripts/host/install-cargo-hooks.sh`: `~/.cargo/config.toml` sets `[build] jobs = 4`,
`build.rustc-wrapper = ~/.local/bin/rustc-gentle` (every rustc, and the linker it spawns, at
SCHED_IDLE, niceness 19 and the idle IO class) and the x86_64 target `runner =
~/.local/bin/run-gentle` (run/test binaries likewise). Since 2026-10-23 his own terminal builds run at
normal priority ("id prefer i guess if it only appied to agents and labd"): his interactive fish sets
`WRYSK_CARGO_FOREGROUND=1`, and the hooks honour it only when no agent or lab marker is present
(`CLAUDECODE`, `CODEX_*`, `LABD_TASK`), so agents and labd tasks stay gentle even when started from his shell. Since 2026-10-26 Wrysk's terminal builds also use every core ("-j 4 isnt needed for an AUR build"; low priority itself is fine): that fish file exports `CARGO_BUILD_JOBS=$(nproc)`, and the agent and lab environments pin it back to 4 (`~/.claude/settings.json` `env`, `~/.codex/config.toml` `[shell_environment_policy]`, `scripts/lab/labkit/taskwrap.py`). labd's `[build] threads` is 8. Don't pass a larger `-j`. The old
`background-build.slice` is retired: builds write to `/build`, so its IO caps on the system drive
guarded nothing.

### Build drive and worktree targets — Wrysk, 2026-10-18

"go on build caching, but we should use nvme2, the sabrent drive." Cargo targets live on the
build drive, a btrfs mounted at `/build`, not on the system drive. Each tree's `target` is a
symlink to its own `/build/targets/cubarium/<main | worktree-name>`, so `target/...` paths
keep working. labd's cache is `/build/labd`: reflinks only work within one filesystem.

- **Seed a new worktree's target with `scripts/seed-target.sh <worktree> [--from <tree>]`**,
  run from the main checkout. Each target is a btrfs subvolume: the seed is a writable snapshot
  of main's (or `--from`'s) target (instant, whatever its size), and the source mtimes are
  aligned so cargo rebuilds what differs. A source that is not yet a subvolume is reflink-copied
  as before (slow); `scripts/host/migrate-target-subvol.sh <tree>` converts it. Without `/build`
  mounted, it seeds a real `target/` directory as before.
- **Remove a worktree with `scripts/remove-worktree.sh <worktree> [--force]`**, not a bare
  `git worktree remove`: it deletes the tree's target subvolume at once (`btrfs subvolume
  delete`; the cleaner frees the space in the background). Git has no removal hook.
- **After merging a branch, the parent removes its worktree at once** with that script, unless
  it thinks work may continue in the worktree (a follow-up round, an open soak or job reading
  it, uncommitted work). Say which worktrees were kept and why. Nothing else removes a merged
  worktree automatically except the sweep's slow backstop below, and every worktree left
  behind keeps a 5 to 100+ GB target (Wrysk, 2026-10-24: /build filled with 26 merged trees).
  To protect a worktree from the sweep's merged-tree pass, touch `.keep-worktree` in it.
- **Delete every worktree as soon as it's done, not only merged ones.** That covers parked
  branches, probes once read, Codex trees and labd study slots.
  - Wrysk, 2026-10-31: "we need to be deleting worktrees! theres absolutely no reason we ahve to
    be using up 80% of the drive with build junk". 191 trees had piled up, /build had no
    unallocated space left, and builds stalled.
  - A branch keeps the work, so a worktree is only a cache. Never keep one "for later timing".
  - Untracked files worth keeping (reports, tables, small logs, pictures Wrysk was given) go to
    `/archive/keep/<project>/<YYYY-MM-DD>-<topic>/` before the tree is removed. Everything else
    in the tree is trash. Wrysk: "make like a new folder ... for files that wont be tracked but
    the agent wants to persist past worktree removal. anything else we should consider leftover
    trash" / "put them on the /archive drive".
  - More than about 20 worktrees means a sweep is overdue.
  - Measure space with `btrfs filesystem usage /build`. Each target is a subvolume, so `du -x`
    misses it.
- **Never `cp -a target <worktree>/target`.** It copies the symlink, and two trees then share
  one target with stale rlibs. `rustc-gentle` refuses to compile into a target whose
  `.wrysk-tree` marker names another tree. A
  trailing slash (`cp -a target/ ...`) copies the data across filesystems instead.
- A nightly user timer (`build-cache-sweep.timer`, `scripts/host/sweep-build-cache.sh`) is the
  backstop: it deletes the targets of removed worktrees one at a time (at most
  `SWEEP_MAX_DELETES`, default 20, a night; deferred while IO pressure is high or builds run),
  incremental sessions older than 7 days and artifacts unchanged for 14 days. Whatever it
  deletes rebuilds. Background deletes use `ionice -c 2 -n 7`, never idle class: BFQ can
  starve idle IO that holds a btrfs commit. They run in `background-build.slice` when it exists.
- Dev builds carry line tables only (`[profile.dev] debug = "line-tables-only"`, none for
  dependencies). Backtraces keep file:line for our crates.

### Simulation study CPU placement — Wrysk, 2026-10-06

**Scope clarified by Wrysk, 2026-10-20:** keep each multithreaded simulation
instance within one shared L3 cache group, not the entire study, batch or labd
job. Independent simulation instances in the same run may use different groups
concurrently. Do not rely on the scheduler to keep an instance's threads on one
chiplet.

- Launch each instance through `scripts/run-study.py --slot N -- <headless command...>` on the
  execution host. Use the zero-based arm/run index as `N`; it wraps over the
  available groups. `--list` shows the topology. The wrapper detects sysfs L3
  sharing, respects inherited CPU restrictions, and applies affinity before
  execution so new threads and children inherit it. It refuses to launch if it
  cannot determine the topology. A simulation instance must not widen this
  inherited mask. Apply the wrapper to each child simulation, not to an entire
  batch launcher: restricting the parent would keep every child in the same group.
- For SSH runs, invoke the wrapper **on the remote host**, with that host's copy
  of the script; desktop CPU numbers must not be sent to eidolon. With standalone
  uploaded study binaries, upload this wrapper alongside them.
- Set each instance's worker/pool options to fit its assigned group; wrapping
  does not shrink an explicitly sized pool. A batch's aggregate thread budget
  may span the host's groups; only each individual instance must fit one group.
  Use labd's task-level `l3 = true` when the task represents one instance, not
  to constrain a multi-instance batch whose launcher pins each child separately.
  Budget concurrency across simultaneous instances, counting shared groups
  rather than granting each process the full host.
  The existing CPU reserve, memory limit and staged-run rules still apply.
- Slots distribute a batch; they do not reserve CPUs or coordinate separate
  batches. Check existing jobs and the live world's affinity before choosing
  slots or concurrency. On the desktop, prefer the other group when the live
  world or a game occupies the V-cache group.
- Verify every thread's `Cpus_allowed_list` after launch. Existing running jobs
  are not changed automatically. A deliberately cross-chiplet benchmark may
  bypass the wrapper, but state that choice in its command or brief.
- Independent episode training is exempt: workers simulate separate worlds and
  may use both chiplets under the existing resource budget and `--pin` policy.
  The live world's existing host-profile placement remains in use.

Main-versus-branch effect checks go through `scripts/studies/ab.py`, never a
hand-written chain. Name each arm's Git tree and binary source commit; configs
default to that arm's tree at the same relative path. The launcher records input
hashes and commands, refuses configs from another tree, and checks the resolved
parameter diff with `--expect KEY[,KEY...]` before any study. Use
`--expect-metric COLUMN[,COLUMN...]` for the early identical-results tripwire
(default minute 20; `--early-minute` / `--no-early-read` control it). All seeds
finish that short checkpoint stage before continuation. Real runs detach through
`systemd-run --user --unit=NAME --collect` (`--unit NAME`), retain the study-slot
and idle-priority discipline, and write a reason in `DONE`; `--preflight-only`
checks inputs without launching a study. External saved-start libraries and SSH
launch orchestration are not supported by this launcher; the lab `ab` kind forks from the
library (`start_library`).

Wrysk authorizes explicitly launched offline training and parameter-search runs
to use up to 90% of the machine's logical CPUs and 64 GiB of memory. Determine
the CPU worker ceiling from the machine at launch, leaving at least 10% and one
logical CPU free, and apply a 64 GiB hard address-space limit to the training
process. Check current system load before a long run and reduce concurrency if
the machine is no longer otherwise idle. Keep the experiment's wall-time and
episode limits; this resource allowance does not authorize unbounded searches
or make ordinary tests larger. The voxel episode trainer is capped at 16 workers:
measurements on this machine showed diminishing returns above that point.

**Eidolon exception — Wrysk, 2026-10-20:** eidolon needs no CPU reserve. Its labd
host budget may use all logical CPUs (`max_cpu_fraction = 1.0`, `reserve_cpus = 0`).
Keep each simulation instance within one shared L3 group; a batch may use both
groups. Account for other running jobs.

## Jobs go through labd — Wrysk, 2026-10-10

Once `labd.service` runs (`scripts/lab/lab install`; design/lab-daemon.md), every sim, test
and build job goes through `scripts/lab/lab submit SPEC`.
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
  CONFINING JOBS TO A SINGLE MACHINE".
- **labd refuses a whole-machine timing that would wait over an hour for its host** (2026-12-07: a 26-minute
  eidolon bench sat 3 h behind a 9 h run). The refusal says who holds the host and for how long: submit
  later, name the free host it names, or accept the wait with `wait = "allow"`.
- **What the daemon owns:** it pins commits at submit, builds each (commit, arch) once in a snapshot tree
  (never the live checkout), places tasks across the desktop, eidolon, wardian, vesper, space-puter and
  approved EC2, and runs preflight, tripwires, liveness and `DONE`. A task that waits gets a `stuck` event
  at `[lab] stuck_after_min` (30, 120, 360 minutes); at the first one labd lifts a named card or host pin
  from a non-timing job by itself (`widened`).
- **A running job is watched too (2026-12-07).** labd writes `overrun` when a running task passes 2x and 5x
  its expected time, `idle` when it uses almost no CPU or holds a card it is not using (15 and 60 minutes),
  and `test-failed` the first time a running test job logs a failure; `lab status` shows them and
  `lab wait --job` returns on them. Whoever submitted the job reads its log then and cancels it if the rest
  no longer matters. A test job never holds a card for a whole-workspace suite or for more than an hour:
  `lab submit` refuses both; device tests go in their own job (`-p <crate> --lib --tests`, or
  `scripts/merge-checks/submit.py`), the rest with `gpu = false`.
- **Workers:** they write the spec and hand it back, or submit it when their brief says so, instead of
  launching. They don't start `systemd-run`, `setsid`, `run-study.py` batches or `ab.py` runs themselves.
  Codex and Gemini workers submit builds only (Wrysk, 2026-12-07).
- **Knowing a job is stuck or done:** in a Claude session the `labd-watch` mod records each submitted job
  and tells the submitting agent, or its parent session, when the job is stuck or has ended (`/labd` lists
  them). A waiter is `lab wait --job ID` (it rejects an unknown id, takes a unique prefix, and returns
  with exit 3 on a `stuck` event) or `lab wait --any-new --no-quick`. `lab status` shows whole ids, each
  pending task's waited time and its reason.
- **Quick jobs (Wrysk, 2026-10-11):** a short check (minutes) goes through
  `lab quick [--name N] [--threads T] [--mem-gb G] [--out DIR] -- CMD...`, or `quick = true`
  on a spec or task. It runs in its own overcommit pool, never waits behind a big task's
  reservation, runs in the caller's own tree (so on this machine; builds and tests that should go to eidolon
  first use `/build/cubarium-tools/cargo-slot.sh`, which syncs a mirror), and is killed at `[lab] quick_timeout_min` (15) with a
  reason saying it was not quick. Don't mark long work quick.
- **Preempting short checks (Wrysk, 2026-10-18):** a short check (est_h at most 2) that would
  wait hours behind long studies may run with `preempt = true` and a higher `priority`, or
  `lab priority JOB N --preempt` once queued. It freezes running tasks of lower priority and
  they resume when it ends. Never for long studies.
- **EC2:** each launch still needs Wrysk's go, given as
  `lab approve ec2 ID --max-hours H --max-usd D`, and labd tears the host down when the
  queue drains.
- **Until labd is installed,** the launchers above stay the path.

### GPU lanes — Wrysk, 2026-10-23

**Ask for a card, never name one** (Wrysk, 2026-12-06: "they shouldnt even be asking for a specific
card.. the jobs should just be assigned. thats the whole point of labd"). `gpu = true` (plus `vram_gb`
when known) asks for any card: labd gives the job the first card that can run it now (the 5090 when it
is really free, else the 5080 under its rules, else vesper's 3080 Ti or wardian's 3070), and never
starts one on a card the owner is using (scripts/lab/README.md "Any card"). Naming a card
(`gpu = "5090"`, `"5080"`, ...) is only for timings and benches, and for a job that truly needs one
card's feature (ray tracing, VRAM size). Timing runs are always exclusive on the 5090 (Wrysk,
2026-11-02: "fix"); small jobs may share with `gpu_share = true` and a declared `vram_gb` peak.
`gpu = "5080"` names the display GPU and must declare a positive `vram_gb` peak budget.
labd sets the selected device's `MESA_VK_DEVICE_SELECT` and refuses a conflicting spec env.
Each named lane holds its slot even while paused or frozen. Timing work needing a quiet GPU
belongs on the 5090.

Only small, proven jobs go on the 5080: headless stills and captures at <= 1440p, GPU unit tests,
and short indicative timings (noisy because Wrysk's desktop shares it). Never put unsafe or
experimental GPU paths, 4K free-camera runs, VRAM-stress or out-of-memory studies there.
This lane waits while the Godot app is running, or until free VRAM minus the declared budget
leaves at least 3 GiB. While running, a task-local watchdog samples every 2 s and kills the
job's systemd unit below 1.5 GiB free (or if monitoring fails); it continues across labd restarts.
The daemon also checks running 5080 tasks and recovers the watchdog's saved failure reason. vLLM, ComfyUI and other GPU processes are never stopped by labd.
A task a VRAM watchdog stops is put back in the queue by labd and may run on any open card, up to
`[lab] watchdog_requeues` times (default 2); a timing job's task is not. After that it fails, and
`lab revive JOB` runs it again by hand.
A kernel GPU fault (Xid) is logged and holds nothing (Wrysk, 2026-12-06); `lab gpu status` shows the
fault watch and `lab status` every lane.

Running tasks are separate units. Restarting `labd.service` leaves them running; startup polls
stored units and their `rc.json` results to reattach. Restart after labd code/config changes,
and compare `lab status` before and after.

## Lean orchestration — correction, 2026-09-17

Wrysk: tokens are getting tighter; cut the parallel overhead of agents getting
up to context. "If things are slow, I'll ask for more agents explicitly."

- **Fresh workers from a handoff, never resumed** (superseded 2026-10-26; the
  2026-09-17 rule was persistent workers resumed by message). Wrysk: "we dont
  want to waste cold cache reads resuming long context workers. almost no reason
  to every do that instead of a proper handoff". A finished worker's handback is
  the compaction; the next package goes to a fresh worker briefed from it.
  Parallel workers on the same crate only when Wrysk asks.
- **Briefs by pointer.** A brief names the review item or design section and
  states the decisions made; it does not restate them.
- **Returns capped at about 40 lines**: commits, the numbers that changed a
  decision, defects with evidence. No API dumps, no tables that were not asked
  for. The commit message is still the report.
- **Effort by kind.** High only for model-rule changes and anything
  concurrency-shaped; medium for repairs, reporting and harness work already
  specified line by line.
- **One experiment section per Astra round**, not per package: a short table,
  appended once. Smoke runs still happen; long write-ups do not.
- **Verification once.** A worker runs the crate it touched; the integrator
  runs the full suite once at merge.
- **The integrator reads skeletons and diff stats, not source.** Reading a
  whole file into the top-level context is the most expensive single act.
- The independent test-authoring pass on a model-rule change stays.

## Art direction — Wrysk, 2026-09-17

`design/art-direction/Cubarium_Art_Direction_v0.1.md` is the art direction.
Every brief that touches the presenter, the GPU renderer, palettes, glyphs,
organism bodies or motion cites it and does not invent look; agents implement
it and make no taste calls. The current voxel autotile presenter and the
interim glyphs are **dev mode** (stage 1) and stay available as a diagnostic;
production art is stage 2 → 3 of that document. A package needing a look the
document does not cover stops and asks, shipping an interim glyph named as
interim. Assets are AI-generated and selected by Wrysk; workers do not generate
production art on their own.

## Lean delegation and Tachyon builds — correction, 2026-09-21

Wrysk requests that the main thread stay lean: delegate bounded implementation
and verification to appropriately tiered workers, then integrate
concise results. Tachyon deployment must stop `cubarium.service` before native
compilation to free board resources.

## Verification runs — correction, 2026-09-29

Wrysk: 4 h and 6 h censuses are "a long time to wait to verify every ecological
edit", so future workers must not start with them. The audit
(`design/7_Research/census-length-audit-2026-09-29.md`) found:
- most verdicts were clear within 60–120 min;
- no 6 h run reached a steady state;
- single-seed end numbers were noise.

- **Check t = 0 first.** If the founding state already decides the question, don't
  run: for example, a species with no root water or zero growth rate, or stay-or-go
  numbers out of band.
- **Seed count and run length are the agent's call per test** (2026-10-26; this
  replaces the 8 seeds × 2 h default). Wrysk: "really depends whats being tested
  so its up to the agent how long it thinks. i dont think we need a standing rule
  with either seeds or time".
  - Run as short as answers the question; stop a seed early once its verdict is
    settled.
  - Use several seeds when the verdict rests on a spread; single-seed end numbers
    are noise.
  - `voxel_census` may still default to 6 h, so pass the hours explicitly.
- **A long run needs a stated reason**: a slow clock the edit actually touches
  (lifespan, seed banks, dead wood).
- **Edits to slow clocks branch from a saved world.** Use
  `voxel_census save=`/`load=`, then run 1–2 h beside the baseline continuing from
  the same save. Don't found fresh and wait out the founders' lives.
- **Long runs are soaks, off the critical path.** 8 seeds × 8 h on eidolon, overnight
  or per merge batch. A soak never blocks an edit.
- **Ecology checks fork from grown saves by default** (Wrysk, 2026-10-28: "go with A").
  This follows the three run-speed analyses (`design/7_Research/run-speed-{opus,astra,argon}-2026-10-28.md`).
  - Both arms load the same library save of main (world ages around 4 h and 12 h, several seeds), run 1–3 h, and
    read rates and fluxes against a measured noise band. Stop once the answer is clear.
  - Questions that need generations (pack persistence, settled adult numbers, woody establishment) are projected
    from the rates and confirmed by the overnight soak of main after merging. That soak also refreshes the library.
  - Founding and world-shape changes still start fresh.
  - Only saves that passed liveness enter the library.
  - The `ab` kind's `start_library = { ages = [240, 720] }` runs this fork (`kind = "library"` grows the saves,
    `lab library` lists them; `scripts/lab/README.md`, Forks from the saved-start library).
  - Count differences at 12 h between 2 seeds are inside the ±30–50 % A/A noise and are never read as effects.

## Staged runs and scenario maps — Wrysk, 2026-10-04

A 5 h study batch ran for 2 h with every animal frozen: the study's load path dropped
their controllers. Nobody looked until the end. Wrysk: "we absolutely cannot be doing
multi-hour runs without doing pause or checking in or reevaluating."
- **Every run is staged.** It saves a checkpoint each segment and can be paused, resumed
  and branched from it.
- **A scripted liveness check** runs after every load and after the first short segment
  (a few sim-minutes). It checks that:
  - animals move and eat;
  - each mechanism under test fires (its counters are nonzero);
  - the ledgers conserve.

  If it fails, the run stops and reports. Nothing runs on unattended.
- **Re-evaluate before continuing.** Read the first segments' readouts, then continue,
  stop arms that are clearly out, or fix the setup.
- **Pick the map for the question.** Small (Tachyon-size) maps suit plant and grazing
  questions. Predators need larger ones. Branch from saved starts rather than founding
  each time.
- **Target:** one ecological change answered in under 30 minutes.

## Every number is a knob — Wrysk, 2026-10-01

A large tuning pass over all parameters comes later, so don't tune new mechanisms to
today's failing ecology. Give them plausible defaults instead. Write every ecological
number as a tunable knob:
- **Where it lives:** a named, serde-visible config field with a doc comment that gives
  its unit and meaning.
- **What's not allowed:** inline literals, and new `const`s for ecological numbers. Only
  pure numerics stay `const`: tolerances, epsilons, cache sizes.
- **Registry:** each new field gets a row in its crate's registry table
  (`cubarium_voxel::registry`, the tables built by R1). The coverage test fails on a field
  with no row. Regenerate `design/parameters.md` with
  `cargo run -p cubarium-voxel-sim --example params -- --write design/parameters.md`.
- **A new knob is not a new save format** (Wrysk, 2026-10-08: "we need to do a better job
  about changing save formats, or making them extensible"). Saves carry each layer's config
  as a named-field document (`cubarium_voxel::savedoc`) beside the positional state: a knob
  the save lacks takes its default, one the build no longer knows is dropped with a note.
  Adding, removing or retuning a knob needs **no** `SCHEMA` bump. A change to the state's
  layout, or to what a field or knob means, still bumps it and refuses older saves
  ("always fresh, never migrate" holds for those). Each `SCHEMA` comment says which is which.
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

## Balance through roles — Wrysk, 2026-10-05

"the whole purpose is to have other organisms that fill a niche which balances the ecology. like too
many nutrients locked in a mushroom infestation? something should be thiving that eats them because
theyre so abundant. this idea should go for everything. ... numbers arent always enough. we need to
think about behaviours that fix the problems as well, or whether the ecosystem is missing roles."

- **An imbalance is first a question about roles.** When a stock grows or shrinks without check
  (litter, a fungus, a booming prey, a retreating plant), ask three things:
  - what in a real ecosystem would thrive on that abundance and pull it back;
  - whether that role exists here;
  - if it does, why it isn't answering: it breeds too slowly, can't find the food, has the wrong
    diet, or lacks a behaviour such as switching to abundant prey or breeding faster when fed.
- **Rate tuning comes last.** Fix the behaviour, or add the role.
- **Reports and briefs:** every ecological report names the stocks that are growing or shrinking
  without check, and the role that should answer each. Every ecology brief restates this rule.

## Shape the situation, don't script the behaviour — Wrysk, 2026-10-08

"i keep saying, if animals dont have to move to ever get food, thats an issue with the food
supply being too abundant. we really need to stop "telling them what to do" and construct
situations which naturally push towards the desired behaviour. write this down cuz i think its
something all these sessions / agents keep not understanding."

- **A behaviour we want comes from the world that makes it pay.** Animals travel, search,
  spread out, flee or switch diet because staying put stops paying: food runs out where they
  stand, regrows slowly, sits in patches, or gets taken by others. If they never have to move
  to eat, the food supply is too abundant or too evenly spread. Fix the supply, its regrowth
  and its layout (roles first, per "Balance through roles"), not the animal.
- **Never reward or score the behaviour itself.** Fitness terms and brain rewards measure
  outcomes: survival, condition, energy, breeding, the balance of stocks. A term that pays for
  moving, a movement share, bonuses for bites, kills or births, or a pace target tells the
  animal what to do. Keep such numbers as diagnostics that ask "what about the world
  allows this?".
- **Fix an absurd world at the world.** When a behaviour fails because the world model makes
  no sense (2026-10-08: nectar scent laid on the ground, so bellwings circled roots), fix the
  model, not the animal's rule. A behavioural patch on top can stay only if it's true on its
  own (giving up food that can't be reached is).
- **Heuristics are teachers, not targets.** They are scripted by nature, but each rule must be
  a plausible response to what the animal senses. Tuning a heuristic so a score looks right is
  telling it what to do.
- **Before adding a term, a bonus or a rule to get a behaviour**, ask what in the world should
  make that behaviour the one that pays, and build that instead. Every training or ecology brief
  restates this rule.

What prompted it (2026-10-08):
- The movement term V decided every C1-versus-heuristic ranking.
- The brain pilot's frondgrazers learned to move twice as much and eat a third less, because the
  score and the curiosity reward paid for motion.
- Littershredders never move because litter lies everywhere.
- The bellwing scent bug was first patched with a give-up rule instead of fixing where the scent
  sits.

## No unsafe code — Wrysk, 2026-10-08 (hard rule)

"NO unsafe code allowed in the repo without my approval. external library code excluded."

- No `unsafe` block, `unsafe fn`, `unsafe impl` or raw-pointer trick in this repository's code
  unless Wrysk approved that specific use. Code inside external crates doesn't count: prefer a
  safe wrapper crate (rayon chunks, native atomics, `nix`/`core_affinity`-style syscall
  wrappers) over writing `unsafe` here.
- Crates with no approved `unsafe` carry `#![forbid(unsafe_code)]` at their root.
- Existing `unsafe` (2026-10-08): `cubarium-gpu` (raw Vulkan through `ash`), `cubarium-rules`
  (water host, `math.rs`), `cubarium` (`save.rs`, `placement.rs`, `chiplet.rs`, `state.rs`,
  the web sink, `render_bench`), `cubarium-search` (CPU pinning, perf counters) and
  `cubarium-godot` (gdext's required `unsafe impl ExtensionLibrary`). It is either removed or
  listed here as approved; until then, no new `unsafe` lands anywhere.
- Every brief that touches these crates restates this rule.
- **Approved (Wrysk, 2026-10-08, "option 1 ... 2-4 above all sounds fine"):**
  - Vulkan calls through `ash` inside `cubarium-gpu`, including new ones such as H2's model
    pass, until the renderer moves to wgpu (backlog item 11). Only the FFI call itself sits in
    the `unsafe` block; nothing else in that crate may use `unsafe`. Reaffirmed 2026-10-10
    ("im fine with the unsafe ash -- that crate is exampt"), ray-tracing calls included.
    Retired on `codex/wgpu-renderer`, 2026-10-11: the safe wgpu GPU crate now forbids unsafe code.
  - `cubarium-godot`'s one `unsafe impl ExtensionLibrary`, which gdext requires.
  - Everything else goes: CPU pinning, perf counters and topology move to safe wrapper crates,
    and `save.rs`, `placement.rs`, `state.rs`, the web sink and `render_bench` become safe code.
  - **GPU frame handoff (Wrysk, 2026-10-24, "hey what happened to the unsafe handoff thing that
    bypasses cpu? we should definitely be doing that"):** the `ash` Vulkan interop that exports
    the renderer's frame images and imports them into Godot's VkDevice, only in
    `crates/cubarium-gpu/src/handoff_vk.rs` (a narrow `#![allow(unsafe_code)]`, a `// SAFETY:`
    invariant on every block; the rest of the crate stays `forbid`). Nothing else.
