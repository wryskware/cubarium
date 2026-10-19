"""Preemption: a short high-priority task freezes running tasks of strictly lower priority.

Opt-in on both sides (design/lab-daemon.md, Preemption):
  preempt = true       on a job spec (or `lab priority JOB N --preempt`): its waiting tasks may
                       freeze others. Each task needs an est_h at or below [lab] preempt_max_est_h.
  preemptible = false  on a job spec: its tasks are never frozen.
Only running tasks of strictly lower priority (job + task priority) are frozen. Builds and
cargo-tests, quick tasks, EC2 tasks, and systemd tasks with a timeout_h (RuntimeMaxSec counts
frozen wall time and cannot be changed on a running unit) are never frozen.

Mechanism: the launcher's freeze/thaw. Local systemd units use the cgroup v2 freezer
(`systemctl --user freeze/thaw`); setsid tasks (eidolon) get SIGSTOP/SIGCONT on the child's whole
session. The simulators count ticks, not wall time, so a frozen task's results do not change.

State lives in the task row's `live` JSON, so a restart keeps it and old readers still work:
  live.frozen   = {"at": epoch, "by": [job, task], "reason": text}   while frozen
  live.frozen_s = seconds frozen in earlier freezes of this attempt
A frozen task stays `running`. Its memory stays charged everywhere. Its threads stay charged for
every task except a preempting task of higher priority than it, so no other work can take the
threads it is waiting to get back, and jobs that do not opt in see exactly the old capacity.
"""

import json
import math

from .core import Task
from .hosts import BUILD_KINDS, fits, refits

UNCERTAIN_START = "start uncertain:"


def live_of(row):
    try:
        return json.loads(row["live"] or "{}")
    except (KeyError, IndexError):   # a row read without the column (sqlite3.Row raises IndexError)
        return {}
    except (TypeError, ValueError):
        return {}


def frozen_info(row):
    return live_of(row).get("frozen")


def frozen_seconds(row, now):
    """All the time this attempt has spent frozen, including a freeze still in progress."""
    live = live_of(row)
    total = float(live.get("frozen_s", 0) or 0)
    if live.get("frozen"):
        total += max(0.0, now - live["frozen"]["at"])
    return total


def own_threads(rows, now, decay_s=60.0):
    """labd's threads as a loadavg sees them: a frozen or stopped task is not runnable, but the
    1-minute load average forgets it only gradually, so a fresh freeze still counts, decaying."""
    total = 0.0
    for row in rows:
        threads = Task.from_dict(json.loads(row["spec"])).threads
        frozen = frozen_info(row)
        total += threads if not frozen else threads * math.exp(-max(0.0, now - frozen["at"]) / decay_s)
    return total


class Victim:
    def __init__(self, row, task, priority, remaining):
        self.row, self.task, self.priority, self.remaining = row, task, priority, remaining
        self.key = (row["job"], row["name"])
        self.group = row["grp"]


