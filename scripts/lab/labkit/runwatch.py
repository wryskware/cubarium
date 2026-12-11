"""LAB-OVERRUN (2026-12-07): labd notices a RUNNING task that has overrun, gone idle or already failed a test.

The owner, 2026-12-07: "thats exactly what i mean abotu jobs breaking and the agents dont bother to check.
theres been like zero activity on the 5090 gpu for a while now. so its just sitting there broken and
consuming slots". A whole-workspace nextest run held the RTX 5090 alone for 1.6 h with the card at 0 %, one
test already FAILED; `lab status` printed "OVERRUN" and nothing else happened. labkit/stuck.py watches a
PENDING task; this module watches a running one, the same way: bookkeeping after each schedule pass
(Daemon.schedule), each task on its own (a failure is logged and skipped), every level kept in the task
row's `live` JSON and written before its event, so a daemon restart repeats none. A launch rewrites `live`,
so each attempt starts afresh.

Events in events.jsonl (`lab wait --job` returns on each, exit 3, as on `stuck`):

  overrun      {"job","task","host","ran_s","expected_s","level","basis"}: the task has run (frozen time
               left out) past its expected time times each of [lab] overrun_factors (default 2, 5), never
               before [lab] overrun_min_min (default 20) minutes. Expected: the learned high bound where
               labd has one (the figure `lab status` prints as "past learned high", or a simulation's
               "bound"; basis "learned high" / "bound"), else est_h (basis "est_h"). live: overrun_level.
  idle         {"job","task","host","idle_s","level","what"} for each of [lab] idle_after_min (default
               15, 60) a task stays idle:
               what = "cpu": its unit (and the scopes it started) used under [lab] idle_cpu_fraction
               (default 0.05) of one core, measured over windows of at least CPU_WINDOW_S from the
               cgroup CPU times labd already reads each pass for outside load (Daemon.note_unit_cpu).
               On another host the figure is the task's process tree's CPU time, which its wrapper
               writes every 30 s (taskwrap.py CPU_FILE) and the poll reads (Daemon.remote_cpu); a
               task whose wrapper waits for a shared target or a tree reads idle there too (its
               `wrapper_wait` note says for what). A task with a card is not
               CPU-idle while its card reads busy (a GPU-bound task waits on its card, not the CPU).
               what = "gpu": a task holding its card alone, the card's whole utilisation under
               gpuguard.UTIL_IDLE_PCT (5 %) in every in-use probe reading since (GpuGuard.record_use;
               NVIDIA cards, local and ssh). A reading missing, failed, stale (over READING_MAX_S) or
               from before the task started is unknown and ends the streak: no event on a guess.
               live: idle = {what: {since, level}} while a streak has crossed a threshold; cpu_mark =
               [when, usec, idle since or null], the start of the current CPU window.
  test-failed  {"job","task","first"} once, for a cargo-test task whose log (its stdout.log and
               stderr.log, a remote task's as mirrored home) shows a failed test while it runs: a line
               starting with FAIL (nextest), "... FAILED" or "test result: FAILED" (libtest). Only the
               new part of each log is read, at most LOG_CHUNK bytes a pass. live: test_failed (the
               line), log_at = {path: offset read to}.

Cost: one query of the running tasks a pass; a task is examined at most every CHECK_S seconds (no
subprocess, no probe: the figures come from what the daemon already measures; the learned estimate and
the log tail are bounded reads).
"""

import json
import math
import os
from pathlib import Path
import re

from .core import Task, gpu_lane, gpu_vendor
from .gpuguard import UTIL_IDLE_PCT
from .learn import for_task_row, task_out
from .preempt import frozen_info, frozen_seconds

OVERRUN_FACTORS = (2, 5)     # [lab] overrun_factors
OVERRUN_MIN_MIN = 20         # [lab] overrun_min_min
IDLE_CPU_FRACTION = 0.05     # [lab] idle_cpu_fraction: of one core
IDLE_AFTER_MIN = (15, 60)    # [lab] idle_after_min
CHECK_S = 30                 # a task is examined at most this often
CPU_WINDOW_S = 60            # the shortest CPU window judged
READING_MAX_S = 120          # an older CPU or card reading is unknown
LOG_CHUNK = 1 << 20          # bytes of one log read in one pass
LOG_BEHIND = 4 * LOG_CHUNK   # further behind than this: only the newest chunk is read
FAILED = re.compile(r"^\s*FAIL\b|\.\.\. FAILED\s*$|^\s*test result: FAILED\b")
ANSI = re.compile(r"\x1b\[[0-9;]*[A-Za-z]")


def levels(value, default):
    """Positive finite numbers, ascending, from a [lab] list (or one number); the default when unreadable."""
    try:
        items = value if isinstance(value, (list, tuple)) else [value]
        found = sorted({float(v) for v in items if math.isfinite(float(v)) and float(v) > 0})
    except (TypeError, ValueError):
        found = sorted(float(v) for v in default)
    return found


