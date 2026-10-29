---
design_status: proposal
last_reviewed: 2026-10-28
decision_refs: []
---

# labd advisor: learned run times, post-mortems, and a Claude-API judge for the edge cases

Wrysk, 2026-10-28: "wrt/ labd, theres like a lot of edge cases where we are leaving compute on the table.
can we implement something that will use the claude api to periodically make judgement calls as to how
to allocate resources? it should work both on estimates given as well as learned history of how jobs
run. (maybe it keeps little port-mortems.) ... i have 200 api credits a month though so as long as we
keep it light i dont think we'll hit any significant amount of usage". The parent's sketch (learned
history without the API, an event-triggered advisor with a fixed action menu, no money, advise-only for
about two days first) was answered "k sounds legit". This document is that sketch written out. It is a
proposal; nothing here is built.

**Wrysk's call, 2026-10-28: the review's smaller plan.** After the independent review
(`design/7_Research/astra-labd-advisor-2026-10-28.md`) Wrysk said "lets do advisor plan B". In order:
1. deterministic fixes: EASY backfill (merged e8136422), reliable run and wait history, conservative learned
   estimates, deterministic EC2 tail and host-flexibility rules;
2. then measure what's still lost;
3. then a Claude advisor limited to notes and suggestions;
4. acting only if its record shows it would pay, and only on Wrysk's go.

The two-day advise-only period collects evidence; it is not an automatic promotion deadline.

**Wrysk's call, 2026-10-28, on host pins (§9 question 2):** "jobs should be pinned by resource requirements, not by
hostname. needs fast gpu or bigger vram, gets assigned to desktop automatically. pinning to machine explicitly should
be rare. we happen to be in a spot where the cores on eidolon are essentially the same as the ones on here, although i
guess that may not be true generally." So `flex_hosts` is dropped. labd derives each job's needs (GPU, tools, local
files, same-machine timing) and treats a host name as a rare explicit pin. Per-host speed is learned from the run
record, not assumed. Code references are to `main` at 81d9a7f6 unless marked `lab-backfill`.

## 1. The problem, with numbers

**Method.** A read-only replay of `~/.local/state/labd/events.jsonl` and `labd.sqlite` over the 168 h
ending 2026-10-28 05:08. Each task attempt runs from its `started` event to its `task-done`,
`task-failed`, `task-lost` or `requeued` event (or its job's `aborted`/`cancelled`), minus
`task-frozen`/`task-paused` spans, charging the spec's `threads` (quick tasks excluded: their pool is
extra). Capacity is `usable` from `config/lab/hosts.toml` (desktop 28, eidolon 24) and, for EC2, the
vCPUs of each instance from `ec2-launching` to `host-down`. A task "waits" from its job's `planned` (or
its `spawned` event, or its last dependency's end, or a `requeued`) to its next `started`. A waiting
task is "eligible" for a host when `hosts.allowed()` rules pass (host list, `local_only`, EC2 opt-in);
GPU tasks are left out of demand. One-minute steps. "Packable" counts what the waiting tasks could have
filled, smallest first, inside each minute's idle threads.

Known biases: released batch instances (`hosts.py` `RELEASE_FILE`) leave no event, so a batch is counted
fully charged to its end (eidolon idle is understated, notably the night of 10-27); desktop outside
load is not in history (desktop idle is overstated: `lab hosts` showed load 101.9 on the desktop today);
memory, L3 group room and GPU admission are not modelled for eligibility.

| host | capacity th-h | labd charged | idle th-h | idle while an eligible task waited | packable |
| --- | ---: | ---: | ---: | ---: | ---: |
| desktop | 4704 | 3919 (83 %) | 785 | 162 | 66 |
| eidolon | 4032 | 1643 (41 %) | 2389 | 177 | 164 |
| EC2 (7 instances) | 1386 | 1232 (89 %) | 154 | 47 | 37 |

What the numbers say:

1. **Most idle is structural, not a scheduler miss.** Eidolon sat 59 % idle, but only 177 of its 2389
   idle thread-hours had an eidolon-eligible task waiting. **833 thread-hours of eidolon idle coincided
   with waiting CPU work that its own `hosts` list or `local_only` kept off eidolon** (capped per minute
   at eidolon's idle). The top jobs: grow-speed 110, vh-stay-wide 81, sc2-study 32, wsp-aba-512 31,
   one-test-binary-proof 28, water-air-skip-timing 25, two census A/Bs 24 each, all `hosts =
   ["desktop"]`. Many of these are timing or measurement runs that must stay on one host; some are not.
   That choice is the submitting session's, so it is the advisor's best "judgement" target and the one
   it may not take alone (section 4).
2. **Estimates are far off, and almost always too long.** Completed tasks in the window, actual wall
   time over `est_h`: `command` 867 tasks, 372 (43 %) with no `est_h`, median 0.20, 18 % within 2x;
   `build` 206, median 0.13, 1 % within 2x; `cargo-test` 561, median 0.03; `ab` 151, median 0.19, 30 %
   within 2x; `batch` 2, median 1.67 (both overran). Inflated estimates block backfill (a backfill must
   end before a reserved start, `daemon.py` L1550), push the EC2 sizing (`ec2.py` `worth` L317) and make
   `lab status` ETAs meaningless. Missing estimates are worse: an unestimated running task keeps an
   unknown end and blocks every reservation forecast on its host (`daemon.py` L1669).
3. **One overrun costs a host for hours.** glowcap-3-slow (an 18-thread batch, `est_h` 4) ran 8.7 h on
   eidolon. Once overdue, `reservation_start` (`daemon.py` L1657-1685) slides its end to now + 30 min
   each pass, and sim-act-timers-180m (12 threads, eidolon only, `est_h` 14) held a reservation from
   10-27 09:19 until it started at 10-28 04:46: **19.5 h waiting**. During 10-27 17:44-20:20 eidolon had
   10-11 idle threads while 3-thread lj-quest, shredder-leave2 and bw-crowns tasks (all allowed there)
   waited. Their 10-20 h estimates could not end before a start that kept sliding to "30 min from
   now" (an inference from the rule; labd keeps no history of wait reasons to confirm it). EASY backfill on `lab-backfill` (uncommitted `still_fits_at`/`placements` in
   `.claude/worktrees/lab-backfill`) fixes the blocking rule; it still trusts the same estimates.
4. **EC2 drains slowly and dies often.** The open c7g.16xlarge fell from 64 to 22 charged threads
   between 10-28 00:00 and 04:40 with nothing EC2-eligible waiting: the "24 % utilized" Wrysk saw.
   Across all instances, 107 thread-hours of EC2 were idle with nothing waiting (about $1.25 at $0.75/h
   for 64 vCPU). `tail_fraction = 0.25` moves tails only at or below 16 charged threads, so the tail
   move never fired at 22, while eidolon had 9-17 idle threads. **Seven spot losses in 24 h**
   (10-27 06:05 to 10-28 05:09; lifetimes 0.34-8.7 h; 105 spot-loss requeues; at most 622 thread-hours
   were running when lost, an upper bound since checkpoints every 20 sim-minutes cut the replay). Every
   relaunch reused the same type in the same way; nothing in labd learns "this type is being reclaimed
   today".
5. **Waiting is large.** 1938 CPU task-waits added up to 7240 waiting thread-hours (943 more on GPU
   tasks), so even small gains in ordering matter.

Of the four sources the brief named, two are deterministic (estimates, the overdue slide) and belong in
labd's own code. The other two (host pins, EC2 type and tail timing) are judgement calls, which is where
an advisor earns its cost.

### Measured after the deterministic fixes (plan B step 2, 2026-10-29)
Live history (LAB-HISTORY) over the 25 h from 10-28 10:15 to 10-29 11:15, after EASY backfill, LAB-NEEDS,
LAB-LEARN, EC2-TAIL and LAB-REBOOT. Same replay method as above, at one-minute steps:
- Eligibility is the host each task later started on.
- L3 group room, memory and outside load are not modelled, so "packable" is an upper bound.
- Rows with no `ended` (cancelled, no `rc.json`) end at their `recorded` time.

| host | capacity th-h | idle th-h | idle while a task waited | packable |
| --- | ---: | ---: | ---: | ---: |
| desktop | 700 | 178 (25 %) | 177 | 117 (17 %) |
| eidolon | 600 | 77 (13 %) | 15 | 12 (2 %) |

- **Eidolon is solved.** Idle fell from 59 % to 13 %, and nearly all of that 13 % had nothing waiting that could
  run there.