class Preemption:
    def __init__(self, daemon):
        self.d = daemon
        self.frozen = {}            # host -> [(priority, task, group, key)], refreshed per schedule
        self.failed = {}            # host -> time until which a failed freeze stops new preemption there

    # ------------------------------------------------------------------ settings
    def cfg(self, key, default):
        return float(self.d.inv.get(key, default))

    @property
    def max_est_h(self):
        return self.cfg("preempt_max_est_h", 2.0)

    @property
    def max_freeze_s(self):
        return self.cfg("max_freeze_h", 3.0) * 3600

    @property
    def nearly_done_s(self):
        return self.cfg("preempt_nearly_done_min", 15.0) * 60

    # ------------------------------------------------------------------ rows
    def running(self, host=None):
        sql = ("SELECT t.*, j.priority AS jp, j.spec AS js, j.kind AS jk, j.state AS jstate "
               "FROM tasks t JOIN jobs j ON t.job=j.id "
               "WHERE t.state='running'")
        return self.d.store.q(sql + " AND t.host=?", host) if host else self.d.store.q(sql)

    @staticmethod
    def priority(row, task):
        return (row["jp"] or 0) + task.priority

    def active(self, key):
        """Is the task that froze others still holding their threads (running, staging, uncertain)?"""
        if key is None:
            return False
        key = tuple(key)
        if key in self.d.staging:
            return True
        row = self.d.store.one("SELECT state, reason, live FROM tasks WHERE job=? AND name=?", *key)
        if row is None:
            return False
        if row["state"] == "running":
            return not frozen_info(row)
        return row["state"] == "pending" and (row["reason"] or "").startswith(UNCERTAIN_START)

    # ------------------------------------------------------------------ schedule hooks
    def begin(self):
        """Load frozen tasks per host once per schedule pass."""
        self.frozen = {}
        for row in self.running():
            if frozen_info(row):
                task = Task.from_dict(json.loads(row["spec"]))
                self.frozen.setdefault(row["host"], []).append(
                    (self.priority(row, task), task, row["grp"], (row["job"], row["name"])))

    def refusal(self, job_spec, task):
        """None when this waiting task may preempt; a short reason when its job opted in but the
        task may not; False when its job did not opt in."""
        if not job_spec.get("preempt"):
            return False
        if not isinstance(task.est_h, (int, float)) or task.est_h <= 0:
            return "preempt refused: the task has no est_h"
        if task.est_h > self.max_est_h:
            return f"preempt refused: est_h {task.est_h:g} > [lab] preempt_max_est_h {self.max_est_h:g}"
        return None

    def view(self, usage, host, priority):
        """The host's usage as a preempting task of this priority sees it: threads of tasks
        already frozen below it are free; their memory stays charged."""
        frozen = [item for item in self.frozen.get(host.name, ()) if item[0] < priority]
        if not frozen:
            return usage
        view = usage.copy()
        for _, task, group, _ in frozen:
            view.release(task, group)
        return view

    def adopt(self, host, priority, key):
        """A preempting task placed on a host takes over the claim on tasks frozen below it whose
        freezer has ended, so they keep waiting for real capacity (external load included)."""
        for _, _, _, victim in self.frozen.get(host.name, ()):
            row = self.d.store.one("SELECT t.*, j.priority AS jp FROM tasks t JOIN jobs j ON t.job=j.id "
                                   "WHERE t.job=? AND t.name=?", *victim)
            if row is None or row["state"] != "running":
                continue
            live = live_of(row)
            info = live.get("frozen")
            if not info or self.priority(row, Task.from_dict(json.loads(row["spec"]))) >= priority:
                continue
            if not self.active(info.get("by")):
                info["by"] = list(key)
                self.d.store.update("tasks", dict(job=victim[0], name=victim[1]), live=json.dumps(live))

    # ------------------------------------------------------------------ victims
    def freezable(self, row, task, host, now):
        """Why this running task may not be frozen, or None."""
        if host.kind == "ec2":
            return "ec2"
        launcher = self.d.launchers.get(host.name)
        if launcher is None or not hasattr(launcher, "freeze") or row["launcher"] not in ("systemd", "setsid"):
            return "launcher"
        if frozen_info(row):
            return "frozen"
        if row["jstate"] != "running":
            return "job not running"
        job_spec = json.loads(row["js"] or "{}")
        if task.meta.get("kind", row["jk"]) in BUILD_KINDS or row["jk"] in BUILD_KINDS:
            return "build"
        if task.quick or job_spec.get("quick"):
            return "quick"
        if job_spec.get("preemptible") is False:
            return "preemptible = false"
        if row["launcher"] == "systemd" and task.timeout_h:
            return "systemd timeout"
        if frozen_seconds(row, now) >= self.max_freeze_s:
            return "frozen long enough"
        return None

    def victims(self, host, priority, now):
        found = []
        for row in self.running(host.name):
            task = Task.from_dict(json.loads(row["spec"]))
            task.meta.setdefault("kind", row["jk"])
            if self.priority(row, task) >= priority or self.freezable(row, task, host, now):
                continue
            remaining = None
            if task.est_h and row["started"] is not None:
                remaining = task.est_h * 3600 - (now - row["started"] - frozen_seconds(row, now))
            found.append(Victim(row, task, self.priority(row, task), remaining))
        return found

    def choose(self, task, host, base, live_mem, victims):
        """A small set of victims after which the task fits: lowest priority first; then tasks
        that are not nearly done; then the largest (fewest tasks); then the most time left
        (unknown counts as most). Pruned so that no chosen victim is unnecessary."""
        def order(v):
            nearly = v.remaining is not None and v.remaining <= self.nearly_done_s
            return (v.priority, nearly, -v.task.threads, -(v.remaining if v.remaining is not None else math.inf))

        chosen, trial = [], base.copy()
        for victim in sorted(victims, key=order):
            chosen.append(victim)
            trial.release(victim.task, victim.group)
            if fits(task, host, trial, live_mem) is not None:
                break
        else:
            return None
        for victim in reversed(list(chosen)):
            test = base.copy()
            for other in chosen:
                if other is not victim:
                    test.release(other.task, other.group)
            if fits(task, host, test, live_mem) is not None:
                chosen.remove(victim)
        trial = base.copy()
        for victim in chosen:
            trial.release(victim.task, victim.group)
        return chosen, trial

    def place(self, row, task, priority, candidates, usage, reservations, live_mem):
        """No host fits the task as things are: freeze lower-priority tasks on the best host and
        launch it there. Returns (host, group) when launched, else None plus a note."""
        now = self.d.clock()
        best, paused = None, []
        for index, host in enumerate(candidates):
            if host.kind == "ec2" or not host.up:
                continue
            if host.kind != "local" and (self.d.backing_off(host.name) or self.d.stage_busy(host.name)):
                continue
            if host.name in reservations and not task.quick:
                continue  # a waiting task ahead of it (priority, then FIFO) holds this host
            if self.failed.get(host.name, 0) > now:
                paused.append(host.name)
                continue
            memory = live_mem if host.kind == "local" else None
            base = self.view(usage[host.name], host, priority)
            victims = self.victims(host, priority, now)
            if not victims:
                continue
            picked = self.choose(task, host, base, memory, victims)
            if picked is None:
                continue
            chosen, trial = picked
            score = (max(v.priority for v in chosen), len(chosen), sum(v.task.threads for v in chosen), index)
            if best is None or score < best[0]:
                best = (score, host, chosen, trial, memory)
        if best is None:
            if paused:
                return None, f"preempt: a freeze failed on {', '.join(paused)}; retrying later"
            return None, "preempt: freezing lower-priority tasks would not make room"
        _, host, chosen, trial, memory = best
        by = (row["job"], row["name"])
        results = self.freeze(host, chosen, by, f"preempted by {by[0]}/{by[1]} (priority {priority})")
        if not all(results.get(v.key) for v in chosen):
            # Thaw every victim (a failed one may be half frozen) and clear the records; retry later.
            self.thaw(host, [(v.row, "preempt abandoned: a freeze failed") for v in chosen])
            self.failed[host.name] = now + self.cfg("preempt_retry_s", 300)
            return None, "preempt: a freeze failed (see events); retrying later"
        group = fits(task, host, trial, memory)
        for victim in chosen:
            self.frozen.setdefault(host.name, []).append((victim.priority, victim.task, victim.group, victim.key))
        if group is None or not self.d.launch(row, task, host, group):
            return None, "preempt: froze tasks but the launch did not start; they thaw next pass"
        return (host, group), None

    # ------------------------------------------------------------------ freeze and thaw
    def freeze(self, host, victims, by, reason):
        """Record first, then freeze: a crash in between leaves a recorded freeze that startup
        re-asserts, never an unrecorded frozen task."""
        now = self.d.clock()
        for victim in victims:
            live = live_of(self.d.store.one("SELECT live FROM tasks WHERE job=? AND name=?", *victim.key))
            live["frozen"] = dict(at=now, by=list(by), reason=reason)
            self.d.store.update("tasks", dict(job=victim.key[0], name=victim.key[1]), live=json.dumps(live))
        try:
            results = self.d.launchers[host.name].freeze([(v.row["unit"], self.d.lab_dir(v.row)) for v in victims])
        except Exception as error:  # noqa: BLE001 - a failed freeze never crashes the loop
            self.d.log(f"freeze on {host.name}: {error}")
            results = {}
        out = {}
        for victim in victims:
            ok = bool(results.get(victim.row["unit"]))
            out[victim.key] = ok
            if ok:
                self.d.events.emit("task-frozen", job=victim.key[0], task=victim.key[1], host=host.name,
                                   by_job=by[0], by_task=by[1], priority=victim.priority, reason=reason)
            else:
                self.d.events.emit("freeze-failed", job=victim.key[0], task=victim.key[1], host=host.name,
                                   by_job=by[0], by_task=by[1])
        return out

    def thaw(self, host, items):
        """items: [(row, reason)]. Thaw first, then clear the record; a failed thaw keeps the
        record and is retried on the next pass."""
        items = [(row, reason) for row, reason in items if row["unit"]]
        if not items:
            return {}
        try:
            results = self.d.launchers[host.name].thaw([(row["unit"], self.d.lab_dir(row)) for row, _ in items])
        except Exception as error:  # noqa: BLE001
            self.d.log(f"thaw on {host.name}: {error}")
            results = {}
        now = self.d.clock()
        out = {}
        for row, reason in items:
            ok = bool(results.get(row["unit"]))
            out[(row["job"], row["name"])] = ok
            if not ok:
                self.d.events.emit("thaw-failed", job=row["job"], task=row["name"], host=host.name, reason=reason)
                continue
            current = self.d.store.one("SELECT live FROM tasks WHERE job=? AND name=?", row["job"], row["name"])
            live = live_of(current) if current else {}
            info = live.pop("frozen", None)
            seconds = max(0.0, now - info["at"]) if info else 0.0
            live["frozen_s"] = float(live.get("frozen_s", 0) or 0) + seconds
            if "since" in live:
                live["since"] += seconds  # the stall timer did not run while frozen
            if current:
                self.d.store.update("tasks", dict(job=row["job"], name=row["name"]), live=json.dumps(live))
            self.d.events.emit("task-thawed", job=row["job"], task=row["name"], host=host.name, reason=reason,
                               frozen_s=round(seconds, 1), by_job=(info or {}).get("by", [None])[0])
        return out

    def thaw_pass(self, usage_of):
        """Thaw frozen tasks in priority order (then the longest frozen first) when they fit again:
        real capacity, external load included, while the task that froze them still runs; labd's
        own tasks only once it has ended (a frozen task is a paused running task). A task frozen
        for [lab] max_freeze_h in all thaws regardless, and the job that froze it is told."""
        now = self.d.clock()
        rows = [row for row in self.running() if frozen_info(row)]
        if not rows:
            return
        real = usage_of()
        tasks = {}
        for row in rows:
            task = Task.from_dict(json.loads(row["spec"]))
            tasks[row["job"], row["name"]] = task
            if row["host"] in real:
                real[row["host"]].release(task, row["grp"])
        rows.sort(key=lambda r: (-self.priority(r, tasks[r["job"], r["name"]]), frozen_info(r)["at"]))
        plan, expired = {}, {}
        for row in rows:
            host = self.d.host(row["host"])
            if host is None or not host.up or row["host"] not in real:
                continue
            task = tasks[row["job"], row["name"]]
            info = frozen_info(row)
            claimed = self.active(info.get("by"))
            if frozen_seconds(row, now) >= self.max_freeze_s:
                reason = f"max freeze: frozen {frozen_seconds(row, now) / 3600:.1f} h ([lab] max_freeze_h)"
                expired[row["job"], row["name"]] = (info.get("by") or [None, None], reason)
            else:
                external = host.external_threads if (host.external_load and claimed) else 0
                if not refits(task, host, real[row["host"]], row["grp"], external):
                    continue
                reason = "capacity returned" if claimed else "the preempting task ended"
            real[row["host"]].add(task, row["grp"], mem=False)
            plan.setdefault(row["host"], []).append((row, reason))
        for name, items in plan.items():
            results = self.thaw(self.d.host(name), items)
            for key, (by, reason) in expired.items():
                if results.get(key):  # tell the job that froze it (`lab wait --any-new` wakes on this)
                    self.d.events.emit("preempt-expired", job=by[0], task=by[1], victim_job=key[0],
                                       victim_task=key[1], host=name, reason=reason)

    def reconcile(self):
        """At daemon start: re-assert every recorded freeze and thaw every other running task, so
        no task is left frozen without a record (a crash between a thaw and its record, or any
        freeze labd did not record). Thawing a running task is a no-op."""
        by_host = {}
        for row in self.running():
            if row["unit"]:
                by_host.setdefault(row["host"], []).append(row)
        for name, rows in by_host.items():
            host = self.d.host(name)
            launcher = self.d.launchers.get(name)
            if host is None or not host.up or host.kind == "ec2" or launcher is None or not hasattr(launcher, "freeze"):
                continue
            frozen = [r for r in rows if frozen_info(r)]
            others = [r for r in rows if not frozen_info(r)]
            try:
                if frozen:
                    results = launcher.freeze([(r["unit"], self.d.lab_dir(r)) for r in frozen])
                    for row in frozen:
                        if not results.get(row["unit"]):
                            self.d.events.emit("freeze-failed", job=row["job"], task=row["name"], host=name,
                                               reason="startup re-assert")
                if others:
                    launcher.thaw([(r["unit"], self.d.lab_dir(r)) for r in others])
            except Exception as error:  # noqa: BLE001
                self.d.log(f"freeze reconcile on {name}: {error}")
            if frozen:
                self.d.events.emit("frozen-reconciled", host=name, tasks=[f"{r['job']}/{r['name']}" for r in frozen])
