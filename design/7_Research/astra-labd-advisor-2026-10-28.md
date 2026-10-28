---
design_status: exploration
last_reviewed: 2026-10-28
---

# labd advisor review

Proposal references below mean `design/labd-advisor-2026-10-28.md`; abbreviated Python
paths are under `scripts/lab/labkit/`. Findings concern the proposal, not an implemented advisor.

**1. High — `pause_low` bypasses the protections of automatic preemption.**
Evidence: proposal §4, lines 207–212, routes it through `pause_control`; that pauses a whole job's
pending work as well as running tasks (`scripts/lab/labkit/daemon.py:512–542`). Manual pause does
not enforce `preemptible = false`, build/quick exclusions, cumulative freeze limits or systemd
timeout exclusion; automatic preemption does (`preempt.py:206–228,383–423`). RuntimeMaxSec keeps
counting while paused, and the automatic thaw pass excludes paused tasks (`preempt.py:420–462`).
Two hours per action and one paused job at a time do not prevent repeated starvation. Also,
“never --preempt” does not make priority changes nonpreemptive: `set_priority` preserves an
already-enabled preempt flag (`daemon.py:497–510`).
Fix: omit automatic pause/resume initially. If later justified, use the existing preemption
victim selection, reservation checks and cumulative limits, with an owned lease tied to the
beneficiary's launch/completion. Never resume a human pause; define rollback if staging fails,
the beneficiary overruns, or the advisor stops. Bound cumulative delay per victim, not per call.

**2. High — strict tool schemas do not make the proposed control channel safe.**
Evidence: proposal lines 200–219 and 291–306 specify bounded arguments, snapshot membership and
`by=advisor`, but no durable single-use action identity, snapshot expiry rule, object generation
check or composition policy. Today's `controls()` dispatches powerful operations including
cancel, grant and approve (`daemon.py:431–468`). A JSON wrapper and truncated names do not prevent
prompt injection from selecting a harmful *valid* action. Recent advisor notes can recycle it.
Fix: give advisor replies a dedicated, mandatory envelope and explicit daemon-side allowlist;
never forward model JSON to generic control dispatch. Validate current eligibility, mode, action
class, snapshot age and task attempt again at application. Use opaque IDs and enumerated reasons;
omit job names and free-text notes where unnecessary. Allow one mutation per decision initially,
deduplicate it durably, and reject conflicting/compounding actions. Expiry/undo must compare the
owned version before changing anything, preserving intervening session edits. Record intent,
before/after state, applied/refused result, model/prompt/schema versions and eventual effect.
Stopping the sidecar alone does not revoke replies already in the spool (proposal line 306).
Define daemon-owned revocation and expiry cleanup, including in-flight responses and restarts.

**3. High — forcing the existing EC2 tail path can delay reservations without saving money.**
Evidence: `ec2.py:500–572` loops over all running EC2 tasks, checks `fits`, then stops/requeues
and directly launches locally. It has no reservation check equivalent to `schedule()`; the latter
runs before `ec2.tick()` (`daemon.py:2261–2262`). Thus “room now” does not protect a queued large
job's reserved start. The proposed `(job, task)` tool also does not match the existing pool-wide
`move_tail(pending)` interface. Existing code estimates *marginal instance drain* savings
(`ec2.py:556–572,583–597`): moving a noncritical tail can save zero billed instance time.
Fix: make tail planning deterministic and task-specific, with reservation-safe destination
admission, a capacity claim across fetch/staging, verified complete checkpoints and ready native
artifacts before stopping. Compare remaining drain time, destination speed, transfer/replay cost
and displaced local work; require a positive conservative benefit and a migration cooldown.
Keep forced moves advice-only until those conditions are implemented. Distinguish “no new spending
authorization” from “cannot increase spend”: hints/estimates can extend an already-approved EC2 run.
Retain the existing approval and transfer-inclusive dollar checks (`budget.py:164–195;
ec2.py:634–640`). A recent checkpoint timestamp alone is not proof of a usable checkpoint.