- **The desktop residual is reservation holds.** Of the 117 packable thread-hours:
  - 72 were 3-thread fork runs;
  - 34 were the 12-thread shredder timing run, which needs one L3 group;
  - the rest were small.

  Their waits are all class `reserved`: 595 thread-hours on the desktop, plus 76 for outside load.
- Two causes are known:
  - **The overdue slide.** sim-gc-paired had `est_h` 16 for a run of about 40 h. From 06:00 to 11:05 it read as
    "ends in 30 min" and kept 3-thread forks waiting. `lab estimate` (LAB-ESTIMATE, in test) lets the job's owner correct it.
  - **A worker's detached 3 h A/B outside labd,** 01:00-04:08, counted as outside load. Briefs now send every run
    over 5 min through labd.
- The rest is L3 group room for the 12- and 16-thread reservations, which this replay can't separate.
- Finished runs over 10 min used 74 % of the CPU threads they were charged.

**Wrysk's call, 2026-10-29: "go with A, do the wait-reason step first".** The advisor is on hold. labd first
records why each run waits: host full, no room in one L3 group, or held behind a bigger job's reservation. The
advisor is revisited only if that measurement shows judgement calls left.

## 2. Post-mortems and learned estimates (no API)

### Schema: table `postmortems` in `labd.sqlite`

Added beside the others in `store.py` L108-123. One row per task attempt, written in `task_ended`
(`daemon.py` L875-926, after the emit at L923) and `task_lost` (L928-962, before the requeue), and
emitted as a compact `post-mortem` event:

| field | meaning |
| --- | --- |
| `job, task, attempt, kind, host, grp` | identity and placement |
| `key`, `key_parts` | the learning key (below) and its parts as JSON |
| `threads, instances, mem_gb, mem_peak_gb` | asked; `mem_peak_gb` already comes in `rc.json` |
| `cpu_s` | child CPU seconds (new: `taskwrap.py` reads `resource.getrusage(RUSAGE_CHILDREN)` into `rc.json`; systemd units also give `CPUUsageNSec`) |
| `est_h, learned_h` | the submitted estimate and the learned p50 in force at start (for scoring) |
| `eligible_at, started, finished` | wait start, run start, end |
| `wall_h, frozen_h, paused_h` | active wall time and the spans that do not count |
| `wait_s` | JSON `{reason class: seconds}` (below) |
| `sim_minutes, sim_min_per_h` | from the run's `status` minute file when there is one (`ec2.py` `tail_progress` L126 reads the same) |
| `released` | JSON list of `[instance, at]` (new `instance-released` event from `note_released`, L856) |
| `outcome` | `done`, `failed`, `stopped-early` (a `[[stop]]` rule ended it), `spot-loss`, `tail-move`, `limit`, `lost`, `cancelled` |
| `rc, reason` | as stored on the task |

Wait reasons: `schedule()` already rewrites each pending task's `reason` every pass. A small classifier
(`reserved`, `outside load`, `build slot`, `gpu`, `upload slot`, `live memory`, `paused`, `phase`,
`input`, `preempt`) runs at each update, and the task row's `live` JSON keeps `{class: [since, total]}`,
so the counts survive a restart. The post-mortem copies it.

### How estimates are learned

- **Key, most to least specific.** (a) `kind` + a normalised command signature: the example or binary
  name, numeric run arguments (`hours`, sim minutes, threads, world size, `config=` basename), with
  paths, seeds, commit hashes and output dirs stripped; (b) `kind` + job-name stem + task-name stem
  (digits, seeds and `-s3`-style suffixes stripped); (c) `kind`. The first level with enough samples
  wins.
- **Statistic.** Per key, the last 20 clean samples. For simulations that report minutes the model is
  speed, not duration: `sim_min_per_h` per (key, host, threads), so a run of different length and a
  different host both predict. Otherwise the log of `wall_h`. labd keeps p50 and p90 (nearest-rank on the
  log values). Host speed comes from the same samples: when one key has samples on two hosts, their
  ratio of medians becomes that host's learned `speed` for that kind, which replaces the hand-set
  `speed = 1.0` in planning only.
