---
design_status: exploration
last_reviewed: 2026-10-10
decision_refs: []
---

# labd: one service for every sim, test and build job

Tooling record for `scripts/lab/` (stdlib Python 3.11+). The CLI is `scripts/lab/lab`; the
daemon is `scripts/lab/labd` (the same as `lab daemon`), run by the user unit that
`lab install` writes. Host inventory: `config/lab/hosts.toml`. Tests: `scripts/lab/test_lab.py`
and `scripts/lab/tests/` (localhost remote roots, no eidolon or AWS access).
Run with `cd scripts/lab && timeout 270 python3 -m pytest -q tests test_lab.py`.

Why (Wrysk, 2026-10-10): multi-hour runs were lost to coordination mistakes. An A/B arm ran
on the wrong config, a shared `target/` mixed binaries, a build raced a commit in the main
checkout, and an OOM in tmpfs killed a session's jobs. Separate batches also landed on the
same cores. "launcher daemon ... can also manage things like load balancing, core
assignment, and ec2 instances. all instead of you or me coordinating by memory"; "keep the
daemon using a generic interface so that its easily extensible for all the different kinds
of jobs and tests we create and run."

## Using it

```sh
L=scripts/lab/lab
$L submit job.toml          # validates, pins commits now, spools; prints the job id
$L status                   # jobs, running tasks, hosts and group slots, EC2 requests
$L hosts                    # inventory and load
$L wait --any-new           # the one agent waiter: exits on any job end or approval request
$L wait --job ID            # exits when that job ends (0 done, 2 aborted/cancelled)
$L cancel ID
$L priority ID N [--preempt]  # change a job's priority; --preempt: may freeze lower work (Preemption)
$L pause ID[/TASK]          # freeze running tasks and free their threads (Pause); a job also holds its pending tasks
$L resume ID[/TASK]         # run them again now
$L gpu status               # the GPU fault watch and any held GPU lane (GPU, under Placement)
$L gpu resume [HOST]        # reopen a GPU lane a GPU fault closed
$L approve ec2 REQUEST --max-hours H --max-usd D [--type c6g.16xlarge]
$L events -n 50             # tail of events.jsonl
$L kinds                    # registered kinds
$L install                  # writes ~/.config/systemd/user/labd.service, enables, starts
```

Submission works while the daemon is down: `submit`, `cancel` and `approve` write JSON
files into `incoming/` and `control/` under the state dir, and the daemon applies them on
its next tick. A TOML or JSON spec dropped into `incoming/` by hand also works. Its
commits are then pinned when the daemon ingests it, not when the file was written.

A spec is a short table. `kind` picks the plugin. `name`, `priority` and `out` (default
`runs/lab/<job-id>/`) are common. Everything else belongs to the kind. Relative paths are
resolved from the submitter's working directory.

### Job stop conditions

Every kind can use `[[stop]]` rules. The core checks local census files at task end
and at the progress cadence, after remote outputs have been mirrored. For example,
an A/B boom guard checks the selected arm after 30 simulation minutes:

```toml
[[stop]]
when = "founders_littershredder > 300"
after_minute = 30
arms = ["branch"]
scope = "any"
action = "abort"
reason = "shredder boom"
```

`when` accepts census column names, numbers, `+ - * /`, comparisons (including
chained comparisons), `and`, `or`, `not`, and parentheses. It uses a small AST
interpreter with no `eval`. `delta(col, minutes)` subtracts the last sample at or
before that many simulation minutes ago from the latest sample, including prior
stages. For A/B jobs, `arm(name, col)` reads the latest value in another arm for
the same seed: `count - arm(main, count) > 10`. Arm and column arguments can be identifiers
or quoted strings. Census time is `sim_min` (`minute` is also supported). Missing
runs, peer outputs, or insufficient delta history do not match. Incomplete final
CSV lines are ignored until the writer completes them.

Defaults are `after_minute = 0`, `scope = "any"`, `action = "abort"`, and all arms.
`scope = "all"` requires every expected run in the selected arms to match,
including runs that have not started. `arms` is only available on A/B expression
rules. Unknown columns are rejected at submission when an explicit output or
resume directory already exposes a header; otherwise they produce a logged
`stop-error` and abort visibly on first evaluation. Referenced columns are checked
even when a boolean expression would short-circuit.

A question answered guard can keep its partial results and run the kind's summary:

```toml
[[stop]]
when = "seedporter_shredder_catches > 0"
after_minute = 45
scope = "any"
action = "finish"
reason = "question answered: seedporters catch shredders"
```

Use the actual counter name in the study's census header. For checks involving
several files or a custom analysis, use an executable local hook instead:

```toml
[[stop]]
hook = "scripts/studies/stops/answered.py"
every_min = 10
```

The hook path resolves from the submitter's working directory. It gets the job
output directory as `argv[1]` and prints exactly one JSON line, for example
`{"stop": true, "action": "finish", "reason": "question answered"}`. A Python
hook needs an executable bit and a Python shebang. Hooks run locally in a worker
thread, read mirrored outputs, and start at the first progress check, then at most
once per `every_min` wall minutes (default 10; timestamps persist across daemon
restarts). Nonzero exits, invalid replies, and the 60-second timeout are logged as
`stop-hook-error` and treated as continue. Hooks do not block the scheduler.

A/B jobs forked from the saved-start library can also stop per pair on the fork
noise band (FORK-READ; `scripts/lab/README.md`, Forks from the saved-start library):

```toml
[[stop]]
band = "founders_bellwing"
horizon_h = 2
k = 2
```

`band` is a readout of `scripts/studies/fork_read.py` and `horizon_h` a horizon the
band file tabulates (`config/lab/bands/<world config stem>.json`, written by
`fork_read.py band` from an A/A fork job). Submit pins the band's sigma per library
age into the rule and refuses one the band has not measured. A pair whose paired
delta (tip - base, relative by default) has left k x sigma at any minute up to the
horizon, or reached the horizon inside it, is decided; once every band rule has
decided a pair, labd stops that pair's running tasks as a finish stop does (graceful,
`stopped-early`, a `band-stopped` event per task) and skips its pending ones, while
the other pairs run on. The ab kind counts a decided pair as finished, not missing,
and spawns no continuation for it. The job ends `done` when nothing is left to run.
Band rules are opt-in; a spec without one runs as before.

The first firing rule emits `stopped` with its action and reason. Both actions
cancel running tasks through the usual graceful cancellation path and skip
pending tasks. `abort` ends as aborted; `finish` ends as done and calls the kind's
`finish` on the retained outputs, after collecting stopped remote tasks. It never
spawns further stages. The reason goes into `DONE`, `summary.txt`, and the stored
summary. `lab status` and `lab top` show rules and the final reason. A/B's existing
identical-results tripwire remains in place.

## The kind interface

`labkit/core.py`. A kind is one module in `labkit/kinds/`, or in a directory on
`LAB_KIND_PATH` / `[lab] kind_paths`, that defines a `Kind` subclass with a unique `name`.
Discovery registers it. The scheduler and the CLI never change for a new kind.

| Method | When | Returns |
|---|---|---|
| `validate(spec, ctx)` | submit (CLI) and ingest | spec with defaults; commits pinned (`ctx.resolve_commit`) |
| `plan(job, ctx)` | once, after ingest | `[Task]` |
| `inputs(job, ctx)` | before preflight (optional) | artifact keys needed beyond the tasks' own `inputs` |
| `preflight(job, ctx)` | once every input exists, before any task starts; in a worker thread; seconds-long | `None` or `Abort(reason)` |
| `progress(job, task, ctx)` | each task end (`task` set), and every `progress_s` (`task` None) | `None`, `Abort(reason)` or `Spawn([Task])` |
| `census_runs(job, ctx)` | generic stop checks | expected `CensusRun(arm, seed, paths)` entries; paths are local, chronological stage files |
| `finish(job, ctx)` | no task pending or running | summary text; the core writes `summary.txt` and `DONE` |