**4. High — the API hard cap is checked too late.**
Evidence: proposal lines 285–287 stop after recorded usage reaches the limit. At its stated maxima,
a cold Opus request can cost 5,000×$8/M + 8,000×$4/M + 8,000×$20/M = **$0.232**, including thinking.
Forty such requests cost $9.28, well above the $3 daily cap. A lost response may have incurred cost
without yielding usage. The sketch leaves SDK retries implicit; the official SDK defaults to two
retries and a ten-minute timeout ([Python SDK](https://platform.claude.com/docs/en/cli-sdks-libraries/sdks/python)).
Fix: atomically reserve worst-case request cost against both durable period budgets *before*
dispatch, reconcile returned usage, and retain uncertain charges until resolved. Permit one
in-flight request, explicitly bound timeout/retries, count attempts, and bound/price fallback models.
Reject unpriced models. On API failure use bounded backoff and discard expired snapshots rather
than catch up on old decisions. The separate process is a good failure boundary; daemon scheduling,
lease expiry and undo must remain independent of it. Token caps must include tools/system overhead.

**5. High — the learned estimate is not yet a safe admission bound.**
Evidence: proposal lines 113–145 strip commits and configuration paths, fall back to name stems or
kind, enable learning after three samples, suppress lone 4× outliers, and use p90 for preemption
and backfill. That conflates cold/warm builds, changed implementations/configurations and host
performance. Three samples' nearest-rank p90 is their maximum: even under ideal independent,
identically distributed continuous observations, the next sample exceeds it with probability 25%.
Ignoring the first real slowdown further understates risk. An advisor factor as small as 0.25
would feed these same safety-sensitive consumers (proposal line 211).
Fix: separate descriptive ETA from conservative admission estimates. Use explicit workload
features, host/architecture, cache state and configuration identity, retaining commit provenance
and resetting confidence on regime changes. Keep broad kind-only fallback informational for
heterogeneous commands; do not invent a safe release time for unknown work. Track overruns and
censored runs as warning evidence even when excluded from duration fitting. Advisor corrections
should initially affect ETA/notes only, never preemption eligibility or backfill guarantees.
Preserve the existing derived idle-overcommit timeout contract too (`daemon.py:1550–1562`).

**6. High — the replay score cannot justify switching actions on as specified.**
Evidence: proposal lines 177–195 retain only 30 running/40 waiting tasks, trimming further for
tokens; lines 227–241 promise full four-hour counterfactual replays from “that snapshot” and a
SQLite copy. Neither contains historical external load, all scheduler in-memory state, future
arrivals, transfer timings or alternative-host durations. Pausing/moving work changes those
durations, so subtracting two simulations does not cancel their action-dependent bias. Using the
same learned estimate to propose and score its own correction is circular. Four hours hides harm
to the example 14-hour reservation. A fake clock alone does not disable Daemon's real transports.
Fix: keep the small API payload separate from an immutable evaluation record containing the full
relevant state; use an explicitly inert planner with mocked execution. First compare immediate
admission decisions against backfill plus learned estimates; only add a wider replay if needed.
For longer forecasts vary runtime/load assumptions, report prediction error against observations,
and include work still waiting at the horizon. Score complete action bundles without double-counting
overlapping gains; count rejects, no-ops and failed requests as well as accepted suggestions.
Require positive *net* benefit, explicit per-job harm limits and no starvation/guardrail breach.
Twenty correlated items and a 70% positive rate can still hide severe losses in the other 30%.
Two days is an observation interval, not proof; retain the proposal's explicit owner go-ahead.
Use action-specific metrics: a note cannot meet “median gain ≥2 thread-hours,” while a move chiefly
targets dollars and completion time. Resolve `widen_hosts`: §4 allows acting; §5 says always advice.

**7. Medium — the idle totals reproduce, but the causal example and recoverable-loss framing need correction.**
Evidence: I read SQLite through `mode=ro` with `query_only`, and integrated event transitions over
2026-10-21 05:08 through 2026-10-28 05:08 America/Los_Angeles. For each interval I summed current
spec threads of active, nonquick attempts, excluding freeze/pause spans, closed attempts at terminal
or requeue events, and integrated `max(0, capacity − charges)`; no release events were available.

| Host | Capacity | Clipped charged thread-hours | Idle thread-hours | Proposal idle |
| --- | ---: | ---: | ---: | ---: |
| desktop | 28×168 = 4,704 | 3,917.83 | **786.17** | 785 |
| eidolon | 24×168 = 4,032 | 1,643.45 | **2,388.55** | 2,389 |

These support the approximate totals, not recoverability. Clipping matters: desktop raw charges
were 4,548.15, including 630.31 above the nominal pool; build overcommit is real
(`hosts.py:124–146`). This is allocation accounting, not measured CPU utilization. Current specs,
remote completion/fetch lag (`daemon.py:880–906`), missing release history, host availability,
external load, memory and L3 constraints limit historical reconstruction. Preserve those caveats.
The 19.44-hour wait is real: events seq 29568 (10-27 09:19:26 planned) and 32979
(10-28 04:45:58 started). But glowcap-3-slow's relevant batch **started at 20:22:30** (seq 32030),
after the claimed 17:44–20:20 idle interval (proposal lines 59–66); it cannot explain that interval.
The earlier same-name attempt failed at 04:46:47 (seq 28519). Also the seventh spot loss was
05:09:24 (seq 33106), outside the stated 05:08 cutoff, and the first two launches used
c6g.12xlarge before c7g.16xlarge: “every relaunch reused the same type” is too broad.
Fix: correct the chronology and separate the spot-loss window. Publish clipped-pool methodology
and wait-class coverage. The proposal's own packable total is only **267 thread-hours**
(66+164+37), before deterministic fixes and feasibility checks. Its 833 pinned-work hours are
opportunity estimates requiring permission/portability, not additional proven scheduler waste.
Do not treat 107 idle EC2 thread-hours × $0.75/64 ≈ $1.254 as cash recoverable without earlier
instance termination; EC2 charges for the instance, not each occupied vCPU.

**8. Medium — post-mortems need stable attempt identity and complete terminal coverage.**
Evidence: proposal lines 87–103 attach recording to `task_ended`/`task_lost`, but cancellation and
stop paths use `stop_task` directly (`daemon.py:610–633`). Moreover `task_lost` decrements the
retry counter on tail moves and spot loss (`daemon.py:928–956`): it is not a unique attempt ID.
Successful resumed attempts represent remaining work, not necessarily full task duration.
Fix: assign a monotonic execution ID independent of retry allowance; record every terminal path
exactly once, including stops, cancellation and failed fetch/requeue. Store start/end progress and
execution timestamps separately from fetch completion and event emission. Keep human and automatic
pause spans distinct, avoid double-subtracting overlapping spans, and keep inferred historical rows
out of trusted admission training. These are prerequisites for learning, not advisor extras.

**9. Medium — cost arithmetic is mostly right; caching and model comparisons are optimistic.**
Evidence: using the brief's rates and the proposal's token shape, warm Opus is **$0.047**, cold is
**$0.086**, not $0.087 (a cache write replaces the $0.001 read charge). The stated mixtures yield
**$19.95 / $36.00 / $51.075** monthly at 10/20/30 calls daily over 30 days. A $40 cap therefore
intentionally stops some plausible workloads. These are expectations, not bounds on thinking.
A one-hour cache is appropriate when reuse occurs inside an hour; 120-minute heartbeat gaps do
not guarantee a hit ([prompt caching](https://platform.claude.com/docs/en/build-with-claude/prompt-caching)).
Twelve daily all-cold heartbeats cost $30.96/month versus $23.76 uncached at the assumed output size.
Without caching, 9k input + 1.5k output costs Sonnet **$0.033**, Haiku **$0.00165** per call:
300/600/900 calls cost Sonnet $9.90/$19.80/$29.70 and Haiku $0.495/$0.99/$1.485.
Fix: choose caching from observed reuse, count thinking and every billed token category, and compare
models on identical decision cases. “Under $2” describes typical Haiku volume, not its maximum.
Start with the cheapest model that clears the same validation/evaluation bar; no evidence here
establishes that Opus's judgement pays for its premium. No API calls were made for this review.

**10. Medium — the useful LLM role is narrower than the build plan.**
Evidence: `main` is 81d9a7f6; reviewed `main...lab-backfill` at 95ec52a6. Its
`still_fits_at`/`placements` change admits work that can coexist with reserved work, including
alternate L3 placement; it retains the overdue slide and does not solve unknown end times.
Merge it before measuring residual opportunity. Runtime estimation, flexible-host admission,
tail break-even arithmetic and interruption-rate summaries are deterministic problems.
`ec2.py:317–361` already ranks instance options by estimated cost, then time within tolerance.
Fix: build history/estimates and explicit host-flexibility metadata first, then measure residual
wait classes. A useful advisor can flag contradictory submitter intent, explain why a pin deserves
owner review, or summarize a burst of interruptions and competing recovery options for approval.
Those are semantic decisions; the current IDs/numbers-only snapshot cannot establish whether a
timing run may move or whose deadline matters. Use trusted explicit purpose/urgency metadata where
needed. Once flexibility or urgency is declared, apply rules. Never infer authorization from names.
Replace unconditional two-hour heartbeats with material-change triggers plus a bounded revisit;
the idle fingerprint currently ignores capacity/progress changes and is “never re-sent unchanged.”
Defer the full replay engine, eight-tool executor, broad override mechanism and undo surface until
the narrow trial demonstrates enough benefit to warrant them.

**Verdict: a smaller alternative.** Build and merge EASY backfill, reliable attempt/wait history,
conservative learned estimates and deterministic tail/host-policy improvements first. Keep the
separate Claude sidecar and event-triggered fixed menu, initially limited to notes and suggestions;
trial reservation-respecting placement hints only if residual losses justify acting. Use the
two-day advise-only period to collect evidence, not as an automatic promotion deadline. Require
the safety and cost fixes above before any mutation. This preserves the accepted direction while
avoiding an expensive second scheduler whose incremental benefit is currently unproven.
