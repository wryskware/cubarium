"""Execution history: one post-mortem row per execution, wait-reason seconds, a replay import.

Wrysk (2026-10-28) asked labd to learn "how jobs run (maybe it keeps little post-mortems)";
design/labd-advisor-2026-10-28.md §2 and the review's findings 5, 7 and 8
(design/7_Research/astra-labd-advisor-2026-10-28.md). This module only records: no scheduling
decision reads it. Every field is a raw fact or NULL when unknown; learners derive their keys.

Executions (table `executions`, store.py):
  - Each start of a task (Daemon.start_unit) opens a row; its autoincrement id is the execution
    id, independent of `attempts` (task_lost gives a tail move or a spot loss its attempt back).
    The task row's `exec_id` names its open execution, so a restart keeps it.
  - `History.close` is the only way a row is closed: `UPDATE ... WHERE id=? AND outcome IS NULL`,
    so a second close of one execution changes nothing (exactly once, by the database). The
    paths out of `running` call it with their outcome; `sweep` (every step, and before each
    open) closes any open execution whose task has left it by a path that did not, with the
    outcome read off the task row. A requeued-then-finished task has two rows.
  - A task found running without an execution (started by a labd before this module) is adopted:
    a row with opened = 'adopted' and no wait totals.

Waits: schedule() rewrites each pending task's reason every pass. `waits` classifies it into
WAIT_CLASSES and keeps {class: seconds} per task in memory, written to the task row's `wait`
column when the class changes or every WAIT_FLUSH_S, so totals survive a restart. A gap longer
than WAIT_GAP_S between two passes (labd down or stalled) counts as `other`. The totals since the
task became pending are copied into the execution row when it starts. Per pass: one SELECT of the
pending tasks, a dict update each, and a write only on a class change or a flush.

Pause spans (preempt.py keeps them in the task's live JSON): `spans` lists [kind, start, end]
with kind "freeze" (a preemption freeze record) or "pause" (lab pause / an outside freeze). A
pause inside a freeze overlaps it; `paused_s` is the paused total and `frozen_s` the frozen total
minus it, so active time is wall - frozen_s - paused_s with nothing subtracted twice.
"""

import hashlib
import json
import math
import os
from pathlib import Path
import re
import statistics

from .census_resume import latest_checkpoint
from .core import Task, asked_threads
from .preempt import frozen_seconds, live_of, paused_seconds

OUTCOMES = ("done", "failed", "cancelled", "stopped-early", "spot-loss", "host-reboot", "tail-move", "limit",
            "lost")
WAIT_CLASSES = ("host full", "group room", "behind reservation", "reserved", "outside load", "build slot", "gpu",
                "upload slot", "memory", "paused", "phase", "input", "preempt", "host barred", "other")
# A reserved thread wait's cause, as its reason states it -> its class. `reserved` stays for rows
# from before the cause was stated, and for the quick pool (which holds no reservation).
WAIT_CAUSES = {"host full": "host full", "no room in one l3 group": "group room",
               "behind a reservation": "behind reservation"}
# A task held only by its own job's unfinished dependencies is not waiting (LAB-SCHED, 2026-12-07:
# `phase` once held a prior phase's whole run time, 1,016 of the desktop's 2,357 thread-hours). That
# time goes to the record's `dep_s`, never into the class totals, and the wait (`since`, the
# execution's eligible_at) starts when the dependencies are done. `phase` keeps a pinned later phase
# waiting for admission on its first phase's host.
DEPENDS = "depends"
WAIT_FLUSH_S = 60
WAIT_GAP_S = 120
UNCERTAIN_START = "start uncertain:"
QUICK_LIMIT = "exceeded the quick limit"
TIMING_LIMIT = "timing phase exceeded"

COLUMNS = ("source", "opened", "job", "task", "job_name", "kind", "host", "arch", "grp", "attempt", "threads",
           "instances", "mem_gb", "est_h", "timeout_h", "quick", "gpu", "spec_source", "program", "src_commit",
           "args", "config", "config_sha", "overrides_sha", "world_size", "eligible_at", "started", "ended",
           "recorded", "wait", "wait_partial", "frozen_s", "paused_s", "spans", "progress_start", "progress_end",
           "progress_total", "mem_peak_gb", "cpu_s", "released", "outcome", "state", "rc", "reason")


# ---------------------------------------------------------------------- facts from a spec

def number(text):
    try:
        value = float(text)
    except (TypeError, ValueError):
        return None
    return value if math.isfinite(value) else None


INTERPRETERS = {"python", "python3", "sh", "bash", "env", "nice", "chrt", "timeout", "{python}"}