By default `progress` aborts the job when a task does not end `done`, and `finish` counts
task states. `validate` takes `ctx`, unlike the brief's sketch, because pinning a commit
(a `git stash create` for a dirty tree) has to happen at submit time. `inputs` is an
addition: a preflight-only job such as `ab` can need binaries without having any tasks.
The default `census_runs` declares one `census.csv` per task. A/B groups stage files
by arm and seed; batch declares all runs from the mirrored `batch.json` manifest,
including queued runs. Kinds with another layout override only this declaration;
expression parsing, hooks, cancellation, and reporting stay in the core.

`job` gives `id`, `spec`, `out`, `state` (a kind-private dict, persisted after every hook),
`tasks` (name → view with `task`, `state`, `rc`, `reason`, `host`, `out`) and `inputs`
(key → path, set for preflight).

**Task** (a dataclass; every field but `name` and `argv` is optional):

| Field | Meaning |
|---|---|
| `name`, `argv` | identifier unique in the job; the command. Placeholders: `{out}`, `{job}`, `{input:KEY}`, `{python}`, `{lab}` (the tools dir on the execution host) |
| `threads`, `mem_gb` | placement charge |
| `l3` | each instance must run inside one shared-L3 group; a single instance's affinity becomes that group (run-study semantics) |
| `instances` | independent processes splitting `threads` equally (default 1; a batch sets `parallel`). With `l3`, each instance gets one group and different instances may get different groups |
| `arch`, `hosts`, `local_only` | constraints. `hosts=None` means non-EC2 hosts; EC2 costs money, so a job opts in by naming `"ec2"` |
| `inputs` | artifact keys, e.g. `binary:<commit>:<arch>:voxel_census` |
| `files` | local file/directory → host destination, with placeholders; copied on remote launch and its paths substituted in argv; destinations stay inside the remote job root |
| `remote_argv` | optional argv for remote execution, used by cargo-test's source-archive path |
| `outputs` | directory, default `<job>/<name>`; `stdout`/`stderr` default `{out}/stdout.log`, `{out}/stderr.log` |
| `done_marker` | relative to `outputs`; exit 0 without it counts as failure |
| `deps`, `priority` | ordering within and across jobs |
| `quick` | quick lane (see Placement); `quick = true` on a job spec applies to all its tasks |
| `liveness` | `{stall_min, paths: [globs]}` (output growth) or `{stall_min, minute_file}` (census minute); a stalled task is stopped and reported |
| `timeout_h` | systemd `RuntimeMaxSec`; quick tasks are capped at `[lab] quick_timeout_min` and labd also stops them itself |
| `est_h` | wall estimate for ETAs and the EC2 estimate |
| `retries`, `resume_argv` | requeue ordinary task losses up to `retries` times with `resume_argv`; spot losses, detected host reboots and planned EC2 downs requeue without spending retries |
| `produces` | `{key: path relative to outputs}`; on success the core copies the file into the artifact cache |
| `hidden` | wrap in `scripts/hidden.sh` (private Xvfb), local host only |
| `rlimit_as_gb`, `cwd`, `env`, `meta` | address-space limit (the training ceiling), working dir, extra env, kind-private data |

**ctx** (`Context`) offers:
- `resolve_commit(tree, ref)`: an exact sha. A dirty tree becomes a `git stash create` commit, protected by `refs/labd/snap/<sha>` and flagged `dirty`; untracked files are not included.
- `binary(tree, commit, name, ...)`: an artifact key that also records how to build it.
- `artifact(key)`, `path(spec, value)`, `event(name, ...)`.
- `probe_prefix(slot)`: run-study slot plus idle priority, for seconds-long probes.
- `l3_groups()`, `output_signature(globs)`, plus `repo`, `python`, `lab_dir` and `run_study`.

**Artifacts and providers.** When a job needs a key that is not cached, the core asks a
provider (`labkit/providers.py`, or a `PROVIDERS` dict in a kind module) for a job spec
that produces it. It submits that job once, and dedups across waiting jobs. `binary:`
becomes a `build` job and `source:` a `git archive` command job. A failed provider aborts
every job that waits on it.

### Writing a kind

```python
from labkit.core import Kind, Task, Abort, Spawn

class Sweep(Kind):
    name = "sweep"
    def validate(self, spec, ctx):
        spec.setdefault("values", [1, 2])
        spec["binary"] = ctx.resolve_commit(ctx.path(spec, "."))   # pinned now
        return spec
    def plan(self, job, ctx):
        key = ctx.binary(job.spec["binary"]["tree"], job.spec["binary"]["commit"], "voxel_census")
        return [Task(name=f"v{v}", argv=["{input:%s}" % key, "1", f"set=x={v}", "run={out}/run"],
                     inputs=[key], l3=True, liveness=dict(minute_file="run/status", stall_min=30))
                for v in job.spec["values"]]
```

The test file defines one such kind (`test-relay`, with a preflight and a `Spawn`) and runs it
end to end with no core edit.

## v1 kinds

- **command**: any headless argv with resources, the escape hatch. `binary = {commit,
  name}` adds a cached build as `{bin}`. A windowed `--gpu-target window` is refused unless
  `hidden = true`. `files = {local = "{job}/inputs/NAME"}` (or a list of local paths, staged
  to `{job}/inputs/files/NAME`) stages files or dirs to a remote host as the batch kind stages
  its inputs: argv names the local path (relative to the submitter's cwd, or absolute) and a
  remote run gets the staged copy's path; a `.toml`'s relative include/path references come
  along; local hosts use the files in place. `gpu = true` (also on cargo-test) takes the GPU slot
  (GPU, under Placement).
  Optional `prebuild = [argv...]` with an explicit `gpu` lane plans a CPU-only
  `<task>-prebuild` followed by the ordinary GPU task. Both use the declared
  threads/memory and the same cwd on the same host; separate units, logs and
  result files reuse cancellation, pause, retries, timeouts and restart recovery.
  The gap between phases holds no resources. GPU budget/guards apply only to
  the second phase. `timeout_h` is per phase; `{out}` is phase-specific, so shared
  build products belong in cwd or `{job}`. Usage and examples:
  `scripts/lab/README.md` (Build before reserving the GPU).
- **build**: `cargo build` of one target at one commit, cached as `binary:<commit>:<arch>:<target>`.
  It runs `labkit/snaprun.py` as a task. Other arches build natively on their host from a
  `source:<commit>` archive (EC2).
- **cargo-test**: a suite (default `cargo nextest run --workspace --exclude cubarium-gpu`)
  in a build slot (local) or snapshot tree (remote), on desktop or eidolon. Remotes use the same `source:<commit>` archive
  provider as cross-arch builds, unpack into the held shared target's one checkout
  (`<root>/checkouts/target`, `-2`; LABD-CHECKOUT, scripts/lab/README.md "Remote disk"), and keep a warm
  `<root>/target` across commits/suites. The exit status is the verdict; logs are fetched.
  Same-arch binary builds still run locally and populate the shared artifact cache.
- **ab**: `scripts/studies/ab.py`'s guards, imported. Each arm is pinned at submit (tree,
  commit, optional `bin`, otherwise a cached build). Preflight is `ab.arm_inputs` in pinned
  mode, so configs come only from the arm's tree at its commit, followed by
  `ab.preflight`: the resolved `expand=`/`params=` diff, `expect`, and the identical-arm
  refusal. Config includes/path inputs are materialized from the same arm's pinned commit,
  preserving their relative layout. The early stage is one L3 task per arm and seed,
  eligible for desktop or eidolon by default. Naming `ec2` selects its configured native
  architecture for the whole job, including every seed, arm and continuation; mixed
  host lists keep that architecture rather than comparing arms on different platforms.
  Local x86 binaries still run config expansion/diff in preflight. Each ARM arm binary
  is built natively from its `source:<commit>` archive and cached per commit/arch;
  simulations wait for both builds. A supplied arm binary is used for local preflight,
  while ARM simulations build from that arm's pinned source commit.
  Remotes receive the cached binary (or supplied binary),
  that arm's config bundle, and only its own load checkpoint. `ab.early_read` is the
  identical-results tripwire. Continuations load only their own checkpoints, after
  `ab.unchanged`. `ab.py` stays a working CLI.
  A run that is lost after its retry, fails, or stalls does not abort the job (2026-10-11:
  one eidolon reboot had killed eight healthy desktop runs). The stage waits for its other
  runs. A lost early run drops that seed from every arm's continuation (logged in
  `early.log`); a lost continuation leaves the rest running. The job finishes `done`, and
  the first line of its summary, which is its reason in `lab status`/`lab wait`, names the
  missing runs; the summary then lists each one (arm, seed, stage, state, reason). A stage
  with no seed whose every arm finished aborts: there is nothing to compare.
