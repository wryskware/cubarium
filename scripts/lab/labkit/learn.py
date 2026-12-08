"""Learned run times: a descriptive `eta` and a conservative admission `bound`, from executions.

Wrysk (2026-10-28) asked labd to stop "leaving compute on the table" using "estimates given as
well as learned history of how jobs run", then chose the review's smaller plan B. The review's
finding 5 (design/7_Research/astra-labd-advisor-2026-10-28.md) binds: a three-sample p90 with
outliers suppressed is not a safe admission bound. So there are two numbers, never one:

- `eta`: a typical duration, to forecast and display (`lab status`, `lab top`) and to predict a
  running task's end for reservations (an earlier predicted end is the safe side there).
  It may use replay rows; it falls back from key on the host, to key on any host, to job/task
  name stem; a lone sample beyond `learn_outlier_factor` of the median is left out until a
  second agrees. A kind-level number is only a hint (`?`), never used for an end or admission.
- `bound`: a conservative upper bound, used only where an underestimate harms someone (backfill
  admission, the idle-overcommit `max_h`, preemption's `preempt_max_est_h`). It is None until
  earned: live rows only, the most specific key on the same host, never for build, cargo-test or
  prebuild work (their length hinges on cache state the record lacks), at least
  `learn_bound_min_samples` clean samples, set at their maximum times `learn_bound_margin`. A new
  clean sample above it, or a censored run (spot loss, host reboot, tail move, lost, limit, cancelled,
  stopped early, timeout) whose active time exceeds it, raises it at once to that time times
  the margin and resets confidence: it comes down only once that many new clean samples exist,
  to their maximum times the margin. High samples are never suppressed for the bound.

Keys (design/labd-advisor-2026-10-28.md §2): the workload features `history.workload` records
(program, numeric arguments without seeds, config basename + content hash, set= overrides,
world size) plus kind and threads, and the host. A commit is provenance only; the overrun reset
is the regime-change guard. A bare program (no arguments, no config) cannot tell one script from
another, so its key adds the job-name stem.

Simulations that report minutes are modelled as speed: hours per sim minute per key without
its length arguments (`LENGTH_ARGS`), host and threads, so a different `hours` or a resumed
attempt predicts from its remaining minutes. Speed samples come from live rows (replay rows
have no progress). Their bound scales a sample's hours up for a longer run, never down for a
shorter one (see Bound), so a fixed start-up cost stays inside it.

Host speed is shown (`lab history --learned`), never acted on: per key with samples on two
hosts, the reference host's median over this host's.

Nothing here writes: the daemon, `lab status`, `lab top` and `lab history --learned` each build
a Model from the executions table (`Learner` rebuilds it when executions close).
"""

from collections import defaultdict
from dataclasses import dataclass, field
import json
import math
from pathlib import Path
import re
import statistics

from .census_resume import latest_checkpoint
from .core import asked_threads
from .history import number, status_minute, stem, workload

# Config values ([lab] in hosts.toml), with these defaults; nothing else in labd repeats them.
DEFAULTS = dict(
    learn_eta_min_samples=3,       # samples before a level's eta is used
    learn_eta_window=20,           # newest samples per level for the eta
    learn_outlier_factor=4.0,      # a lone sample this far from the median leaves the eta
    learn_high_quantile=0.9,       # "overrun" past this quantile when there is no bound
    learn_bound_min_samples=5,     # clean live samples on one key and host before a bound
    learn_bound_margin=1.25,       # bound = max(samples) * margin; a raise = observed * margin
    learn_window_days=90,          # executions older than this are not read
    # Learned thread bookings (LAB-IDLE, `booked_threads`): a task is booked at the threads it was
    # measured to use (cpu_s / active wall time of clean live runs, its key on any host) once it has
    # learn_threads_min_samples of them, at the newest learn_threads_window's maximum times
    # learn_threads_margin, rounded up; only when that is at most learn_threads_fraction of its ask.
    learn_threads_min_samples=3,
    learn_threads_window=10,
    learn_threads_margin=1.25,
    learn_threads_fraction=0.75,
)
NO_BOUND_KINDS = ("build", "cargo-test")
NO_BOUND_PROGRAMS = ("cargo", "snaprun.py")   # build work under another kind's name
SEED_ARGS = ("seed", "seeds", "seed_list")
LENGTH_ARGS = ("_pos", "hours", "minutes", "sim_minutes", "total_minutes")
CENSORED = ("spot-loss", "host-reboot", "tail-move", "lost", "limit", "cancelled", "stopped-early")
TIMEOUT = re.compile(r"\btime(d)?[ -]?out\b|\btimeout_h\b", re.I)
USABLE = ("key@host", "key", "stem")   # eta levels used for ends; "kind" is a hint only