def workload(task, job_spec, cwd=None):
    """What a later learner can key on: program, source commit, numeric run arguments, config
    identity, set= overrides, world size. Read from the argv/inputs as launched; never guessed."""
    argv = list(task.argv or [])
    program = commit = None
    for key in list(task.inputs or []) + [task.meta.get("key") or ""]:
        if key.startswith("binary:"):
            parts = key.split(":")
            commit = parts[1] if len(parts) > 1 else None
            program = parts[3] if len(parts) > 3 else None
            break
    program = program or job_spec.get("example") or job_spec.get("bin")
    if program is None:
        for token in argv:
            name = os.path.basename(token)
            if name and name not in INTERPRETERS and not name.startswith("python") and not token.startswith("-"):
                program = name
                break
    args, positional, config = {}, [], None
    for index, token in enumerate(argv):
        if "=" in token and not token.startswith("-") and " " not in token:
            key, _, value = token.partition("=")
            if key == "config":
                config = value
            elif number(value) is not None:
                args[key] = number(value)
        elif token.startswith("--") and index + 1 < len(argv):
            if token in ("--config", "--config-path"):
                config = argv[index + 1]
            elif token == "--commit" and commit is None:
                commit = argv[index + 1]
            elif number(argv[index + 1]) is not None:
                args[token[2:]] = number(argv[index + 1])
        elif number(token) is not None and not (index and argv[index - 1].startswith("--")):
            positional.append(number(token))
    if positional:
        args["_pos"] = positional
    commit = commit or job_spec.get("commit")
    config = config or job_spec.get("config_path") or job_spec.get("config")
    config_name = config_sha = None
    if isinstance(config, str) and config:
        config_name = os.path.basename(config)
        path = Path(config) if os.path.isabs(config) else Path(cwd or task.cwd or job_spec.get("_cwd") or ".") / config
        try:
            if "{" not in config and path.is_file():
                config_sha = hashlib.sha256(path.read_bytes()).hexdigest()
        except OSError:
            config_sha = None
    overrides = sorted(part for token in argv for part in token.split() if "set=" in part)
    overrides_sha = hashlib.sha256("\n".join(overrides).encode()).hexdigest() if overrides else None
    world = next((args[k] for k in ("world_size", "size", "face_size") if k in args), None)
    if world is None:
        world = number(job_spec.get("world_size"))
    return dict(program=program, src_commit=commit, args=json.dumps(args, sort_keys=True) if args else None,
                config=config_name, config_sha=config_sha, overrides_sha=overrides_sha, world_size=world)


def status_minute(run):
    try:
        fields = dict(token.split("=", 1) for token in (Path(run) / "status").read_text().split() if "=" in token)
        return number(fields["minute"])
    except (OSError, KeyError, ValueError):
        return None


def sim_progress(out, task, start):
    """(sim minutes, total minutes) of a simulation task's runs, summed over a batch's worlds.

    At start: each run's newest complete checkpoint minute (where a resumed attempt picks up),
    or the stage's start minute when the run has not begun (no status file). At the end: each
    run's status minute (`ec2.tail_progress` reads the same files). (None, None) when the task
    is not a simulation or any run's minute is unknown. For a remote task these are the home
    copies: the last mirror before a start, the final fetch at the end."""
    out = Path(out)
    try:
        if task.meta.get("batch"):
            manifest = json.loads((out / "batch/batch.json").read_text())
            pieces = [(out / "batch" / r["arm"] / f"s{r['seed']}",
                       float(manifest.get("load_minutes", {}).get(str(r["seed"]), 0)),
                       float(manifest["args"]["hours"]) * 60) for r in manifest["runs"]]
        elif "total_minutes" in task.meta or (out / "run/status").exists():
            pieces = [(out, number(task.meta.get("start_minute")), number(task.meta.get("total_minutes")))]
        else:
            return None, None
    except (OSError, ValueError, KeyError, TypeError):
        return None, None
    minutes, total = 0.0, 0.0
    for child, first, work in pieces:
        run = child / "run"
        started = (run / "status").exists()
        if start:
            checkpoint, _ = latest_checkpoint(run)
            value = number(checkpoint) if checkpoint is not None else (first if not started else None)
        else:
            value = status_minute(run) if started else (first if task.meta.get("batch") else None)
        if value is None:
            return None, None
        minutes += value
        total = total + work if (total is not None and work is not None) else None
    return minutes, total


def classify(reason, job_state="running", dep_wait=False):
    """A pending task's wait reason -> one of WAIT_CLASSES, or DEPENDS for a task its job's own
    unfinished dependencies hold (not a wait). The first clause decides (later clauses are notes:
    idle overcommit, preemption)."""
    if job_state in ("inputs", "preflight", "submitted"):
        return "input"
    if dep_wait:
        return DEPENDS
    text = (reason or "").strip()
    if not text:
        return "host barred"
    head = re.sub(r"^(prebuild|GPU|timing) phase: ", "", text.split(";")[0]).strip()
    low = head.lower()
    if low.startswith("paused"):
        return "paused"
    if low.startswith("preempt"):
        return "preempt"
    if low.startswith("waiting for a build slot"):
        return "build slot"
    if low.startswith(("waiting for the upload slot", "staging on")):
        return "upload slot"
    if "gb live memory" in low:
        return "memory"
    if low.startswith("waiting for outside load"):
        return "outside load"
    # A reserved thread wait that says why (LAB-WAITWHY). Matched before the GPU words: a
    # blocking job/task name may contain them. Rows written before keep plain `reserved`.
    cause = re.match(r"waiting for \d+ threads on \S+ \(reserved\): (host full|no room in one l3 group|"
                     r"behind a reservation)", low)
    if cause:
        return WAIT_CAUSES[cause.group(1)]
    if re.search(r"\bgpu\b|vram|godot|guard|lane|exclusive", low):
        return "gpu"
    if re.match(r"waiting for \d+ threads on", low):
        return "reserved"   # CPU threads: a reservation, or the quick pool (which holds none)
    if text.startswith(("prebuild phase:", "timing phase:", "GPU phase:")) and low.startswith("waiting for admission"):
        return "phase"
    if low.startswith("staged;") or " is down" in low:
        return "host barred"
    return "other"