- **batch**: `scripts/studies/batch.py` as one L3 task of `parallel` instances, charged `parallel × threads`,
  on desktop or eidolon by default, or the configured EC2 architecture when `hosts`
  names `ec2`. EC2 batches use `binary = {tree, commit}` for the native cached build;
  a bare `bin` lacks a source commit and is refused for another architecture.
  Tools, binaries, config dependencies, saved starts and their
  founding census, required rosters, policies and genomes are staged through the same
  transport. A cached binary's config comes from its pinned tree. Its
  run-study slots wrap inside the CPU set labd gives it. It keeps policies, starts and
  `--resume`. A lost batch is retried once with `--resume`, and `resume = DIR` continues an
  old one. Outputs live in `batch-task/batch`, with wrapper logs in `batch-task`;
  saved manifest commands and input paths are remapped when resuming on another host.
- **library**: grows saved starts from a pinned commit, one resumable L3 task per seed,
  and publishes complete, liveness-checked checkpoints at the requested `ages` (simulation
  minutes). `lab library` lists them; A/B specs use `start_library` to fork both arms
  from the same grown save. This is implemented in `labkit/kinds/library.py` and
  `labkit/library.py`; see `scripts/lab/README.md` (Forks from the saved-start library).

## Placement

`labkit/hosts.py`. Per host, usable threads = `min(floor(cpus × max_cpu_fraction), cpus −
reserve_cpus)`, and each L3 group gets its share of those threads in proportion to its
size. Running tasks across **all** jobs are charged. An `l3` task goes to the first
preferred group with room, and its affinity is that group's CPUs. Only single instances
need one group (Wrysk 2026-10-20): an `l3` task of several equal instances that no one group
can hold is packed over the groups, first fit in preference order, as many instances per group
as its room takes. Each instance is charged to its own group (`tasks.grp` holds the
per-instance list, e.g. `[0, 0, 1]`), the task's affinity is the union of those groups, and
`taskwrap.py` exports `LABD_INSTANCE_CPUS` (one CPU list per instance, `;`-separated) so the
task's launcher pins each instance inside its group: `batch.py` keeps each world in one group
and never runs more worlds in a group than labd gave it. Finished worlds give their places
back (Wrysk 2026-10-27: a batch's finished worlds held their threads until the last one ended):
`taskwrap.py` also exports `LABD_RELEASE_FILE` (`<lab dir>/released.json`, removed when an
attempt starts), and once no world is queued `batch.py` lists there, as
`{"released": [instance index, ...], "instances": N}` written atomically, each instance whose
group now runs fewer worlds than labd gave it. A released instance stays released. For local
tasks labd reads the file whenever it computes usage (so a restart keeps it) and drops each
released instance's share, threads/instances, from that instance's group; memory, GPU and the
task's affinity are unchanged, and a missing or garbled file releases nothing. A remote task's file
rides on the remote status poll (every `remote_poll_s`, default 30 s), and labd keeps the union of
every set it has read in the task's `live` state, so a failed or garbled read keeps the last known
set. `lab status` notes the freed threads. A single instance larger than every
group still never fits. Other tasks float, and
their threads count against every group in proportion. Memory is checked against
`max_mem_gb`, and on the local host against live MemAvailable minus `reserve_mem_gb`.
A task's `mem_gb` is only this placement charge (each unit's MemoryMax is the host's
`max_mem_gb`), so ask what the task really uses: every task's measured peak (private resident
memory of its process tree, sampled every 2 s by taskwrap) is `mem_peak_gb` in its rc.json and
in the task-done/failed event. Wrysk 2026-10-12: no job asks 16 GB unless it needs it.
With `external_load`, the load labd does not own (loadavg minus labd's threads) is
charged too: on the local host every tick, on a remote host at each probe. A task that
cannot fit on any host even when idle aborts its job at plan time. Otherwise it waits
(priority, then FIFO, with backfill).
A running task past its finish estimate is planned to end `overdue_grace_min` from now, sliding each
pass; `lab estimate JOB[/TASK] --left H` sets its end instead (scripts/lab/README.md, Scheduling).
Among eligible hosts that fit, prefer the most free threads: usable threads minus all
running labd tasks and external load. Eligible means the host has what the task needs (tools such
as nextest, local files, the GPU, one machine for a timing job; `scripts/lab/README.md`, Needs, not
hosts); a `hosts` pin is rare and explicit (Wrysk 2026-10-28). EC2 remains opt-in and approved.

Lanes. Normal tasks need every charged thread inside usable. Two lanes may go above it,
each into its own pool, so neither takes the other's threads:
- **build**: build and cargo-test tasks, up to the host's `build_overcommit_threads`.
- **quick** (Wrysk, 2026-10-11): tasks with `quick = true` (or `lab quick -- CMD...`), up to
  `quick_overcommit_threads`. Quick is a setting, not a priority. A quick task ignores
  reservations held by waiting large tasks and holds none itself. It tries local hosts first
  and goes elsewhere only when no local host fits even with the pool. Its timeout is capped at
  `[lab] quick_timeout_min` (default 15); past it labd stops the task and fails it with
  "exceeded the quick limit", so a slow job shows it was never quick.
Memory, L3 groups and idle priority are the same for every lane. Tasks that run in a
literal local directory (a `cwd` without placeholders and no `remote_argv`, as command jobs
default to on local hosts) also try local hosts first; every other task keeps the
most-free-threads order.

- Desktop: SCHED_IDLE plus nice 19 for every task (the effect of `chrt -i 0 nice -n 19`),
  group 1 preferred over the V-cache group 0, and 4 CPUs plus 12 GB reserved for Wrysk.
- Remote hosts report their own L3 groups and load, from their own sysfs. Desktop CPU
  numbers never go to eidolon: a task carries a group index, and `taskwrap.py` resolves it
  on the host.

### Why a task waits (history)

Each pass rewrites a pending task's reason; history (labkit/history.py) classes the time spent under
each reason into the execution's `wait` JSON, `{class: seconds}`. A thread wait that takes a
reservation states its cause after `(reserved)` (LAB-WAITWHY, 2026-10-29, for
design/labd-advisor-2026-10-28.md section 1): `host full`, `no room in one L3 group`, or `behind a
reservation for JOB/TASK (+N more)`, classes `host full`, `group room` and `behind reservation`. The
cause is the reserved host's: `fits` refused there (misfit tells host from group), else EASY
backfill's `late_reservations` + `backfill_group` named reserved tasks it would delay. Rows from
before keep class `reserved`, which also still covers the quick pool. Labelling only: placement,
reservations, backfill and preemption read none of it. `lab history --waits [--hours N]` sums wait
thread-hours per host and class.

### Preemption

Wrysk, 2026-10-18: "can you get the water table runs to preempt long jobs?", then "lets make
the change. this has come up a few times before". Code: `labkit/preempt.py`; tests:
`tests/test_preempt.py`.

A waiting task of a job that may preempt, and that fits no host as things are, freezes enough
running tasks of **strictly lower priority** (job + task priority) on one host to fit, runs, and
the frozen tasks are thawed when capacity returns. The simulators count ticks, not wall time,
so a frozen run's results do not change; it only finishes later.

- **Opt-in.** `preempt = true` on a job spec, or `lab priority JOB N --preempt` for a job
  already queued (it also sets the priority; `--no-preempt` takes it back). Each preempting
  task needs `0 < est_h <= [lab] preempt_max_est_h` (default 2), so long work never freezes
  long work; a task outside that waits normally, with `preempt refused: ...` in its reason.
  `preemptible = false` on a job spec protects its tasks.
- **Never frozen:** builds and cargo-tests (a build holds its snapshot tree's lock; a frozen
  test suite would hit its own timeouts), quick tasks (time-capped minutes), EC2 tasks, tasks
  of jobs that are not running, and systemd tasks with a `timeout_h`: the unit's RuntimeMaxSec
  counts frozen wall time and systemd 262 refuses to change it on a running unit (tested), so
  such a task would be killed for time it spent frozen. Setsid tasks have no wall timeout and
  may be frozen with one.
- **Mechanism.** Local systemd units: `systemctl --user freeze/thaw` (the cgroup v2 freezer;
  the state is read back from `FreezerState`). Eidolon (setsid): SIGSTOP/SIGCONT to the
  child's whole session (`pkill -s`; taskwrap starts the child as a session leader) over the
  usual ssh path; a setsid task sits in its ssh session's root-owned scope, so the cgroup
  freezer is not available there. taskwrap itself keeps running (it only waits on the child).
  Every launcher's stop thaws first: systemd refuses to stop a frozen unit, and a stopped
  process acts on SIGTERM only once continued.
- **Accounting.** A frozen task stays `running`. Its memory stays charged everywhere. Its
  threads stay charged for every task except a preempting task of higher priority than it, so
  no other work can take the threads it is waiting to get back, and jobs that do not opt in see
  exactly the old capacity. A preempting task first uses threads of tasks already frozen below
  it, and freezes more only when that is not enough. External load: the desktop measures it
  from cgroup CPU use, where a frozen unit uses none; a remote host's loadavg-based figure
  counts a frozen task's threads as labd's with a weight that decays over a minute, as the
  1-minute load average forgets a task that stopped being runnable.
- **Victim choice.** On each eligible host (not EC2, no waiting reservation ahead of the task,
  upload slot free), victims are added lowest priority first; then tasks not nearly done
  (known remaining time above `[lab] preempt_nearly_done_min`, default 15) before nearly done
  ones; then the largest (fewest tasks); then the most time left (unknown counts as most). The
  set is pruned of any victim not needed, so L3 placement frees threads in the group the task
  lands in. Across hosts the set with the lowest top priority, then fewest tasks, wins.
  Memory never improves by freezing, so a task that does not fit memory freezes nothing.
  A failed freeze thaws that attempt's victims and pauses new preemption on the host for
  `[lab] preempt_retry_s` (default 300).
- **Clocks.** Liveness is not checked while frozen, and a thaw moves the stall timer's
  `since` on by the frozen time. Quick time caps subtract frozen time. A task frozen for
  `[lab] max_freeze_h` (default 3) in all is thawed regardless, may not be frozen again, and
  the job that froze it gets a `preempt-expired` event (`lab wait --any-new` wakes on it).
- **Thaw.** Each schedule pass places waiting tasks first, then thaws frozen tasks in priority
  order (then the longest frozen first). While the task that froze it still runs, a frozen task
  thaws only when it fits by real capacity, external load included. Once that task has ended
  (any outcome: done, failed, cancelled, lost), the frozen task is a paused running task and
  thaws as soon as labd's own tasks leave room for it in its group; a later preempting task
  placed in its threads takes over the claim.
- **State and restart.** The record is in the task row's `live` JSON (`frozen` = at / by /
  reason while frozen, `frozen_s` = earlier frozen seconds of this attempt), written before a
  freeze and cleared after a thaw. On start labd re-asserts every recorded freeze and thaws every
  other running task (a no-op for a running one), so no task can stay frozen without a record.