def number(value):
    return isinstance(value, (int, float)) and not isinstance(value, bool) and math.isfinite(value)


def failed_line(data):
    """The first failed-test line in `data` (complete lines, bytes), or None."""
    for line in data.decode(errors="replace").splitlines():
        line = ANSI.sub("", line)
        if FAILED.search(line):
            return line.strip()[:300]
    return None


class RunWatch:
    """Daemon.schedule's end-of-pass bookkeeping for running tasks (the module docstring)."""

    def __init__(self, daemon):
        self.d = daemon
        self.next_check = {}   # (job, name, started) -> when the task is next examined

    def get(self, key, default):
        return self.d.inv.get(key, default)

    def pass_end(self):
        try:
            rows = self.d.store.q(
                "SELECT t.*, j.spec AS js, j.kind AS jk, j.out AS jout FROM tasks t JOIN jobs j ON t.job=j.id "
                "WHERE t.state='running'")
        except Exception as error:  # noqa: BLE001 - bookkeeping never stops scheduling
            self.d.log(f"run watch: {type(error).__name__}: {error}")
            return
        now = self.d.clock()
        seen = set()
        for row in rows:
            key = (row["job"], row["name"], row["started"])
            seen.add(key)
            if now < self.next_check.get(key, -math.inf):
                continue
            self.next_check[key] = now + CHECK_S
            try:
                self.track(row, now)
            except Exception as error:  # noqa: BLE001
                self.d.log(f"run watch {row['job']}/{row['name']}: {type(error).__name__}: {error}")
        for gone in set(self.next_check) - seen:
            del self.next_check[gone]

    def track(self, row, now):
        live = json.loads(row["live"] or "{}")
        if not isinstance(live, dict):
            return
        before = json.dumps(live, sort_keys=True)
        task = Task.from_dict(json.loads(row["spec"]))
        events = []
        for step in (self.overrun, self.idle, self.test_failed):
            try:
                events += step(row, task, live, now)
            except Exception as error:  # noqa: BLE001 - one check failing leaves the others
                self.d.log(f"run watch {row['job']}/{row['name']} {step.__name__}: {type(error).__name__}: {error}")
        if json.dumps(live, sort_keys=True) != before:
            # Written before the events: a restart never repeats one. Re-read so a field another writer
            # set meanwhile is kept; only this module's keys are replaced.
            current = self.d.store.one("SELECT live, started, state FROM tasks WHERE job=? AND name=?",
                                       row["job"], row["name"])
            if not current or current["state"] != "running" or current["started"] != row["started"]:
                return
            stored = json.loads(current["live"] or "{}")
            stored = stored if isinstance(stored, dict) else {}
            for name in ("overrun_level", "idle", "cpu_mark", "test_failed", "log_at"):
                if name in live:
                    stored[name] = live[name]
                else:
                    stored.pop(name, None)
            self.d.store.update("tasks", dict(job=row["job"], name=row["name"]), live=json.dumps(stored))
        for event, fields in events:
            self.d.events.emit(event, job=row["job"], task=row["name"], **fields)

    # ---- overrun
    def overrun(self, row, task, live, now):
        if not number(row["started"]):
            return []
        ran = now - row["started"] - frozen_seconds(row, now)
        if ran < float(self.get("overrun_min_min", OVERRUN_MIN_MIN)) * 60:
            return []
        factors = levels(self.get("overrun_factors", OVERRUN_FACTORS), OVERRUN_FACTORS)
        if not factors:
            return []
        level = int(live.get("overrun_level") or 0)
        if level >= len(factors):
            return []
        estimate = for_task_row(self.d.learner, self.d.store, row, task)
        if estimate.overrun_h is not None and estimate.overrun_h > 0:
            expected, basis = estimate.overrun_h * 3600, "bound" if estimate.bound_h is not None else "learned high"
        elif number(task.est_h) and task.est_h > 0:
            expected, basis = task.est_h * 3600, "est_h"
        else:
            return []
        crossed = sum(1 for factor in factors if ran >= factor * expected)
        if crossed <= level:
            return []
        live["overrun_level"] = crossed
        return [("overrun", dict(host=row["host"], ran_s=int(ran), expected_s=int(expected), level=k, basis=basis))
                for k in range(level + 1, crossed + 1)]

    # ---- idle
    def card_reading(self, row, task, now):
        """(utilisation streak start, high since) of the task's card from the in-use probe, or None when
        not known now (no NVIDIA reading, failed, stale or from before the task started)."""
        lane = gpu_lane(task.gpu)
        if not lane:
            return None
        try:
            if gpu_vendor(lane) != "nvidia":
                return None
        except KeyError:
            return None
        state = getattr(self.d.gpu, "use", {}).get((row["host"], lane)) or {}
        at, since = state.get("at"), state.get("util_since")
        if state.get("error") or not number(at) or not number(since) or state.get("util") is None \
                or now - at > READING_MAX_S:
            return None
        return state

    def idle(self, row, task, live, now):
        thresholds = levels(self.get("idle_after_min", IDLE_AFTER_MIN), IDLE_AFTER_MIN)
        streaks = dict(live.get("idle") or {})
        events = []
        frozen = bool(frozen_info(row))
        card = self.card_reading(row, task, now) if task.gpu else None
        card_busy = card is not None and card["util"] >= UTIL_IDLE_PCT
        # GPU: an exclusive holder's card idle in every reading since `since`.
        gpu_since = None
        if task.gpu and not task.gpu_share and card is not None and not card_busy and not frozen \
                and number(row["started"]) and card["at"] >= row["started"]:
            gpu_since = max(card["util_since"], row["started"], card.get("util_high_at") or -math.inf)
        events += self.streak("gpu", gpu_since, streaks, thresholds, row, now)
        # CPU: the unit's CPU time over windows of at least CPU_WINDOW_S.
        cpu_since = self.cpu_idle_since(row, live, now, frozen, card_busy)
        events += self.streak("cpu", cpu_since, streaks, thresholds, row, now)
        if streaks:
            live["idle"] = streaks
        else:
            live.pop("idle", None)
        return events

    def cpu_idle_since(self, row, live, now, frozen, card_busy):
        """When the task's current CPU-idle streak began, or None (busy, unknown or frozen). Moves
        live cpu_mark on once a window of CPU_WINDOW_S has passed."""
        host = self.d.host(row["host"])
        mark = live.get("cpu_mark")
        mark = mark if isinstance(mark, list) and len(mark) == 3 and number(mark[0]) and number(mark[1]) else None
        usec = reading = None
        if host is not None and host.kind == "local":
            reading = getattr(self.d, "unit_cpu", None)
            usec = reading[1].get(row["unit"]) if reading and row["unit"] else None
        elif host is not None and row["unit"]:
            # Another host: the task's process tree's CPU from taskwrap's cpu.json, read by the poll.
            remote = (getattr(self.d, "remote_cpu", None) or {}).get(row["unit"])
            if remote is not None:
                reading, usec = remote, remote[1]
        if frozen or reading is None or now - reading[0] > READING_MAX_S:
            usec = None
        if usec is None or (number(row["started"]) and reading[0] < row["started"]):
            live.pop("cpu_mark", None)   # unknown: the streak ends, nothing is guessed
            return None
        at = reading[0]
        if mark is None or usec < mark[1]:
            live["cpu_mark"] = [at, usec, None]
            return None
        idle_since = mark[2] if number(mark[2]) else None
        if at - mark[0] >= CPU_WINDOW_S:
            rate = (usec - mark[1]) / 1e6 / (at - mark[0])
            fraction = float(self.get("idle_cpu_fraction", IDLE_CPU_FRACTION))
            idle = rate < fraction and not card_busy
            idle_since = (idle_since if idle_since is not None else mark[0]) if idle else None
            live["cpu_mark"] = [at, usec, idle_since]
        elif card_busy and idle_since is not None:
            idle_since = None
            live["cpu_mark"] = [mark[0], mark[1], None]
        return idle_since

    def streak(self, what, since, streaks, thresholds, row, now):
        """Fold one kind of idle streak into `streaks` ({what: {since, level}}); the events it crossed."""
        entry = streaks.get(what)
        if since is None:
            streaks.pop(what, None)   # a streak that ends starts its levels again
            return []
        idle_s = now - since
        crossed = sum(1 for minutes in thresholds if idle_s >= minutes * 60)
        level = int(entry.get("level") or 0) if isinstance(entry, dict) else 0
        if crossed <= level:
            return []
        streaks[what] = dict(since=since, level=crossed)
        return [("idle", dict(host=row["host"], idle_s=int(idle_s), level=k, what=what))
                for k in range(level + 1, crossed + 1)]

    # ---- test-failed
    def test_failed(self, row, task, live, now):
        if live.get("test_failed") or (task.meta.get("kind") or row["jk"]) != "cargo-test":
            return []
        out = task_out(task, row["jout"])
        known = live.get("log_at")
        fresh = not isinstance(known, dict)
        known = {} if fresh else dict(known)
        first = None
        for path in (out / "stdout.log", out / "stderr.log"):
            try:
                size = path.stat().st_size
            except OSError:
                continue
            offset = known.get(str(path))
            if not number(offset):
                # A log this attempt has not read yet: an earlier attempt's text (taskwrap appends) is
                # skipped when the attempt is first seen, else (the file appeared since) all of it.
                offset = size if fresh else 0
                known[str(path)] = offset
            if size < offset:
                offset = 0   # truncated or replaced
            if size == offset:
                continue
            if size - offset > LOG_BEHIND:
                offset = size - LOG_CHUNK
            with path.open("rb") as stream:
                stream.seek(offset)
                data = stream.read(LOG_CHUNK)
            end = data.rfind(b"\n") + 1
            if not end:
                continue
            known[str(path)] = offset + end
            first = first or failed_line(data[:end])
        live["log_at"] = known
        if first is None:
            return []
        live["test_failed"] = first
        return [("test-failed", dict(first=first))]