# ---------------------------------------------------------------------- live recording

class History:
    def __init__(self, daemon):
        self.d = daemon
        self.wait_mem = {}       # (job, task) -> wait record (the task row's `wait` JSON, newer)
        self.flushed = {}        # (job, task) -> clock of the last write
        self.dep_wait = set()    # tasks this schedule pass held for unfinished deps
        self.release_seen = {}   # exec id -> released instance indices already recorded

    @property
    def store(self):
        return self.d.store

    def is_open(self, exec_id):
        return exec_id is not None and self.store.one(
            "SELECT 1 FROM executions WHERE id=? AND outcome IS NULL", exec_id) is not None

    def insert(self, fields):
        names = [c for c in COLUMNS if c in fields]
        values = [json.dumps(fields[c]) if isinstance(fields[c], (dict, list)) else fields[c] for c in names]
        return self.store.insert(f"INSERT INTO executions({', '.join(names)}) VALUES({', '.join('?' * len(names))})",
                                 *values)

    def job_info(self, job_id):
        row = self.store.one("SELECT kind, name, spec, out FROM jobs WHERE id=?", job_id)
        if not row:
            return None, None, {}, None
        try:
            spec = json.loads(row["spec"] or "{}")
        except ValueError:
            spec = {}
        return row["kind"], row["name"], spec, row["out"]

    def task_out(self, task, job_out):
        return Path(task.outputs) if task.outputs else Path(job_out or ".") / task.name

    def base_fields(self, job_id, task, host_name, group, attempt):
        kind, name, spec, out = self.job_info(job_id)
        host = self.d.host(host_name) if host_name else None
        fields = dict(source="live", job=job_id, task=task.name, job_name=name,
                      kind=task.meta.get("kind") or kind, host=host_name,
                      arch=host.arch if host else None, grp=json.dumps(group) if group is not None else None,
                      attempt=attempt, threads=asked_threads(task), instances=task.instances, mem_gb=task.mem_gb,
                      est_h=task.est_h, timeout_h=task.timeout_h, quick=int(bool(task.quick)),
                      gpu=json.dumps(task.gpu) if task.gpu else None, spec_source="execution",
                      **workload(task, spec))
        return fields, out

    def open(self, job_id, task, host_name, group, attempt, now):
        """A task is starting: close anything still open for it, then open its execution."""
        self.sweep(job_id, task.name)
        fields, out = self.base_fields(job_id, task, host_name, group, attempt)
        eligible, totals, partial = self.take_wait(job_id, task.name, now)
        start_minutes, total = sim_progress(self.task_out(task, out), task, start=True)
        fields.update(opened="start", started=now, eligible_at=eligible, wait=totals,
                      wait_partial=int(partial) if totals is not None else None,
                      progress_start=start_minutes, progress_total=total, released=[])
        return self.insert(fields)

    def adopt(self, row):
        """An execution for a task that started before this module recorded starts."""
        task = Task.from_dict(json.loads(row["spec"]))
        group = row["grp"]
        try:
            group = json.loads(group) if isinstance(group, str) else group
        except ValueError:
            pass
        fields, _ = self.base_fields(row["job"], task, row["host"], group, row["attempts"])
        fields.update(opened="adopted", started=row["started"])
        exec_id = self.insert(fields)
        self.store.update("tasks", dict(job=row["job"], name=row["name"]), exec_id=exec_id)
        return exec_id

    def adopt_running(self):
        """At daemon start: every running (or uncertain-start) task gets an execution."""
        for row in self.store.q("SELECT * FROM tasks WHERE exec_id IS NULL AND started IS NOT NULL AND "
                                "(state='running' OR (state='pending' AND reason LIKE 'start uncertain:%'))"):
            self.adopt(row)

    def close(self, job_id, name, outcome, reason=None, rc=None, state=None, adopt=True):
        """Close the task's open execution once with `outcome` (OUTCOMES). Call it after the task
        row records the change. `rc` is the rc.json dict when one was read. Returns the execution
        id when this call closed it, else None (already closed, or never opened)."""
        assert outcome in OUTCOMES, outcome
        row = self.store.one("SELECT * FROM tasks WHERE job=? AND name=?", job_id, name)
        if row is None:
            return None
        exec_id = row["exec_id"]
        if exec_id is None:
            if not adopt or row["started"] is None:
                return None
            exec_id = self.adopt(row)
        return self.finish(exec_id, row, outcome, reason if reason is not None else row["reason"], rc,
                           state or row["state"])

    def finish(self, exec_id, row, outcome, reason, rc, state):
        now = self.d.clock()
        rc = rc if isinstance(rc, dict) else {}
        ended = number(rc.get("ended"))
        end = ended if ended is not None else now
        live = live_of(row)
        frozen = frozen_seconds(row, end)
        paused = paused_seconds(row, end)
        spans = [list(s) for s in live.get("spans", []) if isinstance(s, (list, tuple))]
        info = live.get("frozen")
        if isinstance(info, dict):   # stopped while frozen: its open spans end now
            if info.get("by"):
                spans.append(["freeze", info.get("at"), end])
            if isinstance(info.get("paused"), dict):
                spans.append(["pause", info["paused"].get("at"), end])
        progress_end = None
        try:
            task = Task.from_dict(json.loads(row["spec"]))
            _, _, _, out = self.job_info(row["job"])
            progress_end, _ = sim_progress(self.task_out(task, out), task, start=False)
        except (ValueError, TypeError, KeyError):
            pass
        code = rc.get("rc") if "rc" in rc else None
        changed = self.store.changed(
            "UPDATE executions SET outcome=?, state=?, rc=?, reason=?, ended=?, recorded=?, frozen_s=?, paused_s=?, "
            "spans=?, progress_end=?, mem_peak_gb=?, cpu_s=? WHERE id=? AND outcome IS NULL",
            outcome, state, code, (reason or None) and str(reason)[:500], ended, now, max(0.0, frozen - paused),
            paused, json.dumps(spans), progress_end, number(rc.get("mem_peak_gb")), number(rc.get("cpu_s")), exec_id)
        if not changed:
            return None
        self.release_seen.pop(exec_id, None)
        started = self.store.one("SELECT started FROM executions WHERE id=?", exec_id)["started"]
        self.d.events.emit("post-mortem", exec=exec_id, job=row["job"], task=row["name"], host=row["host"],
                           outcome=outcome, rc=code,
                           wall_s=round(end - started - frozen, 1) if started is not None else None)
        return exec_id

    def derived_outcome(self, row, exec_id):
        """The outcome of an execution its task left by a path that did not close it."""
        if row is None:
            return "lost", "task row gone"
        state, reason = row["state"], row["reason"] or ""
        if row["exec_id"] != exec_id:
            return "lost", f"superseded by execution {row['exec_id']}"
        if state == "done":
            return "done", reason
        if state == "failed":
            return ("limit" if reason.startswith((QUICK_LIMIT, TIMING_LIMIT)) else "failed"), reason
        if state in ("cancelled", "skipped"):
            return "cancelled", reason
        if state == "pending":
            if reason.startswith("requeued: spot loss"):
                return "spot-loss", reason
            if reason.startswith("requeued: EC2 tail move"):
                return "tail-move", reason
            if reason.startswith("requeued: host-reboot"):
                return "host-reboot", reason
        return ("failed" if state == "stalled" else "lost"), reason

    def sweep(self, job_id=None, name=None):
        """Close every open live execution whose task has left it (state or exec_id)."""
        where = " AND e.job=? AND e.task=?" if job_id is not None else ""
        rows = self.store.q("SELECT e.id AS eid, t.* FROM executions e LEFT JOIN tasks t ON t.job=e.job AND "
                            "t.name=e.task WHERE e.outcome IS NULL AND e.source='live'" + where,
                            *((job_id, name) if job_id is not None else ()))
        for row in rows:
            exec_id = row["eid"]
            if row["job"] is not None and row["exec_id"] == exec_id and (
                    row["state"] == "running" or (row["state"] == "pending"
                                                  and (row["reason"] or "").startswith(UNCERTAIN_START))):
                continue
            outcome, reason = self.derived_outcome(row if row["job"] is not None else None, exec_id)
            if row["job"] is None:
                self.store.changed("UPDATE executions SET outcome=?, reason=?, recorded=? WHERE id=? AND outcome IS NULL",
                                   outcome, reason, self.d.clock(), exec_id)
                continue
            self.finish(exec_id, row, outcome, reason, None, row["state"])

    def late_rc(self, job_id, name, code):
        """A stopped remote task's rc arrives after its execution closed (finish_jobs)."""
        self.store.x("UPDATE executions SET rc=? WHERE id=(SELECT exec_id FROM tasks WHERE job=? AND name=?) "
                     "AND rc IS NULL", code, job_id, name)

    # ------------------------------------------------------------------ released instances
    def released(self, row, indices):
        """Record instances first seen released now (time each was seen), once each."""
        exec_id = row["exec_id"] if "exec_id" in row.keys() else None
        if exec_id is None or not indices:
            return
        seen = self.release_seen.get(exec_id)
        if seen is None:
            current = self.store.one("SELECT released FROM executions WHERE id=? AND outcome IS NULL", exec_id)
            if current is None:
                return
            items = json.loads(current["released"] or "[]")
            seen = self.release_seen[exec_id] = {item[0] for item in items}
        new = sorted(set(indices) - seen)
        if not new:
            return
        now = self.d.clock()
        current = self.store.one("SELECT released FROM executions WHERE id=?", exec_id)
        items = json.loads((current and current["released"]) or "[]") + [[index, now] for index in new]
        self.store.x("UPDATE executions SET released=? WHERE id=?", json.dumps(items), exec_id)
        seen.update(new)
        for index in new:
            self.d.events.emit("instance-released", job=row["job"], task=row["name"], host=row["host"],
                               exec=exec_id, instance=index)

    # ------------------------------------------------------------------ waits
    def load_wait(self, key, text):
        record = self.wait_mem.get(key)
        if record is None:
            try:
                record = json.loads(text) if text else None
            except ValueError:
                record = None
            if not isinstance(record, dict):
                record = None
        return record

    def mark_preexisting(self, now):
        """At daemon start: a pending task with no wait record has waited since an unknown time."""
        for row in self.store.q("SELECT job, name FROM tasks WHERE state='pending' AND wait IS NULL AND "
                                "(reason IS NULL OR reason NOT LIKE 'start uncertain:%')"):
            record = dict(since=None, cls=None, at=now, s={}, partial=True)
            self.store.update("tasks", dict(job=row["job"], name=row["name"]), wait=json.dumps(record))

    def fold(self, record, now):
        gap = now - record["at"]
        if record["cls"] == DEPENDS:
            # Dependency time is not waiting: kept apart, and the wait starts after it.
            if gap > 0:
                record["dep_s"] = record.get("dep_s", 0.0) + gap
            record["since"] = now
        elif record["cls"] is not None and gap > 0:
            cls = record["cls"] if gap <= WAIT_GAP_S else "other"
            record["s"][cls] = record["s"].get(cls, 0.0) + gap
        record["at"] = now

    def waits(self, now):
        """After a schedule pass: add the time since the last pass to each pending task's class."""
        rows = self.store.q("SELECT t.job, t.name, t.reason, t.wait, j.state AS js FROM tasks t JOIN jobs j "
                            "ON t.job=j.id WHERE t.state='pending' AND j.state IN ('running', 'inputs', 'preflight')")
        live = set()
        for row in rows:
            if (row["reason"] or "").startswith(UNCERTAIN_START):
                continue
            key = (row["job"], row["name"])
            live.add(key)
            record = self.load_wait(key, row["wait"])
            fresh = record is None
            if fresh:
                record = dict(since=now, cls=None, at=now, s={})
            self.fold(record, now)
            cls = classify(row["reason"], row["js"], key in self.dep_wait)
            changed = cls != record["cls"]
            record["cls"] = cls
            self.wait_mem[key] = record
            if fresh or changed or now - self.flushed.get(key, -1e18) >= WAIT_FLUSH_S:
                self.store.update("tasks", dict(job=key[0], name=key[1]), wait=json.dumps(record))
                self.flushed[key] = now
        for key in list(self.wait_mem):
            if key not in live:
                del self.wait_mem[key]
                self.flushed.pop(key, None)

    def take_wait(self, job_id, name, now):
        """(eligible_at, {class: seconds}, partial) of the wait that ends now; resets it."""
        key = (job_id, name)
        row = self.store.one("SELECT wait FROM tasks WHERE job=? AND name=?", job_id, name)
        record = self.load_wait(key, row["wait"] if row else None)
        self.wait_mem.pop(key, None)
        self.flushed.pop(key, None)
        if record is None:
            return None, None, False
        self.fold(record, now)
        return record.get("since"), {k: round(v, 3) for k, v in record["s"].items()}, bool(record.get("partial"))