def cfg_of(get=None):
    """{name: value} for the learn_* settings from an Inventory.get-like getter."""
    get = get or (lambda key, default: default)
    out = {}
    for key, default in DEFAULTS.items():
        value = number(get(key, default))
        out[key] = value if value is not None else default
    return out


# ---------------------------------------------------------------------- keys

@dataclass(frozen=True)
class Keys:
    kind: str
    full: tuple     # workload + kind + threads (+ job stem for a bare program)
    speed: tuple    # full without the length arguments
    stem: tuple     # kind, job-name stem, task-name stem
    program: str | None


def keys_of(kind, program, args, config, config_sha, overrides_sha, world, threads, job_name, task_name):
    try:
        parsed = json.loads(args) if isinstance(args, str) else dict(args or {})
    except ValueError:
        parsed = {}
    parsed = {k: v for k, v in parsed.items() if k not in SEED_ARGS}
    bare = not parsed and not config and not overrides_sha and world is None
    extra = (stem(job_name),) if bare else ()
    threads = int(threads) if threads else None
    ident = (config, config_sha, overrides_sha, number(world), threads)
    full = (kind, program, json.dumps(parsed, sort_keys=True), *ident, *extra)
    speed = (kind, program, json.dumps({k: v for k, v in parsed.items() if k not in LENGTH_ARGS}, sort_keys=True),
             *ident, *extra)
    return Keys(kind or "-", full, speed, (kind or "-", stem(job_name), stem(task_name)), program)


def row_keys(row):
    return keys_of(row["kind"], row["program"], row["args"], row["config"], row["config_sha"], row["overrides_sha"],
                   row["world_size"], row["threads"], row["job_name"], row["task"])


def task_keys(task, job_spec, job_name, job_kind, cwd=None):
    w = workload(task, job_spec or {}, cwd)
    kind = task.meta.get("kind") or job_kind
    return keys_of(kind, w["program"], w["args"], w["config"], w["config_sha"], w["overrides_sha"], w["world_size"],
                   asked_threads(task), job_name, task.name)


def boundable(keys, task=None):
    """(True, None) or (False, why): kinds whose length hinges on cache state get no bound."""
    if keys.kind in NO_BOUND_KINDS:
        return False, f"no bound for {keys.kind} (cache state unrecorded)"
    if keys.program in NO_BOUND_PROGRAMS:
        return False, f"no bound for {keys.program} (cache state unrecorded)"
    if task is not None and (task.meta.get("prebuild_for") or task.meta.get("slot")):
        return False, "no bound for prebuild or build-slot work (cache state unrecorded)"
    return True, None


def label(keys):
    kind, program, args, config, sha, overrides, world, threads, *extra = keys.full
    parts = [kind, program or "?"]
    try:
        parsed = json.loads(args)
    except ValueError:
        parsed = {}
    if parsed:
        parts.append(" ".join(f"{k}={v:g}" if isinstance(v, (int, float)) else f"{k}={v}" for k, v in parsed.items()))
    if config:
        parts.append(f"config={config}@{(sha or '?')[:8]}")
    if overrides:
        parts.append(f"set@{overrides[:8]}")
    if world is not None:
        parts.append(f"world={world:g}")
    parts.append(f"t{threads}")
    parts += [f"job={e}" for e in extra]
    return " ".join(str(p) for p in parts)


