# Lab terminal

Run `lab` to open the live dashboard. `lab top` also works; `lab top --once`
prints a plain-text snapshot. Redirecting output automatically uses plain text.

Install the command from this checkout with `scripts/lab/lab install-cli`.
It creates `~/.local/bin/lab`, pointing to the current checkout, so edits take
effect the next time you launch it. It leaves existing commands alone and does
not restart or reconfigure the daemon. Use `--bin-dir DIR` for another directory
on your PATH.

The dashboard shows host allocations, selectable jobs, progress and ETA. Wide
terminals show jobs beside the inspector; narrower terminals stack the panes or
show the focused pane. Colors follow the terminal background; `NO_COLOR` disables
color.

The top area totals queued **CPU thread-hours** (requested threads × estimated wall
hours) and **GPU task-hours by device**. For example, an 8-thread, 2-hour task adds
16 CPU thread-hours; if it uses the 5090, it also adds 2 GPU task-hours there.
These totals cover planned pending tasks across all jobs, regardless of the current
filter. Missing estimates and jobs not yet planned are shown separately. Spooled
submissions and future stages that have not been created are not included.
GPU hours can overlap when tasks share a device, so the totals are work estimates,
not a prediction of when the queue will finish.

The **Queue outlook** adds a wall-time projection for running and pending planned
tasks. It uses permitted hosts, configured speed and CPU reserves, L3 placement,
memory, dependencies, and exclusive/shared GPU slots. Running simulations use
their progress-derived remaining time when available; other tasks use their
submitted wall estimates minus active elapsed time. An overrun becomes unknown,
rather than repeatedly promising another minute. Unknown running tasks retain
their resources in the projection; paused tasks retain memory and GPU slots.
The full finish stays unknown when tasks are untimed, paused, blocked or unplanned.

**Queued CPU minimum** is an optimistic lower bound using eligible host capacity
and the longest task. For example, 32 thread-hours need at least 2 hours on 16
usable threads, but a single 4-hour task still takes at least 4 hours. Host-specific
work cannot borrow capacity from a host it cannot use. The capacity labels count
logical threads, with configured reserves deducted, rather than physical cores.

Wide terminals put the outlook, CPU capacity, and GPU lanes side by side. CPU bars
show current allocations; CPU and GPU sparklines show projected allocations from
now to a shared, labelled future horizon. They are not measured utilization.
GPU plots show occupied exclusive/shared slots. The forecast is an approximate
priority/FIFO placement of known tasks: future stages, transfers, build-slot waits,
preemption, outside load and live VRAM admission can change it. Unknown pending
work is excluded from the known-work timeline and identified in the summary.

GPU lane summaries show fault holds, exclusive/shared allocations, declared VRAM
budgets and paused/frozen holders. VRAM budgets are not measured usage. The task
inspector includes the requested GPU, sharing mode and timing cap. All of this also
appears in `lab top --once`, including status lines omitted in a small terminal.

| Key | Action |
| --- | --- |
| Up/Down or j/k | Select a job, or scroll the focused inspector |
| Tab or Enter | Switch between jobs and inspector |
| Page Up/Down, Home/End | Page or jump through the focused pane |
| f | Cycle active jobs, all jobs, finished jobs, failures |
| / | Search by name, ID, state, host or reason; Enter applies, Esc clears |
| 1 / 2 / 3 | Task details, log tails, job events |
| [ / ] | Select the previous or next task for log inspection |
| r | Refresh immediately |
| p | Pause or resume automatic refresh |
| c | Request cancellation of the selected job; y confirms |
| ? | Show keyboard help |
| q | Quit |

The inspector includes task commands, placement, resource requests, output paths,
stop rules and completion reasons. Logs and events are bounded local tails;
remote output appears when labd syncs it. Host load for remote machines is cached.
Threads and memory are labd allocations, not measured process usage. `~` marks
time-based estimates, and `?` means progress or ETA is unknown.

Browsing reads the database without writing it or contacting remote hosts.
Confirmed cancellation uses labd's existing control queue; it never edits job
state directly. Other CLI commands remain available through `lab --help`.

## Needs, not hosts

Wrysk, 2026-10-28: "jobs should be pinned by resource requirements, not by hostname. needs fast gpu
or bigger vram, gets assigned to desktop automatically. pinning to machine explicitly should be
rare." Leave `hosts` out: labd works out each task's needs and places it on any owned host that has
them (EC2 still only when a spec names `"ec2"`). Code: `labkit/hosts.py` (`allowed`, `same_host_bind`);
tests: `tests/test_needs.py`.