# ---------------------------------------------------------------------- replay import

def replay_rows(records, boundary, tasks=None, jobs=None, arch_of=None):
    """Executions rebuilt from events.jsonl records that started before `boundary` (when live
    recording began) and ended before it; one still open there is live's adopted row. `tasks`
    {(job, task): current spec dict} and `jobs` {job: (kind, name)} fill what the events lack
    (spec_source='current': the task's spec as it is now, not as that execution started)."""
    tasks, jobs, arch_of = tasks or {}, jobs or {}, arch_of or (lambda host: None)
    kinds, names = {}, {}
    open_, rows, stopping = {}, [], set()

    def start(record):
        key = (record["job"], record["task"])
        spec = tasks.get(key)
        task = None
        if spec:
            try:
                task = Task.from_dict(spec)
            except (TypeError, ValueError):
                task = None
        job_kind, job_name = jobs.get(record["job"], (None, None))
        fields = dict(source="replay", opened="replay", job=record["job"], task=record["task"],
                      job_name=names.get(record["job"]) or job_name, kind=None, host=record.get("host"),
                      arch=arch_of(record.get("host")),
                      grp=json.dumps(record["group"]) if record.get("group") is not None else None,
                      started=record["t"], spec_source="current" if task else None)
        fields["kind"] = (task.meta.get("kind") if task else None) or kinds.get(record["job"]) or job_kind
        if task:
            fields.update(threads=asked_threads(task), instances=task.instances, mem_gb=task.mem_gb, est_h=task.est_h,
                          timeout_h=task.timeout_h, quick=int(bool(task.quick)),
                          gpu=json.dumps(task.gpu) if task.gpu else None, **workload(task, {}))
        open_[key] = dict(fields=fields, spans=[], frozen_at=None, frozen_by=None, paused_at=None, frozen_total=0.0)

    def end(key, outcome, record, reason=None, state=None, rc=None, mem_peak=None):
        item = open_.pop(key, None)
        if item is None:
            return
        t = record["t"]
        if t >= boundary:
            return   # live adopted this execution when recording began
        if item["frozen_at"] is not None:
            thaw(item, t)
        paused = sum(b - a for kind, a, b in item["spans"] if kind == "pause")
        fields = dict(item["fields"], outcome=outcome, state=state, reason=reason, recorded=t, rc=rc,
                      mem_peak_gb=mem_peak, spans=json.dumps(item["spans"]), paused_s=paused,
                      frozen_s=max(0.0, item["frozen_total"] - paused))
        rows.append(fields)

    def thaw(item, t):
        if item["paused_at"] is not None:
            item["spans"].append(["pause", item["paused_at"], t])
            item["paused_at"] = None
        if item["frozen_by"] == "preempt":
            item["spans"].append(["freeze", item["frozen_at"], t])
        item["frozen_total"] += max(0.0, t - item["frozen_at"])
        item["frozen_at"] = item["frozen_by"] = None

    for record in records:
        event, t = record.get("event"), record.get("t")
        if t is None:
            continue
        job, name = record.get("job"), record.get("task")
        key = (job, name)
        if event == "submitted":
            kinds[job], names[job] = record.get("kind"), record.get("name")
        elif event == "started" and name:
            if key in open_ and record.get("reconciled"):
                continue
            if key in open_:
                end(key, "lost", record, "replay: started again with no end event", "pending")
            if t < boundary:
                start(record)
        elif event in ("task-done", "task-failed") and key in open_:
            reason = record.get("reason")
            if event == "task-done":
                outcome = "done"
            else:
                outcome = "limit" if (reason or "").startswith((QUICK_LIMIT, TIMING_LIMIT)) else "failed"
            end(key, outcome, record, reason, "done" if event == "task-done" else "failed", record.get("rc"),
                number(record.get("mem_peak_gb")))
        elif event == "task-lost" and key in open_:
            end(key, "lost", record, record.get("reason"), "lost")
        elif event == "requeued" and key in open_:
            reason = record.get("reason") or ""
            outcome = ("spot-loss" if reason.startswith("spot loss") else
                       "host-reboot" if reason.startswith("host-reboot") else
                       "tail-move" if reason.startswith("EC2 tail move") else "lost")
            end(key, outcome, record, f"requeued: {reason}", "pending")
        elif event == "band-stopped" and key in open_:
            end(key, "stopped-early", record, record.get("reason"), "cancelled")
        elif event == "task-stalled" and key in open_:
            end(key, "failed", record, record.get("reason"), "stalled")
        elif event == "gpu-task-stopped" and key in open_:
            end(key, "failed", record, record.get("reason"), "failed")
        elif event == "task-frozen" and key in open_:
            item = open_[key]
            if item["frozen_at"] is None:
                item["frozen_at"], item["frozen_by"] = t, "preempt"
        elif event == "task-paused" and key in open_:
            item = open_[key]
            if item["frozen_at"] is None:
                item["frozen_at"], item["frozen_by"] = t, "pause"
            if item["paused_at"] is None:
                item["paused_at"] = t
        elif event == "task-resumed" and key in open_:
            item = open_[key]
            if item["paused_at"] is not None and item["frozen_by"] == "preempt":
                item["spans"].append(["pause", item["paused_at"], t])
                item["paused_at"] = None
        elif event == "task-thawed" and key in open_:
            item = open_[key]
            if item["frozen_at"] is not None:
                thaw(item, t)
        elif event == "stopped" and job:
            stopping.add(job)
        elif event == "aborting" and job:
            outcome = "stopped-early" if job in stopping else "cancelled"
            for other in [k for k in open_ if k[0] == job]:
                end(other, outcome, record, record.get("reason"), "cancelled")
            stopping.discard(job)
        elif event in ("done", "aborted", "cancelled", "failed") and job and not name:
            for other in [k for k in open_ if k[0] == job]:
                item = open_.pop(other)
                if t < boundary:
                    rows.append(dict(item["fields"], outcome=None, recorded=t,
                                     reason="replay: the job ended with no end event for this task"))
    return rows