- **Cold start.** Fewer than 3 clean samples: the submitted `est_h` stays, and labd shows the kind-level
  ratio as a hint only. No `est_h` and no history: the kind's p90 from level (c), marked as a fallback,
  so an unestimated task stops blocking forecasts. Reaching 3 samples switches the key on.
- **Outliers.** Only `done` and `stopped-early` rows with `rc = 0` count. Spot losses, tail moves,
  limits and requeues are excluded (their replay is not the job's length); frozen and paused spans are
  subtracted; a run whose sim minute stalled (a `task-stalled` event) is excluded. `stopped-early` is
  learned under its own outcome, since a stop rule usually ends a run long before its `est_h`. A sample
  outside 4x of the key's median is kept in the table but left out of the statistic until a second one
  agrees.

### Where labd uses them

One function, `Daemon.learned(task, host) -> (p50, p90, source)`, near `eta` (L2307). The submitted
`est_h` is never overwritten; the spec keeps it.

| consumer | today | with history |
| --- | --- | --- |
| backfill admission, `span_h` (L1550; `late` in `lab-backfill`) | `est_h` | learned p90: underestimating a backfill delays a reservation |
| running ends, `reservation_start`/`running_ends` (L1669-1672) | `started + est_h`, overdue → now + 30 min | p50 end; past it, the remaining time from sim progress when known (`tail_progress`); past p90 with no progress, now + max(`overdue_grace_min`, p90 − p50) |
| ETA in `lab status` (`cli.py` L170) and `lab top` outlook | `est_h` minus elapsed | p50, marked `~` when learned; "overrun" past p90 |
| EC2 sizing, `estimate`/`fill_profile`/`worth` (`ec2.py` L48, L69, L317) | `est_h`, configured speed | p50 work, p90 longest task, learned host speed; plus measured cores (`cpu_s / wall`) so the fill profile can say "these tasks use 1.8 of their 3 charged threads" |
| idle overcommit `max_h` and preempt `preempt_max_est_h` | `est_h` | learned p90 (conservative) |
| `timeout_h` | user-set | **unchanged**: a learned number never shortens a timeout |

## 3. Triggers and the snapshot

### The split

labd stays stdlib-only under `/usr/bin/python3` (`design/lab-daemon.md`; the user unit runs
`/usr/bin/python3 scripts/lab/labd`), and the `anthropic` SDK is not installed there. So the advisor is
a **separate process**, `labd-advisor.service`, in its own `uv` venv with the SDK. labd decides *when*
(deterministic triggers, debounce, caps) and writes the snapshot; the advisor calls the API and sends
its answer back through the existing control spool (`state/control/*.json`, applied in `controls()`
L431-468), the same door sessions use. labd validates every op again. If the advisor process, the
network or the API is down, labd keeps scheduling exactly as without it; snapshots simply go unanswered
and expire.

### Triggers (labd, in a new `labkit/advisor.py`, ticked from `step()` L2247 after `ec2.tick()`)

| trigger | condition | debounce |
| --- | --- | --- |
| `idle-waiting` | a host has ≥ 4 idle threads and an eligible task waits (or barred CPU work waits while ≥ 8 threads idle), held 10 min | fingerprint = (host, sorted waiting task ids); never re-sent unchanged |
| `overrun` | a running task with ≥ 4 threads passes learned p90 by ≥ 30 min and blocks a reservation | once per task |
| `spot-loss` | `host-down` with reason spot loss (`ec2.py` L686) | immediate; at most 1 per 15 min |
| `approval` | `approval-needed` (`open_request`, `ec2.py` L490) | immediate; the advice is a suggested type, never an approval |
| `ec2-tail` | EC2 fill below 50 % of usable for 15 min with nothing EC2-eligible waiting | once per instance per hour |
| `heartbeat` | every 2 h while anything runs or waits | skipped when the queue is empty |

Rate limits: at least 20 min between calls except `spot-loss` and `approval` (5 min); at most 40 calls a
day; triggers that fire inside a gap are merged into the next call. Expected rate from the window above:
15 idle episodes on eidolon and 77 short ones on the desktop in 7 days, 7 spot losses on a bad day, and
up to 12 heartbeats, which after merging comes to roughly **10-25 calls a day**.

### The snapshot (`state/advisor/snap-<seq>.json`, kept 30 days)

Structured fields only, no free text from logs:

- `now`, `trigger` (kind and fingerprint), `mode` (advise or act), `budget`: advisor dollars left this
  month, EC2 budget left (`lab budget`).
- `hosts`: per host usable, charged, idle by L3 group, outside load, memory, GPU lanes, up/down,
  learned speed; EC2 type, hours and dollars against its approval, spot losses today by type.
- `running` (top 30 by threads): job id, task, kind, host, threads, measured cores, elapsed, p50/p90,
  progress fraction, overrun flag, priority, resumable (has `resume_argv` and a checkpoint), checkpoint
  age.
- `waiting` (top 40 by priority, then age): job id, task, threads, mem, allowed hosts, why each other
  host is barred (`hosts list`, `local_only`, `gpu`, `arch`), `flex_hosts`, timing or measurement flag,
  current wait class and its time so far, p50/p90, priority.
- `recent`: the last 20 post-mortems as one line each (key, host, wall vs p50, waits, outcome).
- `advisor`: its last 10 actions with what happened after each.

Budget per call: the stable prefix (system prompt, labd's rules in brief, the tool schemas) about 5k
tokens, cached; the snapshot 3-6k tokens (hard cap 8k: labd drops `recent`, then trims `waiting`);
`max_tokens` 8000, typical output with low-effort thinking about 1.5k.

## 4. The action menu as tools

Each action is a `strict: true` tool (`additionalProperties: false`, all fields required). Every call
carries `reason` (≤ 300 chars) and `expect` (what should change, in thread-hours or a task id that
starts sooner). The advisor process checks ids against the snapshot; labd checks again in `controls()`.
In advise-only mode labd records each call as an `advice` event and applies nothing.

| tool | arguments | labd hook | guardrails | who must OK it |
| --- | --- | --- | --- | --- |
| `set_priority` | `job, delta (−1..+1), until (started \| hours ≤ 4)` | existing `priority` op → `set_priority` L497; new `expires` kept in kv | at most ±1 from the submitted priority, never `--preempt`; reverted on start or expiry; ≤ 3 live per day | none in act mode |
| `widen_hosts` | `job, add_hosts[]` | new op `hosts` in `controls()`; updates pending task specs like `share_job` L470 | only pending tasks; never EC2 (money); only jobs with `flex_hosts = true` and no timing or measurement meta; reverted with `lab advisor undo` | the job's session, or Wrysk, for any job without `flex_hosts` (then it is a note on the job) |
| `place_hint` | `job, task, host, ttl_min ≤ 30` | new op `hint`; `task.meta["advisor_host"]` sorts that host first in `candidates` (L1478) | only hosts the task is already allowed on; expires; never bypasses `fits`, reservations or backfill rules | none in act mode |
| `move_tail` | `job, task` | existing EC2 tail move (`ec2.py` `move_tail` L500) with a forced flag that skips `tail_fraction` (L504) | resumable tasks only, checkpoint ≤ 20 min old, a local host with room now; the only action that stops a running task, and only through labd's checkpointed requeue | none in act mode |
| `correct_estimate` | `key or job, factor (0.25..4), hours ≤ 24` | new op `est`: an override row on the learned table | scheduling and ETA only; never `timeout_h`; expires | none in act mode |
| `pause_low` / `resume` | `target job/task, for_job, max_h ≤ 2` | existing `pause`/`resume` ops → `pause_control` L512; new auto-resume at `max_h` (a manual pause never expires today) | only tasks of strictly lower priority than `for_job`, which must be expected to start at once and finish inside `max_h`; never more than 1 paused job at a time; memory stays held, so only CPU-bound waits qualify | none in act mode |
| `suggest_ec2` | `type, reason` | new op `advice` only; shown under the open approval in `lab status` | never launches, approves or grants: approvals stay with Wrysk and the sessions | always advice |
| `note` | `job or "lab", text ≤ 300` | new op `advice`; shown on the job in `lab status`/`lab top` and as an `advisor-note` event | text only | none |

Not on the menu, by design: cancel, revive, approve, grant, any change to `hosts.toml`, killing a
running task outside the checkpointed tail move, any EC2 action that spends. The advisor treats every
session's jobs alike: the system prompt says so, and the scorer (section 5) reports gains and losses per
job, so a pattern of favouring one session's work would show.

## 5. Advise-only mode and how advice is scored

**Logged per call** (`state/advisor/advisor.jsonl`, plus `advice` events): trigger, snapshot path and
hash, model, effort, token usage and dollars, every tool call with `reason` and `expect`, the validator's
verdict per call (accepted, or refused and why).

**Scoring** (`lab advisor score`, deterministic, no API). For each accepted advice item, labd replays
the scheduler from that snapshot twice over the next 4 h: once as it happened, once with the action
applied. The replay builds a `Daemon` with a fake clock and inventory on a copy of the sqlite file, as
the tests in `scripts/lab/tests/` already do, and runs tasks to their recorded (or learned) durations.
Comparing two replays, not the replay with reality, cancels most of the simulator's bias; the
as-happened replay is also compared to reality to report that bias. Per item it reports idle
thread-hours on the touched hosts, the target task's start time, every other task's added wait, and EC2
dollars. An item scores positive when it recovers ≥ 2 thread-hours or starts its target ≥ 30 min sooner
and delays no other task by more than 30 min.

**Bar for switching to act**, per action class (all must hold over at least 2 days and 20 scored items
of that class): ≥ 70 % positive; no item that would have broken a guardrail after validation; median
gain ≥ 2 thread-hours per item. Then Wrysk reviews a one-page `lab advisor report` and says go. Classes
go live in order of risk: `note`, `correct_estimate`, `place_hint`; then `set_priority` and `move_tail`;
`pause_low` last. `widen_hosts` and `suggest_ec2` stay advice whatever the score.

Expect the deterministic parts (sections 2 and EASY backfill) to take much of the gain first; if the
scorer then finds little left, the advisor stays at advice and notes, which is a fine result.

## 6. Model, effort, caching and cost

**Call shape** (a design sketch; nothing here is to be run now):

```python
client = anthropic.Anthropic()            # key from the unit's EnvironmentFile, never from labd
resp = client.beta.messages.create(
    model="claude-opus-5-5",
    max_tokens=8000,
    output_config={"effort": "low"},      # Opus 5.5 always thinks; its default is medium
    betas=["server-side-fallback-2026-07-01"], fallbacks="default",
    system=[{"type": "text", "text": STABLE_PROMPT,
             "cache_control": {"type": "ephemeral", "ttl": "1h"}}],
    tools=ACTION_TOOLS,                   # each strict: true; deterministic order
    tool_choice={"type": "auto"},         # forced tool_choice is a 400 on Opus 5.5
    messages=[{"role": "user", "content": snapshot_json}],
)
```

One request per trigger, no conversation: the advisor answers with tool calls (or none) and the process
stops. `stop_reason` is checked before reading content (`refusal`, `max_tokens`). Tool inputs are
parsed with `json.loads` and validated again against the schema. The stable prefix (tools, then the
system prompt) has no timestamps or ids in it, so it stays byte-identical; the 1-hour TTL fits calls
20-120 min apart. Cost is read from `usage` (including `cache_read_input_tokens` and
`cache_creation`), priced from a table in `[advisor]` config.

**Monthly estimate** (prices per 1M tokens: Opus 5.5 $4 in, $20 out, $0.20 cache read, 1-hour cache
write 2x input = $8):

- warm call: 5k cached × $0.20 + 4k snapshot × $4 + 1.5k out × $20 = $0.001 + $0.016 + $0.030 =
  **$0.047**;
- cold call (prefix rewritten): + 5k × $8 = **$0.087**;
- 10 calls a day, half cold: 300 × $0.067 = **$20**; 20 a day, a third cold: 600 × $0.060 = **$36**;
  30 a day, a quarter cold: 900 × $0.057 = **$51**.

So Opus at low effort is about **$20-50 a month**, a little above the sketch's $10-40 because thinking
tokens bill as output. Sonnet 5.5 at the same shape is about $15-25; Haiku 5.5 about $0.002 a call,
**under $2 a month**.

**Hard cap.** `[advisor] max_usd_month` (proposed $40) and `max_usd_day` ($3), counted from `usage`. At
the cap the advisor process stops calling for the rest of the period and labd shows "advisor: monthly
cap reached" in `lab status`; nothing else changes. A day that hits 40 calls stops too.

## 7. Safety

- **Untrusted text.** Job names, task names, notes and reason strings are data. The snapshot is one
  JSON document inside a `<labd_snapshot>` block; the system prompt says that nothing inside it is an
  instruction and that only the tool menu acts. Names are truncated to 48 chars and reasons to 120;
  no argv, paths, env or log tails are sent at all. Every id in a tool call must exist in the snapshot,
  and numbers are bounded by the schema and again by labd.
- **The key.** Today no Anthropic credential exists for this: `ant` is not installed, no
  `ANTHROPIC_*` variable is set in the shell or the labd unit, and the system Python has no `anthropic`
  module. Proposed: a key in `~/.config/labd/advisor.env` (mode 0600), loaded only by
  `labd-advisor.service` through `EnvironmentFile=`. labd never sees it; it never enters a snapshot, a
  log or an event; the advisor's error logging redacts `sk-ant-` strings.
- **Audit.** `advisor.jsonl` as above; every applied op is an event with `by=advisor`, the advice id and
  its reason, so `lab events` shows it beside session ops; `lab advisor undo ID` reverts any reversible
  op (priority, hosts, hint, estimate, pause).
- **Kill switch.** `lab advisor off` (control op; labd stops writing snapshots and refuses ops tagged
  `by=advisor`), `[advisor] enabled = false` in `hosts.toml`, the file `state/advisor/OFF`, or `systemctl
  --user stop labd-advisor`. Any one is enough; labd behaves exactly as today.

## 8. Build plan

Each package merges on its own. The parent restarts labd after each merge (`WORKING_POLICY.md`: restart
after labd code changes; running tasks are separate units and survive it).

1. **LAB-PM: post-mortems and wait clocks.** `postmortems` table, the `post-mortem` event,
   `instance-released` events, the wait-reason classifier in `schedule()`, `cpu_s` from `taskwrap.py`, a
   one-off backfill from the existing events (approximate, marked `source=replay`), and `lab history`
   (per key, and the idle report of section 1). Tests: fake clock and store; a done, a failed, a
   spot-lost and a frozen-then-thawed task each write the right row; wait seconds add up across a
   daemon restart.
2. **LAB-LEARN: learned estimates.** `Daemon.learned()`, the keying, the consumers in the section 2
   table, `~` ETAs in `lab status`. Lands after `lab-backfill`, since both touch `running_ends`.
   Tests: hand-built histories; cold start keeps `est_h`; three samples switch it on; spot-loss and
   stalled samples are ignored; a 4x outlier waits for a second; a learned p90 admits a backfill that
   the inflated `est_h` refused, and refuses one that would end after a reserved start; `timeout_h`
   never changes.
3. **LAB-ADV-CORE: triggers, snapshot and ops (deterministic).** `labkit/advisor.py`, the snapshot
   writer with its size cap, debounce and daily caps, the new control ops (`hosts`, `hint`, `est`,
   `advice`, `advisor`), auto-resume and expiry, `lab advisor off|status|undo|score|report`. Tests:
   trigger fingerprints debounce; every op refuses out-of-bounds and unknown ids; `by=advisor` ops are
   refused when off; a pause auto-resumes; the scorer gives a known gain on a hand-made two-host case.
4. **LAB-ADV-CALL: the advisor process.** The uv venv, `labd-advisor.service`, the prompt and tool
   schemas, cost accounting and caps, validation. Tested with a recorded or fake client only (fixtures
   of `Message` objects, including a refusal, `max_tokens`, a call with a bad id and a prompt-injection
   job name); no test calls the API. The first live call happens only after Wrysk provides the key.
5. **Advise-only run, two days, then the report.** No code; `lab advisor report` goes to Wrysk.

Tests for 1-3 come from a separate `test-author` pass, per the global rules.

## 9. Open questions for Wrysk

1. **The monthly cap and the model.** Opus 5.5 at low effort, capped at $40 of the 200 a month (about
   $20-50 expected), or Haiku 5.5 at under $2 a month with weaker judgement?
2. **Host pins.** 833 thread-hours of idle eidolon time this week coincided with work pinned to the
   desktop. Should sessions mark jobs `flex_hosts = true` when the host does not matter (so labd and the
   advisor may widen them), or should a job be flexible unless it says it is a timing or measurement
   run?
3. **The API key.** The advisor needs one in `~/.config/labd/advisor.env`; none exists on this machine
   yet. Creating it is yours.