# ---------------------------------------------------------------------- samples

@dataclass
class Sample:
    t: float                 # when it was learned (host end, else recorded)
    source: str
    host: str | None
    hours: float             # active hours (frozen and paused excluded)
    minutes: float | None    # sim minutes this execution advanced
    planned: float | None    # sim minutes it was to run (progress_total)
    est_h: float | None
    outcome: str
    clean: bool
    censored: bool


def active_hours(row):
    end = row["ended"] if row["ended"] is not None else row["recorded"]
    if end is None or row["started"] is None:
        return None
    return max(0.0, end - row["started"] - (row["frozen_s"] or 0) - (row["paused_s"] or 0)) / 3600


def sample_of(row):
    hours = active_hours(row)
    outcome = row["outcome"]
    if hours is None or outcome is None:
        return None
    clean = outcome == "done" and row["rc"] == 0   # an unknown rc is not clean evidence
    censored = outcome in CENSORED or (outcome == "failed" and bool(TIMEOUT.search(row["reason"] or "")))
    minutes = None
    if row["progress_start"] is not None and row["progress_end"] is not None:
        minutes = row["progress_end"] - row["progress_start"]
    return Sample(t=row["ended"] if row["ended"] is not None else row["recorded"], source=row["source"],
                  host=row["host"], hours=hours, minutes=minutes, planned=row["progress_total"],
                  est_h=row["est_h"], outcome=outcome, clean=clean, censored=censored)


def threads_of(row, sample):
    """Mean busy threads of one execution: its CPU seconds (taskwrap: the child and every descendant
    it reaped) over its active wall seconds; None without both."""
    cpu = number(row["cpu_s"]) if "cpu_s" in row.keys() else None
    if cpu is None or cpu < 0 or not sample.hours or sample.hours <= 0:
        return None
    return cpu / (sample.hours * 3600)