def import_events(store, events_path, replace=False, arch_of=None):
    """`lab history-import`: replay events.jsonl into executions (source='replay')."""
    from .store import read_events
    boundary = store.kv_get("history_live_since")
    if boundary is None:
        raise ValueError("this store has no history_live_since: start the new labd once first")
    existing = store.one("SELECT COUNT(*) AS n FROM executions WHERE source='replay'")["n"]
    if existing and not replace:
        raise ValueError(f"{existing} replay rows exist already; pass --replace to rebuild them")
    records, _ = read_events(events_path)
    tasks = {}
    for row in store.q("SELECT job, name, spec FROM tasks"):
        try:
            tasks[row["job"], row["name"]] = json.loads(row["spec"])
        except (TypeError, ValueError):
            pass
    jobs = {row["id"]: (row["kind"], row["name"]) for row in store.q("SELECT id, kind, name FROM jobs")}
    rows = replay_rows(records, float(boundary), tasks, jobs, arch_of)
    with store.lock:
        store.db.execute("BEGIN")
        try:
            if replace:
                store.db.execute("DELETE FROM executions WHERE source='replay'")
            for fields in rows:
                names = [c for c in COLUMNS if c in fields]
                store.db.execute(f"INSERT INTO executions({', '.join(names)}) VALUES({', '.join('?' * len(names))})",
                                 [fields[c] for c in names])
            store.db.execute("COMMIT")
        except Exception:
            store.db.execute("ROLLBACK")
            raise
    return len(rows)