- **Visibility.** `lab status` marks `FROZEN <time> by JOB/TASK` on running tasks and counts
  frozen threads per host; `lab top` marks them too. Events: `task-frozen`, `task-thawed`
  (`reason`: capacity returned, the preempting task ended, max freeze, stopped while frozen),
  `freeze-failed`, `thaw-failed`, `preempt-expired`, `frozen-reconciled`, `priority-changed`.
- Use it for short checks (minutes to an hour or so) that would otherwise wait hours behind
  long studies; never for long studies.

### Pause

Wrysk, 2026-10-20: he froze a running unit with `systemctl --user freeze` to free the desktop,
labd still charged its 12 threads, and higher-priority GPU jobs waited ~4 h for idle capacity.
Code: `labkit/preempt.py` (record, rule), `Daemon.pause_control` / `Daemon.watch_freezer`;
tests: `tests/test_pause_gpu.py`.

- **Commands.** `lab pause JOB` freezes the job's running tasks and holds its pending ones
  (job spec `paused`); `lab pause JOB/TASK` freezes one running task. `lab resume` undoes either.
  Same mechanism as preemption (cgroup freezer for systemd units, SIGSTOP for setsid). EC2 tasks
  are refused (the host bills while they wait). A systemd task with `timeout_h` may be paused,
  but its RuntimeMaxSec keeps counting (the `task-paused` event says so).
- **Accounting.** A paused task gives its threads back to every task; its memory and GPU slot
  stay charged (the process keeps them). The thaw pass never thaws it, `max_freeze_h` never
  expires it, and paused time does not count towards `max_freeze_h`. Liveness, quick caps and
  the stall timer treat it as frozen.
- **From outside.** Every `[lab] freezer_poll_s` (10) labd reads `FreezerState` of its local
  systemd units: a unit frozen from outside is recorded as paused (`by = "external"`), and a
  recorded freeze or pause whose unit was thawed from outside is cleared. At start this runs
  before the freeze reconcile, so a unit frozen while labd was down stays frozen and paused
  instead of being thawed as an unrecorded freeze.
- **Resume rule: run now and count it.** The task thaws at once and its threads are charged
  again even if that oversubscribes the host; labd then starts nothing new there until the load
  is back under the limit. Waiting for room instead could keep a task he resumed (and the memory
  and GPU it holds) stopped for as long as whatever took its threads runs: the same fault in
  reverse. labd's tasks run at idle priority, so a short oversubscription only time-slices
  labd's own work. Exception: a task that a still-running preemptor had frozen returns to that
  freeze and thaws when its room returns, as before the pause.
- **State.** The preemption record in the task row's `live` JSON, plus `frozen.paused = {at, by}`
  while paused and `paused_s` (earlier paused seconds); no schema change. Events: `task-paused`,
  `task-resumed`, `pause-failed`, `job-paused`, `job-resumed`, and `task-thawed` on a thaw.
  `lab status` marks `PAUSED`, and the hosts line counts paused tasks' freed threads.

### GPU