def booked_threads(model, keys, asked, instances=1, task=None):
    """(threads to book, note) for work with these keys that asks for `asked` threads: its measured use
    (Model.threads_used) times learn_threads_margin, rounded up to whole threads and to a multiple of
    `instances`, once there are learn_threads_min_samples clean live runs, and only when that is at
    most learn_threads_fraction of the ask ("far fewer"). Work whose length and CPU use hinge on cache
    state (`boundable`: builds, cargo tests, prebuilds) keeps its ask. (asked, None) otherwise."""
    cfg = model.cfg
    if not boundable(keys, task)[0]:
        return asked, None
    samples = model.threads_used.get(keys.full, ())[-int(cfg["learn_threads_window"]):]
    if len(samples) < int(cfg["learn_threads_min_samples"]) or asked <= 1:
        return asked, None
    peak = max(samples)
    want = max(1, math.ceil(peak * cfg["learn_threads_margin"] - 1e-9))
    step = max(1, int(instances or 1))
    want = -(-want // step) * step
    if want >= asked or want > asked * cfg["learn_threads_fraction"]:
        return asked, None
    return want, (f"booked {want:g} of {asked:g} threads: measured at most {peak:.1f} busy over its last "
                  f"{len(samples)} runs, x{cfg['learn_threads_margin']:g} margin")


def nearest_rank(values, q):
    ordered = sorted(values)
    return ordered[max(0, min(len(ordered) - 1, math.ceil(q * len(ordered)) - 1))]


def typical(values, cfg):
    """(median, high quantile, kept) of the newest window, a lone far outlier left out."""
    values = list(values)[-int(cfg["learn_eta_window"]):]
    middle = statistics.median(values)
    factor = cfg["learn_outlier_factor"]
    high = [i for i, v in enumerate(values) if v > middle * factor]
    low = [i for i, v in enumerate(values) if v < middle / factor]
    drop = set(high if len(high) == 1 else []) | set(low if len(low) == 1 else [])
    kept = [v for i, v in enumerate(values) if i not in drop] or values
    return statistics.median(kept), nearest_rank(kept, cfg["learn_high_quantile"]), len(kept)


# ---------------------------------------------------------------------- bound state

@dataclass
class Bound:
    """One key on one host, fed live rows in end order.

    The bound is held as witnesses (hours, sim minutes or None). Duration model: the value is
    margin x the longest witness. Speed model: for a run of m minutes, margin x the largest
    hours_w x max(1, m / minutes_w): a witness is scaled up for a longer run but never down for
    a shorter one, so a fixed start-up cost (loading a save) stays covered. Without witnesses
    the bound is None. A clean sample or censored run above the value raises it at once (the
    witnesses gain it) and resets confidence: once `need` new clean samples exist they (with
    censored runs seen since) become the witnesses, which may bring it down."""
    margin: float = 1.25
    need: int = 5
    active: list | None = None                  # the witnesses in force
    since: list = field(default_factory=list)   # clean (hours, minutes) since the last raise
    censored: list = field(default_factory=list)
    raises: int = 0
    last_raise: str | None = None
    clean: int = 0

    def value(self, minutes=None):
        if not self.active:
            return None
        return self.margin * max(h * (max(1.0, minutes / m) if minutes is not None and m else 1.0)
                                 for h, m in self.active)

    def feed(self, hours, minutes, clean, why):
        if hours is None:
            return
        if clean:
            self.clean += 1
        current = self.value(minutes)
        if current is not None and hours > current:
            self.active = self.active + [(hours, minutes)]
            self.since, self.censored = [], []
            self.raises += 1
            self.last_raise = why
            return
        if not clean:
            self.censored.append((hours, minutes))
            return
        self.since.append((hours, minutes))
        if len(self.since) >= self.need:
            self.active = self.since + self.censored

    def why_none(self):
        return f"{len(self.since)}/{self.need} clean live samples on this host"


# ---------------------------------------------------------------------- the model

@dataclass
class Estimate:
    eta_h: float | None = None      # hours still to run from `now` (running) or the whole run (pending)
    high_h: float | None = None
    level: str | None = None        # key@host, key, stem, kind (hint) or None
    model: str = "duration"         # or "speed"
    n: int = 0                      # samples behind the eta
    bound_h: float | None = None
    bound_why: str | None = None
    remaining_min: float | None = None
    from_now: bool = False          # eta measured from now (sim progress), not from the start
    overrun_h: float | None = None  # active hours from the start past which a run is an overrun:
                                    # the bound, else the high quantile (eta levels key/stem only)

    @property
    def usable(self):
        return self.level in USABLE and self.eta_h is not None

    def mark(self):
        return "~" if self.usable else "?" if self.level == "kind" else ""


class Model:
    """Samples by key, fed rows in end order (`add`). Pure: no store, no clock."""

    def __init__(self, cfg=None):
        self.cfg = cfg or cfg_of()
        self.full_host = defaultdict(list)    # (full, host) -> clean Samples
        self.full = defaultdict(list)         # full -> clean Samples
        self.stems = defaultdict(list)
        self.kinds = defaultdict(list)
        self.speed_host = defaultdict(list)   # (speed, host) -> hours per minute (live, clean)
        self.speed = defaultdict(list)
        self.early = defaultdict(list)        # full -> stopped-early Samples (learned apart)
        self.bounds = {}                      # ("dur", full, host) / ("speed", speed, host) -> Bound
        self.counts = defaultdict(lambda: [0, 0])   # (full, host) -> [live, replay] closed rows
        self.keys = {}                        # full -> Keys (for reports)
        self.threads_used = defaultdict(list)   # full -> mean busy threads of clean live runs (cpu_s / wall)
        self.rows = 0

    @staticmethod
    def per_minute(sample):
        if sample.minutes is not None and sample.minutes > 0:
            return sample.hours / sample.minutes
        return None

    def add(self, row, keys=None):
        sample = sample_of(row)
        if sample is None:
            return
        keys = keys or row_keys(row)
        self.rows += 1
        self.keys.setdefault(keys.full, keys)
        host = sample.host
        self.counts[(keys.full, host)][0 if sample.source == "live" else 1] += 1
        if sample.outcome == "stopped-early":
            self.early[keys.full].append(sample)
        if sample.clean:
            for bucket in (self.full_host[(keys.full, host)], self.full[keys.full], self.stems[keys.stem],
                           self.kinds[keys.kind]):
                bucket.append(sample)
            unit = self.per_minute(sample)
            if unit is not None and sample.source == "live":
                self.speed_host[(keys.speed, host)].append(unit)
                self.speed[keys.speed].append(unit)
            used = threads_of(row, sample)
            if used is not None and sample.source == "live":
                self.threads_used[keys.full].append(used)
        if sample.source != "live" or not (sample.clean or sample.censored) or not boundable(keys)[0]:
            return
        why = f"{sample.outcome} {sample.hours:.2f} h"
        self.bound(("dur", keys.full, host)).feed(sample.hours, None, sample.clean, why)
        # Speed: a clean run's witness is the minutes it advanced; a censored one's the minutes it
        # was to run, so it raises the bound only when it outlasted that run's bound.
        minutes = (sample.minutes if sample.minutes and sample.minutes > 0 else None) if sample.clean else sample.planned
        if minutes:
            self.bound(("speed", keys.speed, host)).feed(sample.hours, minutes, sample.clean, why)

    def bound(self, key):
        found = self.bounds.get(key)
        if found is None:
            found = self.bounds[key] = Bound(margin=self.cfg["learn_bound_margin"],
                                             need=int(self.cfg["learn_bound_min_samples"]))
        return found

    def estimate(self, keys, host, remaining_min=None, est_h=None, task=None, from_now=False, bound_min=None):
        """The eta and bound for work with these keys on `host`. `remaining_min`: sim minutes
        left (a simulation's plan), measured from now when `from_now`; `bound_min`: the minutes
        the bound covers (the execution's from its start; default `remaining_min`)."""
        bound_min = remaining_min if bound_min is None and not from_now else bound_min
        cfg = self.cfg
        need = int(cfg["learn_eta_min_samples"])
        out = Estimate(remaining_min=remaining_min)
        if remaining_min is not None:
            for level, units in (("key@host", self.speed_host.get((keys.speed, host), ())),
                                 ("key", self.speed.get(keys.speed, ()))):
                if len(units) >= need:
                    middle, high, n = typical(units, cfg)
                    out.eta_h, out.high_h, out.level, out.model, out.n = (
                        remaining_min * middle, remaining_min * high, level, "speed", n)
                    out.from_now = from_now
                    break
        high_unit = None
        if out.model == "speed":
            high_unit = out.high_h / remaining_min if remaining_min else None
        if out.level is None:
            for level, samples in (("key@host", self.full_host.get((keys.full, host), ())),
                                   ("key", self.full.get(keys.full, ())),
                                   ("stem", self.stems.get(keys.stem, ()))):
                if len(samples) >= need:
                    out.eta_h, out.high_h, out.n = typical([s.hours for s in samples], cfg)
                    out.level = level
                    break
        if out.level is None:
            samples = self.kinds.get(keys.kind, ())
            ratios = [s.hours / s.est_h for s in samples if s.est_h]
            if est_h and len(ratios) >= need:
                middle, high, out.n = typical(ratios, cfg)
                out.eta_h, out.high_h, out.level = est_h * middle, est_h * high, "kind"
            elif not est_h and len(samples) >= need:
                out.eta_h, out.high_h, out.n = typical([s.hours for s in samples], cfg)
                out.level = "kind"
        if out.usable:
            if out.model == "duration":
                out.overrun_h = out.high_h
            elif high_unit is not None and bound_min is not None:
                out.overrun_h = bound_min * high_unit
        ok, why = boundable(keys, task)
        if not ok:
            out.bound_why = why
            return out
        state = self.bounds.get(("speed", keys.speed, host)) if bound_min is not None else None
        if state is not None and state.value(bound_min) is not None:
            out.bound_h = state.value(bound_min)
        else:
            state = self.bounds.get(("dur", keys.full, host))
            if state is not None and state.value() is not None:
                out.bound_h = state.value()
            else:
                out.bound_why = (state or Bound(need=int(cfg["learn_bound_min_samples"]))).why_none()
        if out.bound_h is not None:
            out.overrun_h = out.bound_h
        return out

    def host_speeds(self):
        """{host: (speed vs the reference host, keys compared)}; the reference host is the one
        with the most clean samples. Shown only; placement does not read it."""
        per_host = defaultdict(int)
        for (full, host), samples in self.full_host.items():
            per_host[host] += len(samples)
        if not per_host:
            return None, {}
        reference = max(per_host, key=per_host.get)
        ratios = defaultdict(list)
        for (full, host), samples in self.full_host.items():
            if host == reference or len(samples) < 2:
                continue
            base = self.full_host.get((full, reference), ())
            if len(base) < 2:
                continue
            ratios[host].append(statistics.median(s.hours for s in base) / statistics.median(s.hours for s in samples))
        speeds = {reference: (1.0, None)}
        for host, values in ratios.items():
            speeds[host] = (math.exp(statistics.median(math.log(v) for v in values if v > 0)), len(values))
        return reference, speeds


def build(rows, cfg=None):
    model = Model(cfg)
    ended = [r for r in rows if r["outcome"] is not None]
    for row in sorted(ended, key=lambda r: (r["ended"] if r["ended"] is not None else r["recorded"] or 0)):
        model.add(row)
    return model


# ---------------------------------------------------------------------- simulation plans

def sim_plan(out, task, running=False):
    """(minutes done, target minutes) of a simulation task, summed over a batch's worlds, or
    None when it is not one or a piece is unknown. Done is the status minute when `running` and
    a status exists, else the newest checkpoint (where a start resumes), else the start minute."""
    out = Path(out)
    try:
        if task.meta.get("batch"):
            manifest = json.loads((out / "batch/batch.json").read_text())
            pieces = [(out / "batch" / r["arm"] / f"s{r['seed']}",
                       float(manifest.get("load_minutes", {}).get(str(r["seed"]), 0)),
                       float(manifest["args"]["hours"]) * 60) for r in manifest["runs"]]
        elif "total_minutes" in task.meta:
            pieces = [(out, number(task.meta.get("start_minute")) or 0.0, number(task.meta.get("total_minutes")))]
        else:
            return None
    except (OSError, ValueError, KeyError, TypeError):
        return None
    done = target = 0.0
    for child, first, work in pieces:
        if first is None or work is None or work <= 0:
            return None
        run = child / "run"
        if (run / "DONE").exists():
            value = first + work
        else:
            value = status_minute(run) if running and (run / "status").exists() else None
            if value is None:
                checkpoint, _ = latest_checkpoint(run)
                value = number(checkpoint) if checkpoint is not None else first
        done += max(first, min(value, first + work))
        target += first + work
    return done, target


# ---------------------------------------------------------------------- a cached learner

class Learner:
    """A Model over a store's executions, rebuilt when an execution closes (one COUNT/MAX query
    per refresh). Task keys are cached per task spec, since a config hash reads its file."""

    def __init__(self, store, get=None, clock=None):
        self.store = store
        self.get = get
        self.clock = clock
        self.version = None
        self.model = Model(cfg_of(get))
        self.task_keys = {}

    def refresh(self):
        try:
            row = self.store.one("SELECT COUNT(*) AS n, MAX(recorded) AS r, MAX(id) AS i FROM executions "
                                 "WHERE outcome IS NOT NULL")
        except Exception:   # noqa: BLE001 - a store from before LAB-HISTORY has no table
            return self.model
        cfg = cfg_of(self.get)
        version = (row["n"], row["r"], row["i"], tuple(sorted(cfg.items())))
        if version != self.version:
            since = None
            if self.clock is not None:
                since = self.clock() - cfg["learn_window_days"] * 86400
            rows = self.store.q("SELECT * FROM executions WHERE outcome IS NOT NULL"
                                + (" AND COALESCE(ended, recorded) >= ?" if since is not None else ""),
                                *((since,) if since is not None else ()))
            self.model = build(rows, cfg)
            self.version = version
        return self.model

    def keys(self, task, job_spec, job_name, job_kind, cwd=None):
        cache = (job_name, task.name, asked_threads(task), tuple(task.argv), tuple(task.inputs or ()),
                 task.meta.get("kind"), json.dumps(job_spec or {}, sort_keys=True, default=str)[:4000])
        found = self.task_keys.get(cache)
        if found is None:
            if len(self.task_keys) > 5000:
                self.task_keys.clear()
            found = self.task_keys[cache] = task_keys(task, job_spec, job_name, job_kind, cwd)
        return found

    def estimate(self, task, host, job_spec, job_name, job_kind, out, running=None):
        """The Estimate for `task` on host `host` (a name). `out`: the task's output dir (for a
        simulation's minutes). `running`: the open execution row of a running task (or True
        without one): a simulation's eta is then measured from now, its bound from the
        execution's start minute."""
        model = self.model if self.version is not None else self.refresh()
        keys = self.keys(task, job_spec, job_name, job_kind)
        plan = sim_plan(out, task, bool(running)) if out is not None else None
        remaining = max(0.0, plan[1] - plan[0]) if plan else None
        bound_min = None
        if plan and running is not None and running is not True and running["progress_start"] is not None:
            bound_min = max(0.0, plan[1] - running["progress_start"])
        return model.estimate(keys, host, remaining, task.est_h, task, from_now=bool(running and plan),
                              bound_min=bound_min)


def task_out(task, job_out):
    return Path(task.outputs) if task.outputs else Path(job_out or ".") / task.name


def for_task_row(learner, store, row, task, jobs=None):
    """The Estimate for a task row (pending, or running on its host) from a read-only store:
    `lab status` and `lab top`. `jobs`: a {job id: row} cache."""
    jobs = {} if jobs is None else jobs
    job = jobs.get(row["job"])
    if job is None:
        job = jobs[row["job"]] = store.one("SELECT kind, name, spec, out FROM jobs WHERE id=?", row["job"])
    if job is None:
        return Estimate()
    try:
        spec = json.loads(job["spec"] or "{}")
    except ValueError:
        spec = {}
    running = None
    if row["state"] == "running":
        running = True
        exec_id = row["exec_id"] if "exec_id" in row.keys() else None
        if exec_id is not None:
            running = store.one("SELECT progress_start FROM executions WHERE id=?", exec_id) or True
    try:
        return learner.estimate(task, row["host"], spec, job["name"], job["kind"], task_out(task, job["out"]), running)
    except Exception:   # noqa: BLE001 - a display never fails on one odd row
        return Estimate()


def left_label(estimate, est_h, elapsed_h, fmt, set_left_h=None):
    """(time left, overrun note) for a running task: `(set)` when `lab estimate` gave it
    (`set_left_h`, hours from now), `~` when learned, `?` for a kind hint, plain from est_h
    ("overdue X" past it), "?" when nothing is known."""
    note = ""
    if estimate.overrun_h is not None and elapsed_h > estimate.overrun_h:
        what = "bound" if estimate.bound_h is not None else "learned high"
        note = f"  OVERRUN (past {what} {fmt(estimate.overrun_h)})"
    if set_left_h is not None:
        if set_left_h > 0:
            return "~" + fmt(set_left_h) + " (set)", note
        return f"overdue {fmt(-set_left_h)} (set)", note
    if estimate.usable:
        left = estimate.eta_h if estimate.from_now else estimate.eta_h - elapsed_h
        return "~" + fmt(max(0.0, left)), note
    hint = ""
    if estimate.level == "kind" and estimate.eta_h is not None:
        hint = "?" + fmt(max(0.0, estimate.eta_h - elapsed_h))
    if est_h:
        if elapsed_h >= est_h:
            return f"overdue {fmt(elapsed_h - est_h)} (est_h {fmt(est_h)})", note
        return fmt(est_h - elapsed_h) + (f" ({hint})" if hint else ""), note
    return hint or "?", note