# ---------------------------------------------------------------------- reports

def stem(name):
    """A job name without dates, numbers, seeds, rounds or commit prefixes: `glowcap-3-slow` ->
    `glowcap-slow`, `larva-nuts-r2` -> `larva-nuts`."""
    if not name:
        return "-"
    text = re.sub(r"\d{4}-\d{2}-\d{2}", "", name.lower())
    parts = [p for p in re.split(r"[-_.]+", text) if p and not re.fullmatch(r"[a-z]?\d+[a-z]?", p)
             and not (len(p) >= 5 and re.fullmatch(r"[0-9a-f]+", p) and re.search(r"\d", p))]
    return "-".join(parts) or name


def wall_s(row):
    """Active seconds: (host end, else when labd recorded it) - start - frozen - paused."""
    end = row["ended"] if row["ended"] is not None else row["recorded"]
    if end is None or row["started"] is None:
        return None
    return max(0.0, end - row["started"] - (row["frozen_s"] or 0) - (row["paused_s"] or 0))


def summarize(rows, key):
    groups = {}
    for row in rows:
        groups.setdefault(key(row), []).append(row)
    lines = []
    for name, items in sorted(groups.items(), key=lambda item: (-len(item[1]), str(item[0]))):
        done = [r for r in items if r["outcome"] == "done"]
        walls = [w for w in (wall_s(r) for r in done) if w is not None]
        ratios = [wall_s(r) / (r["est_h"] * 3600) for r in done if r["est_h"] and wall_s(r) is not None]
        overruns = sum(1 for x in ratios if x > 1)
        lines.append((str(name), len(items), len(done), statistics.median(walls) / 3600 if walls else None,
                      statistics.median(ratios) if ratios else None, len(ratios), overruns))
    return lines