- **Slot.** `gpu = true` (or `"5090"`) selects the 5090; `"5080"` selects the display GPU,
  and `"3070"` selects wardian's GPU. Named lanes come from `gpu_lanes` in host inventory;
  legacy `gpus` inventory falls back to the 5090 lane. The 5080 requires a positive
  `vram_gb` budget; the 3070 always shares by budget, and the 5090 shares only with
  `gpu_share = true`. A running, frozen or paused GPU task keeps its claim.
  Sharing, VRAM guards and timing rules are in `scripts/lab/README.md`.
  A task kept off every host only by a taken GPU waits as `waiting for
  the GPU on HOST` and reserves no CPU threads.
- **Lane.** A GPU task of at most `[lab] gpu_lane_max_threads` (8) threads that fits a host now
  is not held back by that host's reservations when every reservation it would otherwise have
  to respect is held by a CPU-only task that would fit beside the host's GPU tasks (this one
  included) once labd's other work there has ended, by labd's capacity alone
  (`hosts.gpu_lane_ok`). A reservation held by a waiting GPU task blocks it as before.
- **Starvation bound.** A reserved CPU task always fits beside the host's GPU tasks, so no
  stream of GPU work can hold it back: it starts at the latest once the CPU work running ahead
  of it (and the reserved tasks ahead of it) has run, as without the lane. What the lane can
  cost it is the time between the moment it would have fitted a partly drained host and the
  moment the host has drained enough to take it beside the GPU tasks: bounded by the run of
  the CPU tasks already running there, never by GPU arrivals. Outside load (which `fits` still
  counts) is the exception: a reserved task that fits beside the GPU tasks only without it waits
  for a GPU task to end, at most one GPU task per slot at a time.
- **Flagging and the fault guard** (2026-10-21 desktop freeze: three unflagged GPU jobs ran while
  the kernel logged NVRM Xid 109 for 30 minutes). `lab submit` infers `gpu = true` from a spec's
  argv, scripts and binaries, every planned task gets the same check, `gpu = false` opts out; labd
  watches the kernel log and GPU task logs and, on a fault, stops the affected lane's GPU tasks and
  holds that lane until `lab gpu resume LANE` (for example `desktop-5080`). Other lanes
  and CPU work continue. Rules, sources and commands: `scripts/lab/README.md`
  (GPU); code `labkit/gpuguard.py`; tests `tests/test_gpu_guard.py`.

### Releasing idle ComfyUI memory

A local host's optional `evict` list contains entries with `name`, `kind = "comfyui"`, an
HTTP base `url`, and an optional `gpu` lane. The desktop uses it when live RAM stalls a
task or a task needs the 5090. labd checks that both ComfyUI queues are empty immediately
before asking it to unload models and release memory, at most once per entry per minute.
Pending tasks show the result in their wait reason as the worker completes. Each release
attempt has an `evict-release` event, with free VRAM readings in bytes when available for GPU requests.

HTTP runs on labd's worker pool with up to two seconds per call. Pending-task requests
run asynchronously. Before a GPU launch, labd can spend up to seven seconds total in a
scheduling pass on the handoff, including up to five seconds of VRAM sampling after the
request. The existing GPU guard decides admission. An unavailable or busy ComfyUI, a failed
request, or an unchanged VRAM reading lets an admitted task launch.

## Execution, restart, reconcile

Every task runs `labkit/taskwrap.py LAUNCH.json`, which:
- removes `DISPLAY`, `WAYLAND_SOCKET` and `HYPRLAND_INSTANCE_SIGNATURE`;
- sets `WAYLAND_DISPLAY` to a socket that does not exist, because an unset value falls back
  to `wayland-0`;
- sets `CLAUDECODE=1`, so the cubarium binary refuses windows;
- applies affinity, idle priority and the rlimit, then runs the child;
- verifies its threads' affinity after two seconds;
- writes `rc.json` atomically when the child ends.

Launchers:
- **Local:** `systemd-run --user --collect --unit=lab-<job>-<task>`, with `MemoryMax` set
  to the host ceiling and `RuntimeMaxSec` from `timeout_h`. Restarting labd never touches
  a task, and an OOM stays in that one unit.
- **Eidolon:** probed 2026-10-10. `systemd-run --user` works there, but `Linger=no`, so the
  user manager and its units stop with the last session. `launcher = "auto"` therefore uses
  setsid plus pid files there, and the `host-up` event says so. Enabling linger on eidolon
  (`loginctl enable-linger`) is Wrysk's call; after that `auto` picks systemd.
- **Remote hosts:** scripts go through `ssh HOST 'bash -s'`, so fish login shells are fine.
  Tools and artifacts are copied under `root` (`~/cubarium-train/lab`), and outputs are
  incrementally rsynced back after remote task probes. Workers fetch into isolated staging
  directories seeded from the previous mirror with independent inodes (reflinks where
  available). The loop publishes a successful mirror only while its attempt/host/generation
  token still owns the task's outputs. A loss or tail move fences older mirrors before its
  synchronous fetch and before another attempt takes over; late results are discarded.
  Progress hooks read the accepted local mirror, and mirror-based liveness only judges a
  fresh successful fetch, excluding time spent waiting for the transfer slot or worker.
  At task end a full fetch includes wrapper
  logs/status; a fetch failure leaves the task and remote copy available for retry.
  Only after a successful fetch and persisted task result are remote task outputs removed.
  Shared job inputs are removed when all tasks on that host have fetched their results.
  `taskwrap.py` resolves the L3 group from that host's sysfs and applies idle class/nice 19.

**Transfers never run on the daemon loop** (`labkit/transfer.py`; 2026-10-12, nine resumes
each hit the 600 s upload timeout in turn and froze labd from 22:13 to 00:12):
- A remote launch is prepared on the loop against a recorder that lists its uploads and remote
  writes (tools, inputs, outputs, staged files, args, `batch.json`, `launch.json`). A transfer
  worker replays the list; the task stays `pending` with reason `staging on HOST`, and its
  threads and memory stay charged to that host. When the worker's result comes back through
  the queue, the loop marks the task running and starts the unit. Workers never write sqlite.
- One stage at a time per remote host (the home line is the bottleneck); a task that fits a
  host whose slot is busy waits for it. Output mirrors (`rsync` home at each remote probe and at
  task end) run in the same workers, one per task and `fetch_workers` in all. Requests retain
  FIFO order across polls and hosts; final fetches take priority over queued progress
  fetches. Finishing a fetch serves queued requests before a just-served task can reclaim
  its slot, so every task gets a mirror within a bounded number of completed transfers.
  A tail move's
  progress check reads that mirror; only the fetch after its stop, a loss and EC2 `down` still
  fetch on the loop (downloads).
- A stage in flight is in memory only: after a restart its task is `pending` and stages again
  (rsync resumes); it is never half-launched, because the unit starts only on the loop after
  the uploads landed and the row says `running`.
- A staging failure (upload, timeout, ssh) puts the task back to `pending` without spending a
  retry and emits `stage-failed`; the host is skipped for `transport_backoff_s`, doubling per
  failure in a row up to `transport_backoff_max_s`. An ssh failure (255) or timeout of the
  remote start command is **uncertain**, because the process may already have started.
  Its pending row retains the host, unit and start time with `start uncertain:` in its reason;
  it keeps its resource reservation and cannot stage or launch again, including after a
  daemon restart. Polls reconcile `rc.json`, the unit or wrapper pid: a process or result
  adopts the attempt as running; an explicit absence requeues without spending a retry.
  A failed/missing probe, or a fresh setsid launch with no pid yet, leaves it uncertain.
  Cancellation stops uncertain launches too; a confirmed EC2 loss requeues them.
  Upload timeouts are `upload_base_s` plus the bytes at `upload_floor_mb_s`.