| Need | How labd sees it | When it can't, the spec writes |
| --- | --- | --- |
| a tool | `cargo nextest` in argv (a `bash -c` string too); hosts list `tools` in `config/lab/hosts.toml`, and a remote host's probe adds labd's installed Rust toolchains and the host's available nextest | `needs = ["nextest"]` |
| Godot | a tree job whose scripts run `godot`/`godot4`/`"$godot_bin"`/`$GODOT_BIN` (the merge checks' Godot job); a host has it when `godot` or `godot4` is on its PATH (the desktop's own, the remote probe's `godot` line; LAB-PORTABLE) | `needs = ["godot"]` |
| the desktop's rust | a build or cargo-test task, an argv that runs `cargo`, or any nextest task, off the desktop: labd's own `rust-<desktop rustc>` under the host's root (Toolchain below) | `needs = ["rust"]` |
| local files | `local_only`, `hidden`, a literal `cwd`, argv (or `-c` code) naming local paths `files` doesn't stage, or cargo run in the checkout (command kind); a tree job only when its scripts name a local path nothing stages (Tree jobs below) | nothing: stage the paths through `files` (`$LAB_FILES/NAME`) or make it a tree job (`templates/job.toml`); `lab submit` refuses a job these keep on one host (One host only) |
| repo content | remote `cargo-test` runs from the commit's source archive, which ships `assets/atelier` (`kinds/build.py`) | — |
| GPU | `gpu = true` is any card: the first that can run it now (Any card below); a card name (`"5090"`, `"5080"`, `"3080ti"`, `"3070"`, `"5600xt"` for basic renders) is that card, for timings, benches and a card's feature | `gpu = true` with `vram_gb`; a card name only in a timing, or with `confine = "allow"` and `why` |
| one machine | a job with `timing` keeps its tasks on the host of its first placed task, and its L3 tasks in groups of that task's L3 size (desktop 96 vs 32 MB, sysfs; eidolon `l3_mb`) | `same_host = true` (a CPU comparison of separate tasks) |
| threads, memory, arch | `fits` as before | — |

A spec whose `hosts` leave a task one host is refused unless it is a timing or says why (One host only); a
pin that leaves two or more hosts runs, and `lab submit` notes when its needs don't require it (`lab: note:
hosts = ...: nothing in this job needs ...; eidolon fits too ...`). `lab unpin JOB [--to HOST ...]` widens
a queued job: its pending tasks (and its later ones) go wherever their needs allow; running tasks keep
their host, and a job with nothing pending is refused. Event `unpinned` (or `control-error`).
Host speed is 1.0 on every host for now (learned speeds are shown, not used); placement takes the first host
that fits.

## Toolchain

Cargo off the desktop builds with exactly the desktop's rustc: the workspace denies warnings, and
eidolon's newer Arch rustc (1.99.1) failed `cargo check` on a deprecation (2026-10-28). Code:
`labkit/toolchain.py`; tests: `tests/test_toolchain.py`, `tests/test_toolchain_independent.py`.

- `lab bootstrap HOST` (owned ssh hosts only; refused for local and EC2) installs, once and idempotently,
  under the host's `root` only: `rustup/` (RUSTUP_HOME), `cargo/` (CARGO_HOME: rustup and its proxies),
  `tmp/` (installer scratch) and `logs/bootstrap.log`, with this machine's `rustc --version`. rustup-init
  runs with `--no-modify-path`: no sudo, no shell profile changes, and the host's own Rust package is
  untouched. `--print` shows the script without running it.
- cargo-nextest is the host's own (eidolon: the system package; Wrysk 2026-10-28, eidolon is a build
  server). It runs the first `cargo` on PATH, which under the wrapper is labd's, with RUSTUP_TOOLCHAIN set.
- Every remote cargo command runs under one wrapper (`env_script`), applied at launch (`hosts.launch_argv`)
  with the desktop's version then, so a task queued across an upgrade runs the new one: RUSTUP_HOME /
  CARGO_HOME under root, RUSTUP_TOOLCHAIN pinned, no auto-install; a missing toolchain exits 78. The build kind's EC2 path
  uses the same wrapper in its install-on-demand form.
- The remote probe lists labd's toolchains under root and the cargo-nextest it can run (labd's `cargo/bin`, else PATH). A cargo task needs `rust-<version>`
  there, nextest tasks `nextest` too, so a host is barred until bootstrap and again after the desktop's
  rustc changes (labd re-reads it every 5 min), until the next bootstrap. `lab status` shows it on the
  host line and on a cargo task kept home (`on desktop: eidolon lacks labd rust 1.98.1 (lab bootstrap eidolon)`).

## Forks from the saved-start library

Wrysk, 2026-10-28 ("go with A"): ecology checks start both arms from the same grown save of main
and read the first 1–3 h; the overnight soak of main after merging refreshes the saves
(WORKING_POLICY "Verification runs"; design: `design/7_Research/run-speed-opus-2026-10-28.md` §2 A).
Code: `labkit/library.py`, `labkit/kinds/library.py`, `labkit/kinds/ab.py`; tests:
`tests/test_fork_library.py`.

- **The library** lives in `<main checkout>/runs/checkpoints/library/<config stem>/`, one generation per
  soak or import, `current` the newest. `library.json` and each save's `save.json` hold the commit, the
  expanded-config hash, seed, minute, the liveness verdict and the census counts at that minute. Only
  saves whose staged run passed liveness through their minute are listed; the rest are under `refused`.
- **Growing it:** `kind = "library"` (`config/lab/specs/library-terrarium-wide.toml`) founds the config at a
  pinned commit per seed, checkpoints every gcd(ages) minutes and publishes the saves nearest each age.
  `lab library import --from-ab JOBDIR --arm NAME --ages 240,720` publishes an earlier ab job's saves.
- **Listing:** `lab library` (read-only).
- **Forking:** an `ab` spec with `start_library = { ages = [240, 720] }` (optional `path`, `tolerance_min`)
  gives every (arm, seed, age) the same save; `hours` is the window after it, and `seeds` defaults to every
  seed the library lists. The generation is pinned at submit. Units are named `<seed>a<age>`
  (`early-tip-s1a240`).
  - *The code-default trap.* Preflight loads each save with each arm's binary and dumps its parameters; the
    arm gets `set=` lines for every plant and animal value where the save differs from the arm's own fresh
    resolution (a default the tip changed would otherwise run main's saved value), and a second probe
    proves the result equals the fresh resolution. The lines go in `<arm>/fork/<unit>.json`, which
    `census_resume.py` expands from `@args=`.
  - *World config* can't be set beside `load=`: arms that differ in world config are refused ("found
    fresh"), and so is main's world drift since the library grew ("library needs a regrow"), except the
    two water numerics a load can set (`water_sleep=`, `water_deadband=`), which both arms then get.
  - *A save the binary refuses* aborts preflight with "library needs a regrow".
  - *The identity tripwire* ends the early stage (`early_minute`, default 5): each run's `loaded` line
    names its save and minute, its first census row has the save's counts, it ran its arm's binary, and
    its `params.toml` equals the proved resolution. Then the usual `expect_metric` early read.
  - An arm's `threads` overrides the spec's; arms that differ only in threads are an allowed A/A (the
    fork noise band, `config/lab/specs/fork-noise.toml`).
- A fork reads transients: a readout whose relaxation time is longer than about half the window is read as
  a rate and confirmed by the soak (Opus §2 A, guards).
- **Reading a fork:** `python3 scripts/studies/fork_read.py read JOB_DIR` pairs the arms by unit and prints,
  for each readout at +1, +2, +3 h after the fork and each pair's last common minute, tip - base absolute
  and relative to the base, the band's sigma and the pairs a 20 % change needs ((2 sigma / 0.2)^2), and which
  cells left k x the band (`--k`, default 2). Readouts: `founders_*`, `body_*`, `stands_*`, `film_organic`,
  `film_sites`, `litter`, `vitals_<column>_<lineage>`, and the rates `births_per_adult_h_<lineage>`,
  `deaths_per_body_h_<lineage>` and `deaths_<cause>_per_body_h_<lineage>`, each event counted once by its own
  minute across resumes. Partial jobs read to the minute both arms reached. Tests:
  `tests/test_fork_read.py`.
- **The band:** `fork_read.py band A_A_JOB --out config/lab/bands/<world config stem>.json` measures sigma_pair
  per age, horizon and readout from an A/A fork job (sigma = 1.25 x mean |paired difference|), with its source
  job and pair counts. *The first one, from fork-noise (1028-115028-fork-noise-8114), measured no noise:
  threads 3 and 4 were byte-identical in every readout, so every cell is 0 and no band rule can use it yet.*
- **Band stop rule** (default off): a fork pair can finish early once its paired delta has left k x the band
  for a readout and horizon, or stayed inside it through the horizon:

  ```toml
  [[stop]]
  band = "founders_bellwing"   # a fork_read.py readout
  horizon_h = 2                # a horizon the band tabulates (1, 2 or 3), within hours
  k = 2                        # default 2
  # scale = "rel"              # or "abs"; arms = [base, tip] (default the first two); band_file = PATH
  ```

  - Submit pins the band file's sigma per library age into the rule (`band_sigma`) and refuses a readout,
    horizon or age the band has not measured (missing or sigma 0).
  - A census readout leaves once |delta| > k sigma at any common minute up to the horizon (its noise grows
    with time, so the horizon's band is the cautious one); a rate or vitals state is judged at the horizon.
  - A pair stops once every band rule in the spec has decided it. Its running runs stop as a finish stop's do
    (graceful, checkpoints kept, history outcome `stopped-early`, event `band-stopped`), its pending ones
    are skipped, the other pairs run on, and the job ends `done` once nothing is left. A decided pair is not
    a missing run; the summary lists each decision (`band stop: pair 1a240: …`). Tests:
    `tests/test_band_stop.py`.

## Scheduling

**Which host first (LAB-PORTABLE, 2026-12-07).** Wrysk: "we really need to prioritize eidolon for any
compute that doesnt require gpu so that the desktop gpus stay available with cpu cores". A CPU-only task
that may run anywhere (cargo-test suites and checks, builds, sims, a quick command without local inputs)
tries the hosts without a card for labd's GPU work first (eidolon: its 5600 XT is for basic renders only),
then the other hosts with a card (vesper, wardian), then the desktop, most free threads first within each;
a host running a task of a timing job comes last for such filler, so it lands beside a measurement only
when nothing else has room (a whole-host bench already leaves no threads). A task with local inputs or
`local_only` tries the desktop first; a GPU task keeps the most-free-threads order (its card decides).
Code: `labkit/hosts.py` (`cpu_host_order`, `card_rank`, `timing_task`); tests: `tests/test_lab_portable.py`.

**One host only (LAB-PORTABLE, LAB-GATE 2026-12-07).** `lab submit` dry-plans the job and **refuses** it when
a task that is not part of a timing job (`timing`, `same_host = true`) can run on one owned host only
because of its spec, naming the cause per other host and the change that fixes it: `local_only`, a literal
`cwd` or local paths its argv or scripts name (stage them through `files`, or a tree job), `hosts` (drop
it), a named card (`gpu = true` with `vram_gb`), a memory or thread ask larger than every other host
(wardian takes 14 GB and 12 threads, vesper 24 GB, eidolon 58 GB: lower it to the measured peak plus
headroom), a card's memory, a hidden window. The escape is explicit: `confine = "allow"` together with
`why = "<reason>"` (without `why` it is refused); such a job shows `ONE HOST: ... (allowed: why)` in `lab
status`. Timing jobs may name a host or card as before. Quick jobs (`lab quick`, cargo-slot.sh, `quick =
true`: a command in the caller's own tree by design) are not judged for confinement. With one owned host
in the inventory nothing is refused. Kinds labd plans only after submit (`ab`, `batch`) are judged by
their spec's own `mem_gb`, card, `hosts` and `local_only`.

It judges against the host table as labd last saw it: an ssh host's last probe in the store (up, L3
groups, the tools it found; a host never probed is assumed to have labd's toolchain, nextest and Godot).
A task only a missing tool keeps on one host (labd's rust after the desktop's rustc changed: `lab
bootstrap HOST`) is accepted with a warning, never refused: that is the host's state, not the spec's.

Sizing traps are refused for every job, timings included: an `l3 = true` task with more threads (per
instance) than the largest L3 group of the hosts that could run it leaves for outside load (`[lab]
l3_headroom_threads`, default 2 threads below the group's share of usable threads where the host counts
outside load: at most 12 on the desktop, whose 16-thread groups hold 14; a 14-thread task there waited
2-10 h and never started once anything else ran, 2026-12-02); a quick task with `est_h` past the quick
lane's cap (`[lab] quick_max_est_h`, default `quick_timeout_min`) or more threads than the quick pool
(`[lab] quick_max_threads`, default the largest `quick_overcommit_threads`, 8 on the desktop). Each refusal
names the size that works.

**Where and when it starts.** On success `lab submit` prints the job id alone on the first line, then one
line per task group: `run: starts now on eidolon`, `run: waits on desktop behind JOB, about 15:40`, `run:
can run on: vesper, desktop; all busy, earliest about 14:32 (vesper behind JOB)`, or `start time unknown`
and why (a running task with no estimate, outside load, every able host down); a later phase says `starts
after run-prebuild`. It is computed from labd's running tasks and their ends (`lab estimate`, the learned
eta, else `est_h`; an overdue one slides to now + `overdue_grace_min`) and the hosts' last load samples; it
does not model other pending tasks' reservations, so it is an estimate. `lab submit --dry-run SPEC` checks
and prints the same and submits nothing. Kinds planned after submit say `start time unknown`. Code:
`labkit/spread.py` (`confined`, `fixes`, `sizing_refusals`, `placement`), `labkit/cli.py` (`check_spec`,
`submit_gate`, `placement_answer`); tests: `tests/test_lab_gate.py`, `tests/test_lab_portable.py`.

**A timing that would wait hours (LAB-TIMING-GATE, 2026-12-07).** A 26-minute whole-machine bench on eidolon
was accepted nine minutes after a 9-hour run started there and waited 3 hours. Now `lab submit` (and
`--dry-run`) refuses a whole-machine timing when every host it may run on is held by labd's running tasks
for more than `[lab] timing_wait_max_h` (default 1 hour). A whole-machine timing is a task of a timing job
(`timing`, `same_host`) or a task that asks for every thread of each host it names. The wait is the same
one the placement line prints: the running tasks' expected ends, soonest first, until the task fits. The
refusal names it (`eidolon is held about 5.8 h by bellwing-long (6 threads)`) and the choices: submit later
(about when), name another host that is free now for it (it says which, or that none is), or accept the
wait with `wait = "allow"` in the spec (then it is a note). It never refuses on an unknown: a running task
with no estimate, every able host down, or labd's store unreadable means the job is accepted as before.
Jobs waiting in the queue ahead of it are not counted (the placement line does not count them either), so
the real wait can be longer. On a remote host the load measured beyond labd's declared threads is taken as
labd's own tasks using more than they asked, gone when they end; the desktop's outside load is the owner's
and stays. Code: `labkit/spread.py` (`whole_host_timing`, `timing_waits`, `timing_wait_answer`, `outlook`),
`labkit/cli.py` (`placement_answer`); tests: `tests/test_lab_timing_gate.py`.

**Waiting on a job (LAB-GATE).** `lab wait --job ID` exits at once (exit 1) when no job has that id; a
unique prefix of one is taken (the full id goes to stderr), several are named. It returns exit 0 when the
job is done, 2 when it failed, was aborted or cancelled, and **3 on a `stuck` event** for the job written
while it waits (the event's JSON on stdout: how long the task waited, why, the hosts that could take it);
run it again to wait for the next level, or pass `--ignore-stuck`. `lab wait --any-new --no-quick` skips
quick jobs' events (cargo-slot.sh calls were nine in ten of a parent's wake-ups, 2026-12-07). `lab status`
prints whole job ids (never cut), and under `waiting tasks:` every pending task of an unfinished job with
the time it has waited (`waited 42m`, from labd's wait clock, `live.waiting_since`) and its reason, never
blank: its unfinished dependencies, else `no reason recorded`. `lab status --json` gives each job a
`tasks` list: `{name, state, host, reason, waiting_since, waited_s, stuck_level, confined, ran_s,
overrun_level, idle_s, idle_what, test_failed}` (`waiting_since` and `stuck_level` are null until labd
writes them; the last five belong to a running task).

**A running task gone wrong (LAB-OVERRUN, 2026-12-07).** The owner: "jobs breaking and the agents dont
bother to check ... its just sitting there broken and consuming slots" (a whole-workspace nextest run held
the 5090 alone for 1.6 h at 0 %, a test already failed). After each pass labd checks every running task
(`labkit/runwatch.py`) and writes, once per level and never again after a restart: `overrun` past each of
`[lab] overrun_factors` (default 2, 5) times its expected time (the learned high bound `lab status` prints,
else `est_h`), never before `overrun_min_min` (20) minutes; `idle` after each of `idle_after_min` (15, 60)
minutes of a task using under `idle_cpu_fraction` (0.05) of one core (`what` "cpu": a local task's unit
and its scopes; on another host its process tree, which taskwrap writes to `cpu.json` every 30 s), or of an
exclusive holder's card reading under 5 % in every in-use probe reading (`what` "gpu"; no event where labd
has no figure); `test-failed` the first time a running cargo-test's log shows a failed test. `lab status`
shows `overrun level N`, `idle N min (gpu)` and `test failed: ...` on the task's line, and `lab wait --job`
returns exit 3 on each, as on `stuck` (`--ignore-stuck` waits on). An exclusive holder whose card sits idle
is still joined by shared work (LAB-IDLE, below). `lab submit` refuses a cargo-test or command job that
runs a whole workspace test suite (`--workspace`/`--all`, or no `-p`) while asking for a card, and a
cargo-test asking for a card with `est_h` above `[lab] gpu_check_max_h` (1) unless it says
`confine = "allow"` with a `why` (or is a timing): run the device tests as their own job limited with `-p`
and `--lib --tests` (scripts/merge-checks/submit.py splits them so) and the rest with no card.

**Idle overcommit (LAB-IDLE, 2026-12-07).** A host with `idle_overcommit = true` lends its measured idle
threads (cpus less measured busy cores, less tasks launched since the sample, less
`idle_overcommit_margin_threads`) to a queued task that does not fit its charged threads: any task, GPU or
CPU, of at most `[lab] idle_overcommit_max_threads` (8) threads and an `est_h` (raised to a learned bound,
never lowered) of at most `idle_overcommit_max_h`; its timeout is capped at those hours times
`idle_overcommit_timeout_factor`, and it must end before any reserved start. Before, only GPU tasks could
borrow, so `lab hosts` read "N idle threads measured, 0 borrowed threads" while CPU work queued. Never: CPU
build-lane work (its own overcommit pool), and nothing beside a quiet task (a timing, a hard thread need;
Learned thread bookings below): such a task neither borrows nor has borrowers beside it, and CPU filler
tries other hosts first. Memory, GPU and L3 room are never borrowed. Code: `labkit/hosts.py`
(`idle_overcommit_fit`); tests: `tests/test_idle_overcommit.py`, `tests/test_lab_idle.py`.

Tasks blocked by outside CPU load (including L3 group room) hold no reservation, so smaller tasks can run.
Once a task would fit with labd's own work gone, it reserves capacity as usual to prevent starvation.

Ordinary backfill may start on a reserved host only where it cannot delay a reserved start (EASY
backfill). For every reservation on the host, either its positive span (the learned bound once
earned, else `est_h`; Learned run times below) finishes by the reserved start, or the reserved task would still fit at that start with the backfill still running (threads,
L3 group room, memory and GPU slots, counting only the running tasks estimated to end by then as
gone). To keep a reserved task's group free, a backfill may take another L3 group than first fit.
A reservation with no known start blocks every backfill that does not end by it. Idle-overcommit
tasks keep the first rule only. (2026-10-28: on eidolon a 12-thread reservation behind an overdue
batch kept every 3-thread 20 h task off 15 free threads for 10 h.)
For an estimated running task at or past its finish estimate, labd uses `now + overdue_grace_min`
minutes as its estimated end, recalculated each scheduling pass. Set `overdue_grace_min`
under `[lab]` in the host inventory (default **30 minutes**: the usual 0.4–0.5 h test job fits). This sliding window lets short
backfills use spare capacity while an overdue task still runs. For example, a 30-minute
grace admits a 0.4-hour backfill but blocks a 2-hour one.

Whoever knows how long a running task really has left tells labd with `lab estimate JOB[/TASK]
--left H` (hours from now; a job alone sets each of its running tasks). Its end, the time set plus H
plus any time frozen since, comes before the learned eta and `est_h` in running ends, so reservation
starts and backfill plan with it; once it passes, the slide above applies again. A later estimate
replaces the earlier one. It lives in the attempt's `live` record (it survives a labd restart and ends
with the attempt), is never learned from, and changes no admission span, idle-overcommit cap,
preemption or timeout. `lab status` and `lab top` show it as `~15.0h (set)`; a task past a plain
`est_h` shows `overdue X`. Pending, finished and unknown targets are refused (event `estimate-set`,
or `control-error`). (2026-10-29: a 16 h `est_h` two-stage study with 15–20 h still to run held its
8 threads "free in 30 minutes" and kept two 2.4 h backfills behind a reservation.)

The reserved task keeps priority/FIFO admission when the overdue tasks finish; new backfill
must still end before its reserved start or leave it room. A backfill already admitted in the sliding window
may run past a start that later turns real, delaying the reservation until it frees enough
resources. Estimates are admission hints, not runtime limits.

Unestimated running tasks (`est_h` missing or zero) keep an unknown end and stay charged in
reservation forecasts: without a finish estimate, repeatedly admitting backfill could keep
estimated work waiting indefinitely. Frozen tasks also keep an unknown end; paused tasks
free their threads but retain memory and GPU slots with no estimated release.

### Desktop GPU reserve

(Wrysk, 2026-12-05: push jobs that don't need the GPU to a free machine when GPU runs are requested.
2026-12-04 night: a Godot check waited over 3 h for 8 desktop threads while eidolon, wardian and
vesper sat idle.) A local host's `gpu_reserve_threads` / `gpu_reserve_mem_gb` (hosts.toml; desktop 8
threads, 24 GB) is kept for its GPU tasks: tasks on its own lanes (5090, 5080) and the CPU prebuilds
of such tasks. Everything else is a CPU task here (`labkit/reserve.py`). Placement time only: a
running task is never stopped or moved.

- A CPU task that another up host could take (after its pins, needs, local files, toolchain and
  bindings) tries the other hosts first, even on an idle desktop (Wrysk, 2026-12-05: "spread them
  better around the cluster"; merge checks' suite and ws went to the desktop whenever it had the most
  free threads). It falls back to the desktop only when no other host takes it now. A quick task
  keeps local-first order unless the desktop is busy (a desktop GPU task waits or runs, or it would
  dip into the reserve). `lab status` shows `sent to eidolon: desktop ...` on the running task; the
  event is `sent-away`.
- While a desktop GPU task waits (deps done, its GPU slot free), no such CPU task starts on the
  desktop into the reserve and none reserves the desktop: it reserves the other host instead, or
  shows `held off desktop: its reserve (...) is kept for waiting GPU task JOB/TASK`.
- A task only the desktop can take (local_only, local files, hidden, a hosts pin, a prebuild's host,
  same-host and timing jobs, or no other host that could ever take it) is never held by the reserve:
  it competes by priority under the ordinary reservation rules, as the GPU task does. (2026-12-05: the
  app extension rebuild, priority 20, waited 40 minutes behind a priority-10 Godot prebuild that could
  not start.) GPU tasks are never held by the reserve; a down or backing-off host is skipped.
- The reserve is a normal-lane probe: build and quick pools above usable do not count toward it,
  outside load does. When a waiting GPU task needs one L3 group, the probe does too, so the room kept
  is room that task can use. A GPU command's CPU prebuild floats (no L3 group); its GPU phase keeps
  the spec's `l3`. A GPU task waiting only for VRAM still holds the reserve.

## EC2 limits and downs

An approval's hour limit downs the instance `limit_margin_min` (`[ec2]`, default 15) before
`max_hours`, counted from labd's launch request, so the fetch home finishes before the host's own
shutdown timer (boot + ceil(`max_hours`)); the margin takes at most half of a tiny approval. Every
down labd decides (limit, drain, launch timeout) requeues its tasks without spending an attempt:
each fetched task whose checkpoint validates at home goes back on its home (x86_64) spec
(`ec2-down-home`); the rest keep their EC2 spec (`ec2-down-stays`, with why). Full rules: the EC2
section of `design/lab-daemon.md`. Code: `labkit/ec2.py` (`hour_limit`, `down`, `home_spec`);
tests: `tests/test_ec2_limit.py`.

## The MacBook (macOS host)

`space-puter` (Wrysk's MacBook, Apple M3, 8 cores, 16 GB) is `os = "darwin"` in hosts.toml. Wrysk,
2026-12-05: "we should probably add space-puter.local to the cluster as well so we have a reference on
mac", then "aparently the cpu is fast and its very power efficient so i think its not wrong to put cpu
jobs there". Every macOS difference sits in one seam, `labkit/hostos.py`, and `launch.DarwinLauncher`;
Linux hosts send exactly the scripts they did.

| | Linux host | the Mac |
|---|---|---|
| probe | /proc, sysfs L3 groups | `sysctl` (threads, load), `vm_stat` (free + inactive + speculative), `top -l 2` (busy cores), one group over all cores |
| launcher | systemd or `setsid -f` | `darwin`: a Python fork + setsid, under `caffeinate -i` (hosts.toml `caffeinate`) |
| liveness, freeze | /proc, `pkill -s` | `ps`, a process-group signal (macOS pkill has no `-s`) |
| boot id | `/proc/sys/kernel/random/boot_id` | `sysctl kern.bootsessionuuid` |
| pinning, idle | L3 affinity, SCHED_IDLE + nice 19 | **none** (`lab hosts`: "no CPU pinning (macOS)"), nice 19 only |
| cargo | labd's toolchain | the same, after `SDKROOT=$(xcrun --show-sdk-path)`, CC/CXX `/usr/bin/cc`, `-isysroot`, no release debug info, no incremental |

Placement: `auto_place = true` lets CPU jobs that fit land there unnamed (`auto_place = false` would
take only specs naming the host, and a host kind such as `hosts = ["ssh"]` would not count as a name);
`timing_named_only = true` keeps timing and same-host jobs (`same_host`) off it unless the spec names it;
a task with a labd-built binary (`binary:` input: a Linux build, whatever its arch) never runs there
(`hosts.linux_binaries`); `max_mem_gb = 10` leaves the laptop about 6 GB; no GPU lanes; never idle
overcommitted. Asleep or away it reads as down and work waits; a reboot is a blameless requeue (Host
reboots). Cargo work there waits for `lab bootstrap space-puter`; nextest suites for a cargo-nextest
there, and `cargo-test` jobs plan with the desktop's arch (`kinds/cargo_test.py`), so they stay off it.
Tests: `tests/test_darwin_host.py`.

## Host reboots

A run its host's shutdown or reboot killed is the host's fault, as a spot loss is: it requeues
blamelessly (no attempt spent) on its resume path, from its newest checkpoint, with a `requeued`
event whose reason starts `host-reboot:` (history outcome `host-reboot`). It counts as such a kill
when the run died of a signal (a negative rc, or taskwrap's `cancelled`; or it left no rc.json)
and its host booted again since it started. taskwrap writes the boot it ran in
(`/proc/sys/kernel/random/boot_id`) into rc.json and pid.json, and every poll reads the host's
boot now; when both are known they alone decide, since labd's `host-down` alone may be a network
blip. Without them (an older taskwrap) labd's own record decides: a `host-down` of that host after
the run started. A signal death on a host that stayed up keeps its usual handling (cancel, OOM,
a check kill, a stop rule). The desktop rebooting is the same rule: labd restarts, and its first
poll sees the new boot. (2026-10-29: a reboot of eidolon ended 8 runs, recorded `exit -15`.)

`lab revive JOB` also runs these kills again where labd recorded them failed or cancelled before
this rule: in a done or aborted job, a task whose rc is a signal with reason `exit -N` (task_ended's
own; stop rules, cancels, check kills and limits set their own), whose host had a `host-down` after
the task started and at or before its `task-failed` event. It requeues them on their resume path,
clears the job's `DONE`, and the job finishes again normally; nonzero exits and finished tasks stay
as they are. Code: `labkit/daemon.py` (`shutdown_kill`, `recorded_shutdown_kills`, `revive`);
tests: `tests/test_reboot.py`.

## Remote disk

A remote host's labd root holds per-commit trees (`trees/<commit16>`, the source of a cargo-test or
tree command), one shared cargo target (`target`, every cargo task's `CARGO_TARGET_DIR` there) and
staged artifacts (`artifacts`). Until 2026-12-07 nothing pruned them: vesper held 68 trees (214 GB
apparent: each cargo-test tree carried a reflink seed of an older tree's `target/debug` that cargo
never read; snaprun no longer seeds a tree whose build goes to `--target-dir`), eidolon 260 trees,
a 251 GB target and 65 GB of artifacts.

- **One tree at a time in the shared target (LABD-STALE, 2026-12-08).** Cargo names a workspace
  crate's units by its path inside the workspace, so every tree's crate is the same unit there, fresh
  when no source file is newer than its build; an archive's files carry the commit's time, so a newer
  commit ran an older tree's code (1207-230351-weather-timing-fauna-vox-99bb). snaprun now holds
  `target/.labd-hold.lock` from before cargo to the end of the job's command (the command inherits
  it), and first gives each tree file the mtime its content was first presented with and stamps every
  other file now (`target/.labd-sources.json`; snaprun `present_tree`). A warm job rebuilds only the
  crates that differ from the tree before it; jobs of different commits on one host's target run one
  after another (the waiting one logs who holds it). Tests: `tests/test_shared_target.py`.
  A host has two shared targets (`target`, `target-2`; `LABD_SHARED_TARGETS` in snaprun's environment
  sets the count): a job takes the first one free and waits only while all are held, so one long run
  no longer stops every other job there (a 30-day run held eidolon's only one ~5 h on 12-08 and a job
  spent its whole timeout waiting). Each keeps its own record; remote_prune trims both, oldest units
  first. labd counts them when it places a task (`[lab] shared_targets`, default 2, which it also
  passes to snaprun): with every target of a host held by its running tasks, the next one goes to
  another host or waits pending ("waiting for a shared target ..."), holding nothing.
- **One tree per job, not per commit (LAB-TWIN, 2026-12-10).** A job holds its tree's lock for its
  whole command, so a second job of the same commit on one host used to wait silently for the first
  one's whole run (1210-102519-opening-world-seed-6-8478 sat 3 h, shown as running). It now takes the
  next free copy, `trees/<commit16>-2`, `-3` ... (snaprun `pick_tree`); the janitors prune those as any
  tree. A wrapper that still waits (for a shared target, or past eight copies) writes what for to the
  task's `wait.json` (`$LABD_WAIT_FILE`); labd's poll reads it and `lab status` prints
  `WAITING ... for a shared target, held by ...` on the running task's line.
- **One checkout per shared target (LABD-CHECKOUT, 2026-12-13).** Cargo judges a unit fresh without
  its tree's path, so a test binary of a crate no commit since has changed is reused as built, and it
  keeps `env!("CARGO_MANIFEST_DIR")` of the tree it was built in. Those trees were pruned, and a test
  reading a fixture through that path failed with NotFound (cubarium-voxel's dry_soil map test,
  1213-175251-birth-hitches-suite-c7dc on eidolon). A job with `--target-dir` (cargo-test, tree commands)
  now runs in the held target's own checkout, `<root>/checkouts/target` (`checkouts/target-2` for the
  second target), refreshed to its commit from the source archive while it holds the target (kept as is
  when already at the commit; `checkouts/<target>.commit` names it). Two jobs of one commit run in the
  two targets' checkouts; per-commit `trees/` are made only by jobs without a shared target (EC2 builds)
  and drain through the janitor. The record's version went to 2, so each target rebuilt once from its
  checkout. Tests: `tests/test_shared_target.py`, `tests/test_shared_target_independent.py`,
  `tests/test_lab_twin_independent.py`.
- Every janitor tick (600 s) labd runs `labkit/remote_prune.py` on each up remote host (its
  source goes over ssh; no bootstrap). The newest `[build] remote_keep_trees` (2) trees stay; the
  oldest other tree that no running or pending task names goes, one a tick, under snaprun's tree
  locks, by a detached low-priority rm (no next delete while it runs, up to an hour).
- Over the host's `disk_budget_gb` (hosts.toml; vesper 250, eidolon 600, wardian 400; none = no
  budget pruning), artifacts no active task stages and older than `remote_artifact_min_age_h` (6)
  go oldest first (their upload marks are cleared, so a later job stages them again), then, only
  while no labd task runs there, the shared target's cargo units (all files of one hash) oldest
  first. At most `remote_prune_max_gb` (50) a tick. Sizes are apparent bytes (reflinked data counts
  in full), so the budget errs toward pruning.
- No pruning on a host running a timing task or staging an upload; no task starts on a host while
  a prune that may touch its target runs.
- Placement: a task that builds in a tree needs the host's `tree_disk_gb` (40) free at its root,
  any other task `min_free_gb` (5), less what tasks started since the reading may write. Free
  space comes from the probe and the janitor. A host short of it is skipped; the task's reason says
  `far: N GB free at its labd root, a job that builds in a tree needs 40 GB (hosts.toml tree_disk_gb)`.

cargo-slot's mirrors (`/build/cubarium-tools/slot-mirror.sh`: a copy of each desktop worktree with
its own btrfs target on eidolon, vesper and wardian, outside labd's root) are swept by the same
janitor: each tick runs `slot-mirror.sh sweep --max [build] mirror_sweep_max (40) HOST`, detached
at the lowest priority, once per up host of `[build] mirror_hosts`. It removes mirrors whose desktop
tree is gone, skipping one a slot call holds (its label lock) or a process there works in. No sweep
on a host running a timing task, and no timing task starts on a host while its sweep runs. A sweep
still running after `mirror_sweep_timeout_s` (900) is killed; `[build] mirror_sweep` names the
tool (a missing file turns it off). Before 2026-12-14 only the tool's own sync swept, under
cargo-slot's 60 s timeout: eidolon piled up 336 dead mirrors and filled /build.

Events: `remote-pruned` (host, tree, artifacts, target_units, freed_gb, free_gb, over_gb,
trees_left); `mirrors-swept` (host, removed, left, in_use). A root labd no longer uses (a moved `root`) is not pruned: delete it by hand. Code:
`labkit/remote_prune.py`, `labkit/daemon.py` (`prune_remotes`, `disk_refusal`); tests:
`tests/test_remote_prune.py`.

## History

labd records one row per **execution** (each start of a task) in the `executions` table of
`labd.sqlite` (labkit/history.py). It only records; labkit/learn.py (below) reads it. Each row
holds raw facts, NULL when unknown: identity and placement, what was asked (threads, instances,
memory, `est_h`), workload features read from the argv (program, source commit, numeric arguments,
config basename and content hash, `set=` overrides hash), eligible/start/host-end/recorded times,
preemption-freeze and pause seconds kept apart (`spans` has each one), sim minutes at start and end,
memory peak and child CPU seconds from `rc.json`, released instances with the time each was seen,
the seconds the wait before it spent in each wait class (from the pending reason), and an outcome:
`done`, `failed`, `cancelled`, `stopped-early`, `spot-loss`, `tail-move`, `limit` or `lost`. A
requeued task that later finishes has two rows; the execution id is independent of `attempts`.

Wait classes (labkit/history.py `classify`, first clause of the pending reason):
- `host full`, `group room`, `behind reservation`: a thread wait holding a reservation, by its cause.
  The reason keeps its prefix and states the cause: `waiting for N threads on HOST (reserved): host full`
  (not enough threads, memory or GPU slot on the host as a whole), `...: no room in one L3 group`
  (an `l3` task that would fit the host floating), or `...: behind a reservation for JOB/TASK (+N more)`
  (it fits now, but EASY backfill refused it because it would delay that reserved start). The first
  that applies on the reserved host wins, in that order. Labelling only: no decision reads it.
- `reserved`: a thread wait recorded before the cause was stated (old rows keep it), or the quick pool.
- `outside load`, `build slot`, `gpu`, `upload slot`, `memory`, `paused`, `phase` (unfinished deps or a
  phase's admission), `input`, `preempt`, `host barred`, `other` (also a gap in labd's passes).

`lab history [--source live|replay|all] [--kind K]` summarises executions per kind and per job-name
stem: count, median active wall hours, actual/`est_h` and overruns. `lab history --idle [--hours N]`
gives idle thread-hours per host by the clipped-pool method (allocation accounting, not measured
CPU; its caveats are printed). `lab history --waits [--hours N]` gives wait thread-hours per host
and wait class over the window (the task's threads x its seconds in each class; a wait straddling
the window edge is prorated; still-pending tasks count on the host their reason names).
`lab history-import [--replace]` replays `events.jsonl` once into
the same table as `source=replay` rows, for what ended before live recording began; the event log
cannot say everything, so those rows have no wait, progress or release history and take asked
resources from the task's current spec (`spec_source=current`).

## Learned run times

labkit/learn.py turns the executions into **two numbers, never one** (Wrysk chose the review's
plan B on 2026-10-28; review finding 5: a few samples' p90 is no safe admission bound):

- **eta**, a typical duration: `lab status` shows it as `left ~X`, `lab top` plans with it, and a
  running task's predicted end for reservations uses it (an earlier end is the safe side there),
  with sim progress when the task reports minutes; past it, `overdue_grace_min` slides as before. It
  may use replay rows and falls back from the key on that host, to the key on any host, to the
  job/task name stem (median of the newest `learn_eta_window`, a lone sample beyond
  `learn_outlier_factor` of it left out). A kind-wide figure is only a hint (`?X`), never an end.
- **bound**, a conservative upper bound, used only where an underestimate harms someone: the
  backfill span, the idle-overcommit `max_h` and preemption's `preempt_max_est_h`. Until it is
  earned these use `est_h` exactly as before. It is earned from **live** rows only, on the most
  specific key on the same host, after `learn_bound_min_samples` (5) clean runs: their maximum times
  `learn_bound_margin` (1.25). A clean run above it, or a censored one (spot loss, tail move,
  lost, limit, cancelled, stopped early, timeout) that outlasted it, raises it at once to that
  time times the margin; it comes down only after 5 new clean runs. Build, cargo-test, prebuild
  and build-slot work (and `cargo`/`snaprun.py` programs) never get one: their length hinges on
  cache state the record lacks. `lab status` marks `OVERRUN` past the bound (or past the
  `learn_high_quantile` of the eta's samples when there is none).
- The key is the recorded workload (program, numeric arguments without seeds, config basename and
  hash, `set=` hash, world size), kind, threads and host; a bare program adds the job-name stem. A
  commit is not part of it: the overrun raise is the regime-change guard. Simulations that report
  minutes are learned as speed (hours per sim minute, without length arguments), so another
  `hours` or a resumed attempt predicts from its remaining minutes; their bound scales a run's
  hours up for longer runs, never down, so a fixed load time stays inside it. Stopped-early runs
  are learned apart and never shorten a bound.
- `timeout_h` is never learned. Idle overcommit caps a task's timeout from its admission hours, so
  there a bound only raises est_h, never lowers it: a task whose est_h doesn't qualify never enters
  on a learned bound, and one whose bound runs past the lane's limit stays out.
  EC2 sizing and placement order still read `est_h` and configured speed.

**Learned thread bookings (LAB-IDLE, 2026-12-07).** eidolon showed 24/24 threads booked at load 8, wardian
8/12 at load ~2. A task is booked at the threads it was measured to use, not those it asked for:
- Measured use is one clean live run's CPU seconds (taskwrap: the child and every descendant it reaped)
  over its active wall time, kept per learned key (the key holds the threads asked, so a booking never
  changes the key), on any host.
- Once a key has `learn_threads_min_samples` (3) such runs, a pending task of it is booked at the maximum of
  the newest `learn_threads_window` (10) times `learn_threads_margin` (1.25), rounded up to whole threads
  and to whole instances, only when that is at most `learn_threads_fraction` (0.75) of its ask. Otherwise it
  keeps its ask. The booking is redone from the ask every pass, so a retry or new history books afresh.
- `Task.threads` becomes the booking (placement, L3 room, reservations); `meta.threads_asked` keeps the ask,
  which the program still runs with (its `-j`, affinity and environment are unchanged), and which history
  rows and keys record. `lab status` shows `booked N of M threads: measured ...` on a running task.
- Kept at the ask: builds, cargo tests, prebuild and build-slot work (their CPU use hinges on cache state,
  as their bounds do), A/B arms, and every **quiet** task: a timing task, a same-host comparison, a spec
  with `threads_hard = true`, or a task that asks for every thread of each host it names (sim-bench's CPU
  bench on eidolon). `meta.threads_hard` says why.
Code: `labkit/learn.py` (`threads_of`, `booked_threads`), `labkit/daemon.py` (`book_threads`),
`labkit/hosts.py` (`threads_hard`, `quiet_task`); tests: `tests/test_lab_idle.py`.

`lab history --learned [--job ID] [--limit N]` lists, per key and host, closed executions (live,
replay), the eta, the bound or why there is none, and learned host speed against the host with the
most samples (shown only; placement does not use it). The `learn_*` settings live under `[lab]`.

## Tree jobs: captures on any machine

Wrysk 2026-12-06: "make the capture jobs able to run on the remote cards too!!! stop depending on local
files! we can copy them!". A command job that names its checkout runs unchanged on the desktop or on
another host's card; the templates are `templates/job.toml` (any job: a script in a tree, its inputs in
`files`, its outputs under `$LAB_OUT`) and `templates/capture-job.toml` (tests + capture + sheet/film); a
timing uses `templates/timing-job.toml`:

- `tree`: the worktree it runs in. At submit labd pins its commit (uncommitted edits to tracked files
  become a snapshot commit; untracked files are left out and `lab submit` says which).
- `outputs`: the folder it writes (outside the tree). Elsewhere it writes under the job's folder there
  and labd mirrors it home into this folder as it runs and at the end. The scripts and helpers in it are
  uploaded with it.
- `files`: what it reads outside the tree (saves, configs), staged to the host.
- `tree_files`: what the tree needs that the source archive and git leave out; by default the voxel
  textures (`PORTABLE_TREE_FILES`, `[lab] tree_files`). The fine models, rigs and building models are
  tracked under `assets/`, so the commit carries them.
- `home` (optional): a CPU-only step on the desktop after the run's outputs are home, for sheets and
  films (PIL is not on the other hosts). It takes the job's `done_marker`.
On the desktop the run is the spec as written, in `tree`. Elsewhere labd ships the commit's source
archive (the cargo-test kind's), `snaprun.py --link-target` unpacks it under the host's labd root with
`target/` linked to the host's shared target dir (in that target's checkout, LABD-CHECKOUT), and `portrun.py` links `tree_files` into it and rewrites
each whole literal local path in the job's scripts (the tree, `outputs`, every staged file) to its copy
there. A script that runs `cargo` or `nextest` runs under labd's toolchain there (the needs come from the
scripts' text). A literal `/build` or `/home` path the scripts name that none of these cover keeps the job
on the desktop, and `lab submit` names it: add it to `files`, or write under `outputs`. Every run gets
`LAB_TREE`, `LAB_OUT`, `LAB_COMMIT` and `LAB_FILES`: each file of the list form of `files` is
`$LAB_FILES/NAME` (NAME its last path part), linked there on the desktop and staged there elsewhere, so a
script names no desktop path at all (templates/capture-job.toml; LAB-PORTABLE). A spec giving `commit`
runs that commit elsewhere (the tree's working state is not snapshotted). No host keeps a git checkout of its own (vesper's `~/cubarium` is a
deployed copy): the held target's checkout under `~/cubarium-train/lab/checkouts/` is the up-to-date checkout there,
built from exactly the submitted commit. Code: `labkit/kinds/command.py` (`portable`, `plan_portable`),
`labkit/daemon.py` (`prepare`, `remote_out`), `labkit/portrun.py`, `labkit/snaprun.py` (`link_target`);
tests: `tests/test_tree_jobs.py`.

## GPU

Code: `labkit/gpuguard.py` (inference, kernel-log watch, the hold), `labkit/hosts.py` (slots, lane);
tests: `tests/test_gpu_guard.py`, `tests/test_pause_gpu.py`. Why: on 2026-10-21 a GPU submission hung
the RTX 5080 ("device lost"), the kernel logged NVRM Xid 109 for 30 minutes while labd kept starting
GPU work, and the desktop froze. None of those jobs had said `gpu = true`.

- **Every GPU job is flagged.** `lab submit` (and labd, for a spec dropped into `incoming/`) sets
  `gpu = true` when the spec's argv, `command`, env, cached binary or a shell script it runs touches
  the GPU, and says so on stderr (stdout stays the job id). Signals: a cargo test run
  (`cargo test`, `cargo nextest run`, `cargo bench`) of `cubarium-gpu`, `cubarium` or `cubarium-godot` (`[lab] gpu_packages`: the latter two run GPU tests when a device is present), of the
  whole workspace (`--workspace`/`--all` without `--exclude cubarium-gpu`, or a bare `cargo test` in
  the workspace root), or with `--features rtx`; `cargo run -p cubarium-gpu`; `--gpu`, `gpu=on`,
  `--sink gpu`, `--gpu-target`, `--gpu-capture`, `--gpu-index`, `CUBARIUM_GPU=`/`CUBARIUM_GODOT_GPU=`;
  `godot` (`--headless` is no opt-out: the Rust renderer still draws; `--import`, `--no-gpu`,
  `--rendering-driver dummy`, `--version`, `--export-*` are); `nvidia-smi`; `blender` rendering
  (`-f`, `-a`, `--render-*`, `bpy.ops.render.render`); a binary (`binary = {...}`,
  `target/*/examples/NAME`) whose example or `src/bin` source names `cubarium_gpu`, `sink::gpu` or
  `wgpu`, unless its argv says `gpu=off`. `bash script.sh` (or a `.sh` command) has its text scanned,
  comments dropped, nested scripts too (three levels); `-c` code is scanned as text. Python scripts
  are not scanned. `cargo check`/`build`/`clippy` only compile and are never GPU. Every planned task
  (any kind, spawned ones too) gets the same check on its argv; the event is `gpu-flagged`.
- **Opting out.** `gpu = false` on a spec keeps it and all its tasks unflagged; the spec records the
  signals it overrode (`_gpu`, event `gpu-opt-out`). A flagged job whose `hosts` have no GPU slot is
  refused at submit.
- **A task that asks for any card shares it; a task naming the 5090 holds it alone** unless it says
  `gpu_share = true`; the 5080 is always one task (LAB-IDLE, 2026-12-07: Any card and Idle holders below).
- **A GPU fault is a note, never a hold** (Wrysk, 2026-12-06: "we need to ignore these faults. not
  once has any of these faults amounted to something we care about"; on 2026-12-05 a ComfyUI MMU
  fault held the 5090 lane for two hours with nothing of ours on it). Every tick labd reads the local
  kernel log for `NVRM: Xid` (`journalctl -k -f -n 0`; `/dev/kmsg` is the fallback; `[lab] gpu_watch`
  = auto | journal | kmsg | off, env `LABD_GPU_WATCH` overrides), each ssh host's card's journal, and
  each running local GPU task's logs for device loss. A fault is recorded: event `gpu-fault`
  (`held: false`; it no longer wakes `lab wait`), a log line, and a `note: GPU fault ...` line with its
  time, lane and kernel line in `lab status` and `lab gpu status` for a day (kv `gpu-faults`; a flood of
  the same fault within a minute counts as repeats on one note). No task is stopped, delayed or refused
  for it; a task that itself fails fails on its own exit code. Holds an older labd left (kv `gpu-hold`)
  are cleared when labd starts (`gpu-resumed`), and `lab gpu resume [LANE]` is a harmless no-op.

For work that does not need clean timing, set `gpu = true` (any card: the 5090 when it is free, else
another; Any card below), `gpu_share = true` and a positive finite `vram_gb` peak in GiB per task. These
rules are the 5090's; a named `"5090"` outside a timing is refused at submit unless it says why (One host
only). Shared tasks stack
up to `[hosts.desktop] gpu_share_max` (default 3) if their combined declared peaks plus a
3 GiB reserve fit current free VRAM (conservatively counting already-allocated peaks too).
Paused/frozen tasks retain budgets. A task naming the 5090 without `gpu_share` is exclusive; an eligible
exclusive task at the head of priority/FIFO order blocks later shared starts. CPU/memory limits still apply.
The 2 s / 1.5 GiB watchdog and Xid hold protect shared tasks and only stop labd units.
`lab status` shows shared tasks and budgets. `lab share JOB --vram N` updates pending 5090
tasks and future defaults; running tasks retain settings, and already-launching tasks cause
refusal (see `lab events`).

**Any card (LAB-ANY-GPU, 2026-12-06).** Wrysk: "they shouldnt even be asking for a specific card.. the
jobs should just be assigned. thats the whole point of labd" and "nothign is going to run on the 5090 lane
for a while ... SO many gpus!". A task with `gpu = true` (labd's GPU inference marks a task so too) that is
not in a timing job and did not say `gpu_fallback = false` asks for any card. labd gives it, in this
order, the first card that can run it now, `local_only` included, and shares it (LAB-IDLE, 2026-12-07:
labd sets `gpu_share` on it, with the `[lab] gpu_default_vram_gb` budget (5) when it declared no `vram_gb`;
it already shared every remote card; the 5080 stays one task):
1. the **5090** when it is really free: no labd task holds the seat it needs, the owner is not using it
   (In use below: ComfyUI's queue, any outside program computing there) and, for a shared task, its VRAM
   admission. An exclusive task on it asks an idle ComfyUI to release its memory at launch, as before;
2. the **5080** under its rules (allow marker, Godot app closed, one task, its VRAM, not in use);
3. **vesper's 3080 Ti**, then **wardian's 3070**, when the task can run on that host at all (no local
   files, memory and threads within the host's caps, labd's toolchain there) and the card admits it.
There is no fixed delay: only while the 5090 lacks memory that an IDLE ComfyUI is being asked to free does
a remote card wait `[lab] gpu_any_card_remote_after_s` (20 s). A task with no `vram_gb` runs off the 5090
under `[lab] gpu_default_vram_gb` (5). Its running reason, `lab status` and `lab gpu status` say `given the
LANE (asked for any card): why` (`given the 5090` when it got the 5090); with no card open it waits and
says why card by card (`not moved: 5080: ...; 3080ti: vesper cannot run it: ...; 3070: ...`). A retry
asks for any card again. Never moved: a task naming a card, both phases of a `timing` job, `gpu_fallback =
false`. Not done: a task already running is never moved to another card, even before it opens the card
(it cannot be told apart from one mid-way through work it would lose; a `prebuild` phase gives that for
free: the GPU phase is placed only when the build is done). Code: `labkit/gpuguard.py` (`any_card`,
`GpuGuard.any_card_refusal`, `GpuGuard.fallback`), `labkit/daemon.py` (`schedule`); tests:
`tests/test_any_card.py`.

**In use outside labd (2026-12-06).** Wrysk: "if i run something, it should implicitly get put into labd
as like 'in use'". Every 5 s on the desktop and 20 s on each ssh host with an NVIDIA card, labd runs one
probe through that host's own shell (`GpuGuard.in_use_tick`, `IN_USE_PROBE`): `nvidia-smi` lists every
process on each card with its SM share and memory, and a process whose environment lacks labd's
`LABD_TASK=1` is the owner's. A card whose outside processes together reach `[lab] gpu_in_use_sm` (40 %)
SM, or whose ComfyUI queue is busy (the evictor's reading, `labkit/evict.py`), is in use, and stays so for
`[lab] gpu_in_use_hold_s` (120 s) after the last such reading, so labd never lands between two ComfyUI
steps. An in-use card takes no task on the 5080 or a remote card (wardian is the owner's display PC,
vesper a laptop they use) and no any-card task on the 5090; a task naming the 5090 keeps the 5090's
older rules. Memory alone is not use (an idle ComfyUI is asked to release; VRAM admission counts what
is free); a desktop session's compositor and browser stay under the threshold; an unreadable card is not
in use. `lab status` and `lab gpu status` print it: `desktop-5090: in use by Wrysk: python3, 90 %, 26.3
GB`. This joins what labd already had: the ComfyUI queue reading and idle release (`evict.py`), the
Godot app check for the 5080, the idle-exclusive SM sampling (visibility only), and on every host the
outside CPU load (`external_load`) and live memory that placement already subtracts. `LABD_GPU_IN_USE=off`
(or `[lab] gpu_in_use = "off"`) stops the probe; the test suite sets it.

**The 5080 while Wrysk is away (2026-12-13).** Wrysk: "if my pc is idle then the 5080 is always free".
hypridle touches `$XDG_RUNTIME_DIR/desktop-idle` (`[lab] desktop_idle_file`) after about five to ten minutes
without input and removes it on input (`~/.config/hypr/hypridle.conf`). While that file exists and a
`hypridle` process runs, the 5080 needs no allow marker, the Godot app does not close it, and it is shared like
the 5090 (`Host.display_shared`: up to `gpu_share_max` shared tasks, each within the VRAM budget plus the 3 GiB
reserve). Wrysk's own compute there (`in_use`), the watchdog and the never-a-timing rule still apply. Coming
back stops nothing: running tasks finish and new work follows the rules below again. Events: `desktop-idle`,
`desktop-active`. Code: `labkit/gpuguard.py` (`DESKTOP_IDLE`, `GpuGuard.desktop_idle`); tests:
`tests/test_desktop_idle.py`.

**GPU fallback (2026-12-04, widened 2026-12-06; for a task naming the 5090).** Wrysk: "labd needs to stop banning the 5080 because
some bs from comfyui" and, on moving GPU tests there by itself, "yes, as long as the app is closed";
LAB-UNBLOCK (2026-12-06): "we really need to stop blocking everything because the 5090 is in use". A
shared task naming the 5090 (`gpu = "5090"` with `gpu_share = true`; `gpu = true` is Any card above)
that the 5090 refuses for VRAM, whoever holds it, starts on the first of these lanes that admits it like
a task naming it:
- the desktop's **5080**, at once: only while `[lab] gpu_5080_allow_file` (default
  `/build/cubarium-tools/allow-5080`, the marker `cargo-slot.sh` checks) exists, the Godot app is not
  running, nothing else runs on that lane, and it has the declared `vram_gb` plus 3 GiB free;
- **vesper's 3080 Ti** (16 GB), then **wardian's 3070** (8 GB; never a task whose `vram_gb` + 3 GiB
  exceeds it), after the 5090 has refused it for `[lab] gpu_fallback_remote_after_s` (90) in a row,
  so a ComfyUI release or a peer ending gets its chance first; only a task that can run on that host
  at all (no local files, `local_only` or host pin: cargo-test jobs stage their source), admitted by
  that card's free VRAM over ssh, shared as every remote lane is;
- eidolon's 5600 XT is for basic renders only: never a fallback.
Never moved: exclusive tasks, both phases of a `timing` job, tasks naming another lane, and tasks whose
spec says `gpu_fallback = false` (`cargo-slot.sh` with `SLOT_GPU=5090`, benches, merge checks given a
`--gpu`). A moved task is a task of its new lane from launch on (its row names the lane;
`meta.gpu_moved` keeps the request, the lane and why): that lane's selector and
`CUBARIUM_TEST_GPU_LANE`, its admission and watchdog. Unlike a named 5080 task, it keeps the 5090
lane's water. A moved task that goes back to pending (a retry) asks for the 5090 again. Its running
reason and `lab gpu status` say `moved from the 5090 to the LANE: ...`; a waiting task whose move did
not happen says why lane by lane (`not moved: 5080: ...; 3080ti: ...`). Event: `gpu-moved`. Code:
`labkit/gpuguard.py` (`GpuGuard.fallback`); tests: `tests/test_gpu_fallback.py`,
`tests/test_gpu_fallback_lanes.py`.

**Requeue after a watchdog stop (LAB-REQUEUE, 2026-12-07).** A task a VRAM watchdog stops (too little
free VRAM, or the card could not be read) goes back to pending by itself and its job keeps running, unless
it is in a timing job. It may then run on any open card, even if it named one, and a nextest suite leaves
out the tests that already passed. Each task gets `[lab] watchdog_requeues` such requeues (default 2);
after that it fails and its job aborts as before. Events: `gpu-task-stopped`, then `requeued` (reason
`VRAM watchdog stop, attempt N of M: ...`); `lab status` shows that reason while the task waits. Code:
`Daemon.watchdog_requeue`; tests: `tests/test_lab_requeue.py`.

**Resuming a stopped suite (2026-12-06).** `lab revive JOB` also requeues an aborted job's tasks a
VRAM watchdog stopped (one that ran out of automatic requeues), on whichever lane is open. A cargo-test `cargo nextest run` suite then leaves
out every test its log shows passed (`snaprun --resume-skip`: a nextest profile whose default-filter
excludes them, written beside the outputs; nextest ignores `-- --skip` once `-E` is given). Code:
`labkit/kinds/cargo_test.py` (`resume_skip`), `labkit/snaprun.py` (`resume_command`); tests:
`tests/test_render_resume.py`.

Use **exclusive only for measuring; long work shares**.

**Idle holders (LAB-IDLE, 2026-12-07).** Wrysk: "labd is not doing a very good job of allocating compute".
A cargo-test asking for any card held the 5090 alone for 7,885 s, mostly at 0 % use, while GPU work waited
two hours behind it ("waiting for an earlier exclusive GPU task on desktop"). Exclusivity exists so timings
are clean; a holder that is not using its card has nothing to protect. So:
- Two changes. A task asking for any card (`gpu = true`, labd's GPU inference included) now shares (Any card
  above), so most exclusive holds are gone. And an exclusive holder on the 5090 that sits idle takes shared
  tasks beside it.
- Idle: while a ready GPU task waits for its card (or a shared task already runs beside it), labd samples
  the holder's own process tree every 30 s with a bounded `nvidia-smi pmon -s um`: its SM % and the memory
  its processes hold. A process pmon shows as "-" (a resident, idle context) reads 0 %. Once the SM average
  stays under `[lab] gpu_idle_join_sm` (10 %) and the held memory stays under `gpu_idle_join_vram_gb`
  (2 GiB) for `gpu_idle_join_min` minutes (10), shared tasks may start beside it.
- They start under the shared rules: `gpu_share_max` counts the holder; the VRAM budget counts its declared
  `vram_gb`, or `gpu_default_vram_gb` when it declared none, plus the 3 GiB reserve. The lane's watchdog
  then covers it as a shared lane (below 1.5 GiB free it stops every GPU task there, the holder included).
- Never joined: a task of a timing job (its time cap applies as before). A task that wants the card alone
  (naming the 5090 without `gpu_share`) still waits for it, and an exclusive task waiting earlier in
  priority/FIFO order still holds later shared starts back.
- Waiting reasons and `lab status` name the holder: `waiting behind exclusive JOB/TASK (GPU 4% for 10 min;
  shared tasks may join it)`. A sample that fails resets the window; a daemon restart starts a fresh one.
  `gpu_idle_join_min = 0` turns joining off and keeps the reason.
Code: `labkit/gpuguard.py` (`GpuGuard.idle_tick`, `joinable`, `pmon_holder`), `labkit/hosts.py`
(`gpu_waiting`, `Usage.gpu_joinable`), `labkit/daemon.py` (`usage`, `schedule`); tests:
`tests/test_lab_idle.py`, `tests/test_gpu_timing.py`.

### Separate shared work from exclusive timing

A `command` job can supply `timing`, a nonempty argv executed after successful
`argv`. It requires `gpu = true` or `"5090"` and a positive finite `vram_gb` peak.
Optional `prebuild` runs CPU-only first, then `argv` always shares the GPU (even
if `gpu_share` is omitted or false), then `<task>-timing` waits for exclusive use
of the same GPU on the same host. Waiting phases hold no resources. Existing
priority/FIFO admission applies, including draining shared tasks before timing.

`timing_max_min` is a positive finite minute cap, default 15, starting when timing
launches; a smaller `timeout_h` or quick-task cap still applies. Exceeding the cap
kills the timing task with an explicit timing reason. Systemd also enforces the
cap while labd is down. Pause/resume follows ordinary task timeout semantics
(systemd's wall-time cap keeps counting while paused); cancel and restart recovery
use the timing task's persisted unit and result, without repeating completed work.
`lab status`, `lab gpu status` and `lab top` label the timing phase and cap.

`timing` supports the same placeholders, binary and staged files as `argv`.
Both GPU phases share `{out}` and `cwd`, so timing can measure the work's outputs;
timing logs go to `{job}/<task>-timing/`. `done_marker` and produced artifacts are
checked/published only after timing; `fail_marker` still applies to both GPU
phases. Liveness and `resume_argv` apply to the work phase. Prebuild keeps its own
`{out}` as described below. Specs without `timing` keep their existing behavior.

```json
{
  "kind": "command", "gpu": "5090", "vram_gb": 4,
  "cwd": "/path/to/your/worktree",
  "threads": 4, "mem_gb": 8,
  "prebuild": ["cargo", "build", "--release", "--example", "my_probe"],
  "argv": ["target/release/examples/my_probe", "prepare", "{out}"],
  "timing": ["target/release/examples/my_probe", "measure", "{out}"],
  "timing_max_min": 5, "done_marker": "DONE"
}
```

### Build before reserving the GPU

For a `command` job, move CPU-only compilation into the optional `prebuild` argv.
Declare `gpu` explicitly. A literal `cwd` keeps the job on the desktop, so outside a timing it says why
(`confine = "allow"`, `why`; One host only); a job that can run anywhere is a tree job, which builds in its
own script (Tree jobs). For example (JSON):

```json
{
  "kind": "command", "gpu": true, "gpu_share": true, "vram_gb": 4,
  "cwd": "/path/to/your/worktree", "confine": "allow", "why": "the Godot check of this worktree as it is",
  "threads": 4, "mem_gb": 8, "timeout_h": 1,
  "prebuild": ["cargo", "build", "-p", "cubarium-godot"],
  "argv": ["godot", "--headless", "--path", "game", "--quit-after", "2"]
}
```

labd plans `<task>-prebuild` (default `run-prebuild`) and `<task>` (`run`). The build
uses the declared threads and memory, with **no GPU slot, VRAM reservation, device
selector or GPU watchdog**. `prebuild` is a CPU-only contract: do not render or run
GPU tests there (`cargo test --no-run` is fine). The GPU phase waits for a successful
build, then reacquires CPU/memory and the usual GPU budget on that same host. Its
wait holds **no threads, memory or VRAM**. A missing/down build host must return;
compiled files are not automatically moved to a different host.

Both phases share `cwd`, env, inputs and file staging. The remote default cwd is
the GPU phase's output directory. `{out}` and logs belong to each phase separately:
put shared build products in `cwd` or under `{job}`, rather than the prebuild's
`{out}`. Results/markers, liveness and produced artifacts belong only to the GPU
phase; `timeout_h` and retries apply independently to each phase (queue time is
excluded). Job pause/resume and cancellation cover both phases. Restart recovery
uses each phase's existing unit and result file. `lab gpu status` and task reasons
report prebuild versus GPU admission/running; pending GPU work still reports VRAM,
exclusive/count limits and fault holds.

For an existing script that does `cargo build ...; godot ...`, move the build
command into `prebuild` and leave the render command in `argv` (or keep a run-only
script there). Both phases must use the same Cargo target directory and cwd;
`prebuild` does not pin a mutable source checkout. Specs without `prebuild` retain
their current admission and reservation behavior. No new CLI command is needed.

**Wardian's 3070 (2026-11-30).** The RTX 3070 left eidolon around 10-29 and is now in wardian, the
display PC; `[hosts.wardian]` carries the lane. Everything below applies with wardian for eidolon
(lane `wardian-3070`, PCI 09:00).
The RTX 3070 is the `gpu = "3070"` lane for small headless stills and captures.
It always shares by budget: declare a positive finite `vram_gb` peak; up to
`[hosts.wardian] gpu_share_max` tasks may stack while combined peaks plus 3 GiB fit
live free VRAM. CPU/memory limits and paused/frozen GPU claims still apply.
The selector is `MESA_VK_DEVICE_SELECT=10de:2484!`; binaries, saves and configs use
the usual SSH artifact/`files` staging and outputs sync home. A task-local 2 s
watchdog survives daemon restarts and stops only its own systemd unit or setsid
child session below 1.5 GiB free or on probe failure. Cursor-based `journalctl -k`
reads over the existing SSH transport persist across restarts; an Xid stops this
lane's labd tasks and holds `wardian-3070` until `lab gpu resume wardian-3070`.
New tasks wait if the remote journal cannot be read. `lab gpu status` shows the
lane, budgets and SSH kernel-watch state. After the parent deploys and restarts
labd, submit `runs/lab-eidolon-gpu-2026-10-23/smoke.json`; its small specimen render
checks headless wgpu and binary compatibility without a display.

**Remote lanes and vesper's 3080 Ti (2026-12-04).** Wrysk: "add vesper's gpu as a labd lane i
guess?". Wardian's lane is now the general case: a remote lane is an ssh host's own card, named in
`labkit/core.py` (`GPU_DEVICES` gives its selector, `REMOTE_GPU_LANES` makes it remote,
`GPU_ADAPTER_NAMES` its `CUBARIUM_GPU` when the lane name is not part of the adapter name) and
listed in that host's `gpu_lanes`, with its `gpu_pci_buses` and `gpu_share_max`. Everything above for
the 3070 applies to each. Vesper's RTX 3080 Ti Laptop GPU (16 GB, PCI 01:00, beside an Intel iGPU) is
`gpu = "3080ti"` (lane `vesper-3080ti`): selector `MESA_VK_DEVICE_SELECT=10de:2420!`,
`CUBARIUM_GPU="3080 ti"` (the water and renderer pick the adapter whose name contains it), resume with
`lab gpu resume vesper-3080ti`. An Xid naming a configured PCI bus holds that lane, any other Xid on the
host holds all of its remote lanes. Vesper is a laptop: while it sleeps or is away (`lab hosts` shows it
down) its tasks wait, they do not fail. `scripts/sim-bench/submit.py --water gpu --host vesper` times
the GPU water on this lane (one shared, budgeted job that owns vesper's threads; not the 5090's
exclusive timing phase); `--remote-gpu` stays for a host with no lane.

**Eidolon's RX 5600 XT: basic renders only (2026-12-05).** Wrysk: "we could probably add eidolons amd gpu
to labd and use it for like basic renders that dont need timing or realtime frame rates". Eidolon's AMD
Radeon RX 5600 XT (Navi 10, 6 GB, no hardware ray tracing, PCI 03:00, beside an integrated Radeon 610M
that drives its desktop) is `gpu = "5600xt"` (lane `eidolon-5600xt`): selector
`MESA_VK_DEVICE_SELECT=1002:731f!`, `CUBARIUM_GPU=navi10` (RADV names it "AMD Radeon RX 5600 XT (RADV
NAVI10)"), resume with `lab gpu resume eidolon-5600xt`. **What belongs there:** headless captures, stills
and render tests that need no frame rate, no timing and no ray tracing, with a small `vram_gb` (a desktop
session keeps ~0.6 GB, so with the 3 GiB reserve about 2.4 GiB is left to share). Never timings: a
`timing` phase, an A/B arm and `scripts/sim-bench/submit.py --water gpu --host eidolon` refuse the lane
(`labkit/core.py` `BASIC_GPU_LANES`). The probes are per vendor (`core.gpu_vendor`, from the selector's
PCI vendor id): an AMD lane's free VRAM is `mem_info_vram_total - mem_info_vram_used` from its sysfs
directory (hosts.toml `gpu_pci_buses`), read over ssh by labd and every 2 s by the task's own watchdog,
and the card there must still be 1002:731f or admission closes; its fault watch reads the same ssh
kernel journal for amdgpu faults (ring timeouts, GPU resets and recoveries, page faults, hangs, an
amdgpu line saying "failed"). A fault naming 03:00 holds the lane; one naming another device (the 610M)
does not; one naming no device holds every AMD lane on the host. Xid rules for the NVIDIA lanes are
unchanged. Eidolon is also the CPU timing host: GPU work here still takes CPU threads like any task.

After merging into the main checkout, run `systemctl --user restart labd.service`:
the installed daemon runs from that checkout. Running task units survive and are reattached;
compare `lab status` before and after. Sharing controls need no further restart.