def report(rows, out=print):
    """`lab history`: per kind and per job-name stem."""
    for title, key in (("KIND", lambda r: r["kind"] or "-"), ("JOB STEM", lambda r: stem(r["job_name"] or r["job"]))):
        out(f"{title:28} {'N':>5} {'DONE':>5} {'MEDIAN H':>9} {'ACT/EST':>8} {'EST N':>6} {'OVERRUN':>8}")
        for name, n, done, median, ratio, with_est, overruns in summarize(rows, key):
            out(f"{name[:28]:28} {n:5d} {done:5d} {f'{median:.2f}' if median is not None else '-':>9} "
                f"{f'{ratio:.2f}' if ratio is not None else '-':>8} {with_est:6d} {overruns:8d}")
        out("")
    outcomes = {}
    for row in rows:
        outcomes[row["outcome"] or "unknown"] = outcomes.get(row["outcome"] or "unknown", 0) + 1
    out("outcomes: " + ", ".join(f"{k} {v}" for k, v in sorted(outcomes.items(), key=lambda i: -i[1])))
    out("MEDIAN H: median active wall hours of done executions (frozen and paused time excluded); ACT/EST: their "
        "median actual/est_h; OVERRUN: done executions longer than est_h. A resumed execution ran only the rest "
        "of its run.")


IDLE_CAVEATS = (
    "Allocation accounting, not measured CPU: charges are the declared threads of non-quick executions while "
    "running, less frozen and paused spans, clipped at each host's usable threads (hosts.toml); build "
    "overcommit can exceed that pool, so raw charges are shown too.",
    "Released instances count only from LAB-HISTORY on (live rows); replay rows have no release history.",
    "Replay rows use each task's current spec and the times labd recorded events (an end includes any fetch "
    "lag); host down time, outside load, memory and L3 limits are not modelled.",
)