- **A resume sends only what resuming needs:** everything outside `ckpt/` folders (args,
  `end_minute`, `status`, `census.csv`, vitals, logs, `batch.json`: what `resume=`,
  `census_resume.py` and `batch.py --resume` read, under 1 MB for a run) and, per run (each
  batch child), its newest complete checkpoint only. Complete: an `mNNNNNN` folder (never
  `.partial`) with a readable unsigned 64-bit integer `minute` matching its name and all
  three nonempty layer files (`world.bin`, `flora.bin`, `fauna.bin`), as written by the
  simulator's atomic checkpoint writer. The same predicate in `transfer.checkpoint_minute`
  is used by discovery, census stitching, S3 push and S3 pull validation. A resuming task
  whose runs all have their own checkpoint does not upload the checkpoint it started from
  (an `ab` continuation's early checkpoint). Batch resumes still stage their original
  starts, because `batch.resume` validates those inputs before choosing child checkpoints.

On start the daemon:
- resets jobs that were mid-preflight back to `inputs` (preflights are seconds-long);
- probes hosts;
- polls every running task and uncertain start: `rc.json` means ended, a live unit or process means still
  running, and neither means `lost` (requeued if retries remain).

A host reboot today: its tasks are lost, then retried once from their latest fetched
checkpoint (`ab` and `batch` set `retries = 1` with a resume form). A task lost again is
final. For `ab` that run is dropped and the job keeps the rest; other kinds abort on it.

`lab status` reads sqlite directly, so it works with the daemon down.

**Builds never touch a live checkout.** Local builds and cargo-tests run in one of a fixed
pool of build slots (`[build] slots`, default 4: labd's peak of concurrent local build-lane
tasks), persistent detached worktrees at `$LABD_CACHE/slots/<k>`, each with its own
`target/` subvolume. Nothing is made or deleted per commit: making and deleting a tree per
commit kept the build drive in garbage collection (2026-10-22). A job leases a slot with
`flock` (`snaprun.py`, "Build slots"): the slot already at its commit (shared with any other
job there), else the free slot whose commit differs in the fewest files (ties: most recently
used), else the least recently used, else a slot not yet made. It resets the slot in place
(`git update-index --refresh`, `git checkout --detach --force <sha>`, `git clean -ffdx -e
/target`): git rewrites only the paths that differ, stamping them now, newer than every
artifact in the slot's target, so cargo rebuilds exactly the crates whose sources changed. A
build holds the lease through its artifact copy; a cargo-test, whose suite runs in the slot,
to its end (the command inherits the lease). The scheduler starts no more distinct local
commits than there are slots ("waiting for a build slot"); a lease that still finds every
slot busy waits `[build] slot_wait_s` (900) and then fails the task with exit 75, never
making a tree. A new slot's `target/` is seeded once: a snapshot of the newest seed target
(`seed_targets`; main's) when it is a subvolume, else `cp -a --reflink=always` of its
profile, else cold; then the slot's source mtimes are aligned with the seed's source tree
(identical files take its mtimes, the rest are stamped now). A slot is never reseeded or
realigned. The nightly sweep (`scripts/host/sweep-build-cache.sh`) prunes stale units inside
slot targets under each slot's lease. Reflinks and snapshots need one filesystem: with the
build drive mounted, `$LABD_CACHE` is `/build/labd`, beside the checkouts' targets in
`/build/targets` (`scripts/seed-target.sh`). `/tmp` and tmpfs are refused for the state,
cache, slots, trees and outputs. A commit made in the source checkout during a build cannot
reach it (tested).

With `slots = 0`, and on remote hosts, each commit gets its own snapshot tree under
`trees/<sha16>` instead, seeded the same way, and a janitor keeps the newest `keep_trees`.
With slots on, every tree left under `$LABD_CACHE/trees` drains through the paced janitor,
one delete per tick.

## State model

`~/.local/state/labd/` (`$LABD_STATE`):

- `labd.sqlite` (WAL) with these tables:
  - `jobs`: `id`, `kind`, `state`, `spec`, `kstate`, `out`, `reason`, `summary`, times;
  - `tasks`: `job`, `name`, `state`, `spec`, `host`, `grp`, `unit`, `launcher`, `rc`, `reason`, `attempts`, `live`;
  - `artifacts`: `key`, `path`, `sha256`, `meta`;
  - `recipes` and `providers`;
  - `approvals`;
  - `kv`: EC2 state, host probes, the event sequence.
- `events.jsonl`, `incoming/`, `control/`, `rejected/` and `labd.lock` (one daemon per
  state dir).
- `$LABD_CACHE` (`/build/labd` when the build drive is a mounted btrfs, else `~/.cache/labd`;
  the installed unit pins it) holds `artifacts/`, `slots/` and (draining) `trees/`.
- Job output goes to `runs/lab/<job-id>/` (`$LABD_RUNS`): the kind's files, `.lab/<task>/`
  (`launch.json`, `pid.json`, `rc.json`, `wrap.log`), `summary.txt` and `DONE` (the reason).

Job states: `submitted → inputs → preflight → running → done`, with `aborting →
aborted|cancelled` on an abort or cancel. A bad spec becomes `rejected`, and a kind error
turns into an abort with `lab-error.log`. Task states: `pending → running → done | failed |
cancelled | stalled | lost`, or `skipped`. Staging is not a stored state: a staging task is
`pending` in sqlite and held in the daemon's memory until its uploads land.

## Event schema

One JSON object per line, appended by the daemon only:
`{"seq": N, "ts": "2026-10-10T07:07:55", "t": epoch, "event": NAME, "job"?, "task"?, "host"?, "reason"?, ...}`.

| Event | Extra fields |
|---|---|
| `daemon-start` / `daemon-stop` | `pid`, `running_tasks` |
| `submitted` / `rejected` | `kind`, `name`, `parent` (a provider job) / `reason` |
| `planned`, `input-wait`, `artifact` | `tasks`; `key`, `provider`; `key`, `path` |
| `preflight-ok` / `preflight-abort` | `reason` |
| `staging` / `stage-failed` | `task`, `host`, `mb`, `ops` / `reason`, `attempts` (unchanged), `retry_in_s` |
| `started` | `task`, `host`, `group`, `unit`, `launcher` |
| `task-done` / `task-failed` / `task-lost` / `task-stalled` / `requeued` / `spawned` | `task`, `rc`, `reason` |
| `aborting`, then `done` / `aborted` / `cancelled` | `reason` (the DONE text), `out` |
| `revived` | `tasks` (an aborted job's lost and skipped tasks, or a done or aborted job's host-shutdown kills, requeued by `lab revive`) |
| `stopped` / `band-stopped` | `rule`, `action`, `reason` / `task`, `pair`, `reason` (a band stop rule decided that fork pair) |
| `host-up` / `host-down` | `host`, `launcher`, `detail`; for EC2 `instance`, `hours`, `est_usd` |
| `approval-needed` | `approval`, `jobs`, `instance_type`, `price_usd_h`, `local_eta_h`, `ec2_eta_h`, `est_usd`, `command` |
| `approval-granted` / `approval-withdrawn` | `instance_type`, `max_hours`, `max_usd` |
| `ec2-launching`, `ec2-limit`, `ec2-auth-expired`, `ec2-down-failed`, `ec2-error`, `ec2-orphan` | details (`ec2-limit` adds `limit_h`, the hour it fired at) |
| `ec2-down-home` / `ec2-down-stays` | `task`, `reason` (the down's), `from_minute` / `why` it stays EC2-only |
| `ec2-s3` / `s3-checkpoint` | `instance`, `bucket`, `capable`, `detail` / `task`, `checkpoints` ({run: mNNNNNN}) |
| `task-frozen` / `task-thawed` | `task`, `host`, `by_job`, `by_task`, `priority`, `reason` / `reason`, `frozen_s` |
| `freeze-failed` / `thaw-failed` / `preempt-expired` | `task`, `host` / `reason` / (the freezer's `job`, `task`) `victim_job`, `victim_task`, `reason` |
| `frozen-reconciled`, `priority-changed` | `host`, `tasks` / `priority`, `was`, `preempt` |
| `control-error`, `tree-pruned` | |

`lab wait --any-new` wakes on the terminal job events, `approval-needed`,
`ec2-auth-expired`, `ec2-down-failed` and `ec2-limit`. It reads the file from its own
offset every `--interval` seconds (default 20). The standard library has no inotify, and a
sleep loop costs nothing.

## EC2 approval flow

`labkit/ec2.py`, driving `scripts/aws-graviton.sh up|status|down`.

The `hosts.toml` EC2 types are candidate sizes, smallest first. labd compares total
cost and ETA for candidates that can host every eligible task and required build,
using a longest-first greedy schedule within usable threads and memory. It picks the
shortest ETA within `cost_tolerance`
(default 10%) of the cheapest cost, then the fewest CPUs. Approval requests include
the comparisons and the chosen type's fallback; `--type` overrides the choice and
uses that type's own fallback. The actual launched type sets capacity and cost.
Each option and the chosen approval report `fill_profile`, `fill_mean` and `idle_usd`,
including setup and serial builds. `lab status` prints fill segments and idle cost;
unknown task durations leave fill unknown. These add information, no approval gate.

**Budget** (`labkit/budget.py`): Wrysk's grants (USD plus his words, `lab budget grant USD
--note TEXT [--at ISO]`) and one spend row per terminated instance (hours × configured spot
price; the AWS bill is the truth). Remaining = granted − spent − committed, where a running
approval commits its `max_usd` less what it has spent. `lab approve` and the daemon refuse an
approval over the remaining budget before launch; the budget never stops a running instance.
`lab budget` lists grants and spend; `lab status` shows what is left.

**Transfer** (2026-10-20: October's EC2 egress, ~200 GB of mirrored census checkpoints, cost
more than the spot compute): every EC2 -> home rsync runs with `--stats`, and the bytes it
received go into `ec2_egress` with the instance. Per UTC month, GB past
`[ec2] egress_free_gb_month` (100) cost `[ec2] egress_usd_gb` (0.09); that sum is its own
`transfer` line in `lab budget` and counts as spent. A running instance's share (the month's
bill less the bill without its bytes) also counts against its approval's `max_usd`. Egress
labd did not measure (before 2026-10-20) goes in with `lab budget transfer GB --note TEXT
[--at ISO]`. Approval requests show this month's GB out and the price of the next GB.

1. **idle → approval-needed.** This happens when pending tasks may run on EC2 and either
   only EC2 fits (a job names `ec2`, or the arch is aarch64), or the local queue estimate
   exceeds `suggest_after_h` and the EC2 estimate is shorter. The estimate is
   the greedy simulation makespan plus the estimated
   time of all uncached native builds, then `setup_h`. Required builds count once per
   binary key, even before their provider tasks are planned; cached binaries add no build
   time. Distinct builds are estimated serially, conservatively. A simulation job's
   `est_h` supplies its task wall estimate; build recipes default to 0.25 h per commit.
   The cost is that estimate
   × the assumed spot price in `hosts.toml`. One request opens with
   `lab approve ec2 <id> --max-hours H --max-usd D`, and labd never calls `up` without
   it. The request is withdrawn if the eligible tasks go away.
2. **Approve → launching.** labd runs `up -n 1 -t TYPE,FALLBACK --hours ceil(H)`, so the host's own
   shutdown timer backs up the limit. One approval buys one launch. The host starts that timer at
   boot, during `up`; labd counts the instance's hours (and dollars) from the moment it asks, just
   before `up` runs, so its clock never starts later than the host's. The launch timeout
   (`launch_timeout_s`, 900) counts from `up` returning: a slow `up` is not "never became ready".
3. **launching → up.** Once `status` shows the instance running with an IP and the host
   is bootstrapped, the instance becomes the schedulable host `ec2` over ssh (key
   `~/.ssh/cubarium-aws.pem`, `python3.11`, setsid launcher).
   Its L3 groups are probed on that host before scheduling simulations, again when
   restoring the daemon connection, and periodically while up.
4. **While up:**
   - When elapsed hours reach H less `limit_margin_min` (15; `ec2.DEFAULTS`, `Ec2Pool.hour_limit`),
     or hours × price plus the instance's transfer share reach D, labd emits `ec2-limit` and runs
     `down`. The margin leaves the fetch home time to finish before the host's own timer halts it
     (2026-10-28: the timer fired at 16:09, labd's check at 16:11, and every fetch failed). The
     margin takes at most half the approval, so an approval under twice the margin runs half its
     hours rather than downing at once. Tail-move drain caps (`limit_left_h`) use the same hour.
   - **Every down labd decides** (limit, queue drained, launch timeout, a retry of a failed down)
     fetches each task's results and newest checkpoint while the host is up, then requeues each
     task blameless: no attempt is spent, so repeated limit downs never end a task `lost`. A task
     whose fetch succeeded, with a resume command, a native binary recipe (`Daemon.home_task`, the
     tail move's), a local host that could ever run it, and a complete checkpoint at home for every
     unfinished run (`tail_progress` on the home task, the tail move's own check) is requeued on
     its home spec from that checkpoint (`ec2-down-home`), so desktop or eidolon takes it. Any
     other keeps its EC2 spec and resumes from S3 or home's checkpoint on the next instance, with
     one `ec2-down-stays` saying why. A spot loss keeps today's EC2-spec requeue.
   - A spot loss is the host's fault, not the task's: its tasks always requeue and the lost
     attempt is not counted against their retries (2026-10-27: a second loss of the morning had
     dropped 12 runs as lost and aborted their jobs with their checkpoints in S3). `lab revive
     JOB` runs an aborted job's lost and skipped tasks again, each from its newest checkpoint at
     home or in S3.
   - A host shutdown or reboot is the host's fault too (2026-10-29: Wrysk rebooted eidolon; its
     SIGTERM ended 8 runs, recorded failed "exit -15" with their checkpoints intact). A run that
     died of a signal (or left no rc.json) on a host that booted again since it started requeues
     blamelessly on its resume path (`requeued`, reason `host-reboot: ...`). The boot ids decide:
     taskwrap's rc.json/pid.json `boot_id` (the boot the run ran in) against the one each poll
     reads; without them, a `host-down` of the host after the run started. A signal death on a host
     that stayed up keeps its usual handling. `lab revive JOB` also requeues, in a done or aborted
     job, tasks recorded failed this way before the rule: rc a signal with reason `exit -N`, and a
     `host-down` of their host after their start and at or before their `task-failed` event.
   - Native builds use the existing source-archive recipe, Cargo thread budget and host
     `max_cpu_fraction`. Completed binaries and simulation outputs are fetched into the
     artifact cache and job directory through the same transport as eidolon.
   - When the queue drains (nothing eligible pending, nothing running there), it runs
     `down`.
   - **Tail moves** (2026-10-28, review finding 3 of
     `design/7_Research/astra-labd-advisor-2026-10-28.md`; `labkit/ec2.py` tail_plan, settings
     and defaults in `ec2.DEFAULTS`). With no eligible pending work and charged use ≤
     `tail_fraction` (0.5, a cheap pre-filter) for `tail_hold_min` (10 wall minutes), labd plans
     every `tail_check_s` (120). A plan moves the k longest EC2 tasks (by learned eta there, else
     checkpointed progress at `est_h`): only the longest work drains the instance earlier. Each
     move needs a running, resumable task out of its `tail_task_cooldown_h` (6), a complete
     checkpoint for every unfinished run (`transfer.checkpoint_minute`, at home or in the host's
     own listing), the same commit's x86_64 binary already cached (else its build is requested
     and the task stays), and a local host with room now whose reserved starts it cannot delay
     (schedule()'s EASY rules at the move's pessimistic span there: est_h at the slower of the
     configured and learned host speed, raised to the earned bound). A move never makes the result
     later: its typical time at home (learned eta there, else est_h at the host's speed) must not
     exceed its time left on EC2 by more than `tail_max_delay_frac` (0.1). The plan runs only when
       benefit = price × (drain(all) − drain(the rest)) − Σ (transfer + replay + displaced)
     exceeds `tail_min_benefit_usd` (0.05), where drain is capped by the approval's hour and
     dollar limits, transfer is the fetch's checkpoint GB at this month's marginal egress price,
     replay is threads × destination hours since the checkpoint, and displaced is
     min(threads, waiting threads that could run there) × destination hours, both at
     `tail_local_usd_thread_h` (default: the instance's price per vCPU-hour). A claim holds each
     move's room (charged in `usage()`, its task left out of schedule()) from the decision
     through stop, fetch and staging until the task starts on that host, or `tail_claim_ttl_min`
     (60) passes. After the stop and fetch, home must hold a complete checkpoint for every run,
     else the task goes back to its EC2 spec and nothing starts home (`tail-move-aborted`). An
     instance waits `tail_instance_cooldown_min` (15) after a plan that moved something. Each
     `tail-moved` reports the checkpoint, estimated task hours and marginal instance dollars
     saved; `lab status` shows the last plan or why none ran. The queue drain downs EC2.
   - On spot loss (`status` no longer lists the instance), it emits `host-down`, requeues
     the lost tasks with `resume_argv` from fetched checkpoints, and opens a new request.
     A replacement needs its own go. Losses are counted per type: after `spot_loss_limit` (2)
     losses of a type within `spot_loss_window_h` (24), the next request names that type's
     configured, priced `fallback` (the reclaimed type second) and says why (`type_note` in the
     request and `lab status`); approval, budget and dollar checks are unchanged, and nothing
     outside the configured types and their fallbacks, or on-demand, is ever chosen.
   - Sizing: once EC2's learned host speed (`lab history --learned`) rests on
     `learned_speed_min_keys` (5) workload keys, a request's ETA and fill profile use each task's
     learned eta on ec2 (else est_h at that speed) and its earned bound for the longest task.
5. **AWS login problems are reported, never "fixed."** If `up` fails on an expired or
   missing login, labd emits `ec2-auth-expired` and moves to `blocked-auth`; a fresh
   approve is needed. If `down` fails, labd emits `ec2-down-failed` (the instance may be
   up) and retries every minute. labd never touches keys or credentials (the 2026-10-02
   incident truncated the key).
6. **At start**, labd resumes an instance it launched. It reports tagged instances it did
   not launch (`ec2-orphan`) and never kills them.
7. **S3, optional** (`[ec2] s3_bucket`, `s3_region`, `instance_profile`; Wrysk 2026-10-13: "i
   think you can set up s3. but yes"). The bucket is private with lifecycle rules. Instances
   reach it only through the instance profile's role and their own aws cli; labd never holds
   AWS credentials.
   - `up` gets `--iam-instance-profile NAME` when `instance_profile` is set; without it the
     instance launches as before.
   - At host-up labd runs `aws s3 ls s3://BUCKET/` on the instance and records the answer for
     that instance (`ec2-s3`, `capable`). An incapable instance, or no bucket, turns every S3
     path off, and no other S3 command is issued.
   - **Checkpoints:** at each remote probe the instance lists each run's newest complete
     checkpoint, then the output mirror runs, then the instance copies the listed ones to
     `s3://BUCKET/ckpt/<job>/<task>/<run>/<mNNNNNN>/` and removes older ones under that run
     (`<run>` is `run` or `batch/<arm>/s<seed>/run`; one per batch child). Listing before the
     mirror keeps S3 from getting ahead of home's census. labd records what landed (kv
     `s3ckpt:<job>:<task>`, event `s3-checkpoint`) and what was listed (kv
     `ckptseen:<job>:<task>`, which tail-move progress reads).
   - **Resume:** on a capable instance, a run whose S3 checkpoint is at least as new as home's
     newest is pulled from S3 (into `mNNNNNN.partial`, validated by the shared completeness
     predicate, then renamed); otherwise home's newest, and only that, is uploaded. A failed
     pull, including a timeout or transport exception, falls back to home's copy and forgets
     the S3 record even if the fallback subsequently fails. Normal failures remove the
     staging directory; any `.partial` left by an interrupted process is ignored by readers.
   - **Binaries:** a build task on a capable instance first takes `bin/<key>/` (the binary and
     its `sha256`) when the checksum matches, with no build; otherwise it builds and pushes the
     result with its checksum. A binary input that home already has is fetched from
     `bin/<key>/` when it matches home's sha256, else uploaded from home and then seeded to
     S3 from the instance. `<key>` is the artifact key made path-safe.
   - **What comes home from EC2** (egress is billed; see Transfer above): results only,
     compressed (`rsync -z`; a 159 MB checkpoint crossed as 11 MB). `ckpt/` stays on the
     instance (the sim's own `keep=N`) and in S3, and goes with the instance's outputs at the
     task's cleanup. A task or job spec opts in with `fetch_checkpoints`: `true`/`"all"` (every
     mirror brings them, as before), `"newest"` (each run's newest at the end) or a list of
     checkpoint dirs relative to the outputs (the ab kind's early stage asks for
     `run/ckpt/m<early_minute>`, which its continuations load from home). A blocking fetch (a
     loss with the host up, a tail move, EC2 down) brings each run's newest, since the task
     may resume at home. An instance without S3 keeps mirroring every checkpoint home
     (compressed): home then holds the only copy a spot loss leaves. LAN hosts are unchanged.

The initial v1 checks used a mocked `aws-graviton.sh` and a local stand-in for the host.
That validation scope predates the real EC2 operation and incidents recorded above;
it is not a current claim that no instance has run.

## Later kinds

Each is one module; none needs a core change.

- **ES training** (`voxel-train`, `voxel-live-train`): one task with `threads ≤ 16` (the
  measured cap) and `rlimit_as_gb = 64`. It can float, because independent episode
  training is exempt from L3 confinement. Liveness comes from its checkpoint slot (a
  `paths` glob). `resume_argv` uses `--resume` with `retries ≥ 1`, so a lost host or spot
  reclaim continues. `progress` can read generation stats and `Abort` on a tripwire (for
  example, every lineage starving). The binary is `binary:<commit>:<arch>:cubarium-search`
  (recipe already in `build`). `hosts = ["ec2"]` turns on the approval flow, and the build
  then runs natively on the host.
- **eco_search map**: `plan` expands a generation into one L3 task per (candidate, seed),
  each with `est_h`. `progress` with `task=None` gathers finished censuses, scores a
  generation when its tasks are all done, and `Spawn`s the next generation. A staged
  liveness check after the first segment stops a broken map early. `eco_search --resume`
  maps to `resume_argv`.
- **captures** (`--gpu-target headless`, `--gpu-capture DIR`, `voxel_specimens --gpu`):
  one `local_only` task, `hidden = true` only when a window is truly needed. `done_marker`
  points at the last frame or the MP4. `finish` returns the MP4's absolute path for the
  summary.

## Not in v1

These remain open:
- mechanism-specific remote liveness beyond the existing minute/output-growth probes;
- inotify for `lab wait`.