def merge(spans):
    out = []
    for a, b in sorted((a, b) for a, b in spans if a is not None and b is not None and b > a):
        if out and a <= out[-1][1]:
            out[-1][1] = max(out[-1][1], b)
        else:
            out.append([a, b])
    return out


def idle_hours(rows, capacity, t0, t1, now=None):
    """{host: dict(capacity_h, charged_h (clipped), raw_h, idle_h, rows, skipped)} over [t0, t1]
    by the review's clipped-pool method (finding 7). `rows` are execution rows (dict-like) with
    `spans` and `released` JSON; an open live row runs to `now`."""
    now = t1 if now is None else now
    deltas = {host: [] for host in capacity}
    counts = {host: [0, 0] for host in capacity}
    for row in rows:
        host = row["host"]
        if host not in capacity or row["quick"]:
            continue
        if not row["threads"] or row["started"] is None:
            counts[host][1] += 1
            continue
        end = row["ended"] if row["ended"] is not None else row["recorded"]
        if end is None:
            end = now if (row["outcome"] is None and row["source"] == "live") else None
        if end is None:
            counts[host][1] += 1
            continue
        a, b = max(row["started"], t0), min(end, t1)
        if b <= a:
            continue
        counts[host][0] += 1
        try:
            stops = merge([(s[1], s[2]) for s in json.loads(row["spans"] or "[]")])
        except (TypeError, ValueError):
            stops = []
        active, cursor = [], a
        for s, e in stops:
            if e <= cursor or s >= b:
                continue
            if s > cursor:
                active.append((cursor, s))
            cursor = max(cursor, e)
        if cursor < b:
            active.append((cursor, b))
        threads = float(row["threads"])
        share = threads / max(1, row["instances"] or 1)
        try:
            released = json.loads(row["released"] or "[]")
        except (TypeError, ValueError):
            released = []
        for s, e in active:
            deltas[host] += [(s, threads), (e, -threads)]
            for _, at in released:
                if at is not None and at < e:
                    deltas[host] += [(max(at, s), -share), (e, share)]
    result = {}
    for host, items in deltas.items():
        cap = float(capacity[host])
        items.sort()
        charged = raw = 0.0
        level, last = 0.0, t0
        for t, change in items:
            if t > last:
                charged += min(cap, max(0.0, level)) * (t - last)
                raw += max(0.0, level) * (t - last)
                last = t
            level += change
        span = t1 - t0
        result[host] = dict(capacity_h=cap * span / 3600, charged_h=charged / 3600, raw_h=raw / 3600,
                            idle_h=(cap * span - charged) / 3600, rows=counts[host][0], skipped=counts[host][1])
    return result


WAIT_CAVEATS = (
    "Thread-hours: the waiting task's declared threads x its seconds in each class. A row's totals carry no "
    "timeline, so a wait that straddles the window edge is prorated evenly over [eligible_at, start].",
    "Host: where the execution started; a task still pending is counted on the host its reason names.",
    "`reserved` is a thread wait recorded before labd stated its cause (LAB-WAITWHY), or the quick pool.",
    "Time a task's own dependencies were still running is not waiting and is not counted (LAB-SCHED); "
    "`phase` is a later phase pinned to its first phase's host waiting there. Rows recorded before "
    "2026-12-07 still count dependency time as `phase`.",
)


def wait_hours(rows, pending, t0, t1):
    """{host: {class: thread-hours}} of waiting inside [t0, t1]. `rows`: execution rows (dict-like)
    with `wait` JSON {class: seconds}, `eligible_at`, `started`, `threads`, `host`. `pending`:
    (reason, wait JSON text, threads) of tasks still waiting at t1; their wait runs to t1 and
    their host is the one the reason names ("-" when it names none)."""
    items = []
    for row in rows:
        if row["started"] is not None:
            items.append((row["host"] or "-", row["wait"], row["eligible_at"], row["started"], row["threads"]))
    for reason, text, threads in pending:
        found = re.search(r" on (\S+?)(?: \(|;|$)", reason or "")
        items.append((found.group(1) if found else "-", text, None, t1, threads))
    result = {}
    for host, text, since, end, threads in items:
        try:
            record = json.loads(text) if text else None
        except ValueError:
            record = None
        if isinstance(record, dict) and isinstance(record.get("s"), dict):
            since = record.get("since") if since is None else since
            record = record["s"]          # a pending task's live record
        if not isinstance(record, dict) or not threads:
            continue
        seconds = {k: float(v) for k, v in record.items() if isinstance(v, (int, float)) and v > 0}
        total = sum(seconds.values())
        if not total:
            continue
        start = since if since is not None else end - total
        span = max(end - start, total)
        start = end - span
        inside = max(0.0, min(end, t1) - max(start, t0))
        if inside <= 0:
            continue
        share = inside / span
        bucket = result.setdefault(host, {})
        for cls, value in seconds.items():
            bucket[cls] = bucket.get(cls, 0.0) + float(threads) * value * share / 3600
    return result
