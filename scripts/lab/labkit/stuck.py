"""LAB-SCHED (2026-12-07): each waiting task's wait clock, the `stuck` alarm and safe widening.

Audits of 2026-12-07 found tasks waiting for hours with nothing in labd noticing (no deadline, no
alarm, no widening) and some with no reason at all. After each schedule pass (Daemon.schedule) every
pending task of a running job whose dependencies are done keeps, in its row's `live` JSON:

  waiting_since  epoch seconds it became eligible to run (dependencies done; a launch rewrites
                 `live`, so a requeued task starts a new clock)
  stuck_level    how many of the [lab] stuck_after_min thresholds (minutes, default 30, 120, 360)
                 it has crossed; a timing task counts only thresholds of 120 min and above
  confined       what keeps it to fewer hosts or cards than labd has (absent when nothing does)

A task crossing a threshold gets one `stuck` event in events.jsonl per threshold:
  {"event": "stuck", "job", "task", "waited_s", "level", "reason", "could_run_on", "blocked_by"}
`could_run_on`: the hosts with room now that the task could use if its confinement or pin were
lifted. The level is written before the event, so a restart never repeats one.

At the first threshold labd widens what it safely can (event `widened`), for tasks that are not
timing, not same_host, not tied to this machine (local_only, local files, a hidden window) and whose
job did not say `confine = "allow"` with a `why`: a named card becomes any card (the any-card path,
labkit/gpuguard.py), and a `hosts` pin is dropped when another host meets the task's needs and has
room now. A task labd cannot widen raises only `stuck`, naming what confines it (the paths, for
local files).

Nothing here may stop a scheduling pass: each task's bookkeeping runs on its own, and a failure is
logged and skipped.
"""

from dataclasses import replace
import json
import math

from .core import Task, gpu_lane, remote_lane
from .gpuguard import DEFAULT_VRAM_GB, FALLBACK_FROM, FALLBACK_LANES, LANE_VRAM_GB, in_timing_job, never_there
from .hosts import allowed, could_ever_fit, fits, local_need, same_host

STUCK_AFTER_MIN = (30, 120, 360)   # [lab] stuck_after_min
TIMING_MIN = 120                   # a timing task's thresholds start here
CARD_LANES = (FALLBACK_FROM,) + FALLBACK_LANES   # the cards the any-card path places on
SELECTORS = ("MESA_VK_DEVICE_SELECT", "CUBARIUM_TEST_GPU_LANE")


def thresholds(value, timing):
    """The thresholds (minutes, ascending) for a task; an empty list switches the alarm off."""
    try:
        items = value if isinstance(value, (list, tuple)) else [value]
        minutes = sorted({float(v) for v in items if math.isfinite(float(v)) and float(v) > 0})
    except (TypeError, ValueError):
        minutes = list(STUCK_AFTER_MIN)
    return [m for m in minutes if not timing or m >= TIMING_MIN]


def any_card_task(task):
    """`task` asking for any card instead of the one it names (selectors set for that card dropped)."""
    if not isinstance(task.gpu, str):
        return task
    env = {k: v for k, v in task.env.items() if k not in SELECTORS}
    return replace(task, gpu=True, env=env)


def may_widen(task, job_spec):
    """Whether labd may lift the task's named card or host pin (module docstring; also the VRAM
    watchdog requeue, Daemon.watchdog_requeue): not a timing, not same_host, not tied to this machine,
    not a later phase pinned to its first phase's host, not a job confined with a stated why."""
    if in_timing_job(task, job_spec) or same_host(task, job_spec) or local_need(task):
        return False
    if job_spec.get("confine") == "allow" and str(job_spec.get("why") or "").strip():
        return False
    return not (task.meta.get("timing_for") or task.meta.get("prebuild") or task.meta.get("prebuild_for"))


def widens_card(task):
    """The task names one of labd's cards and did not opt out of moving (`gpu_fallback = false`)."""
    return isinstance(task.gpu, str) and task.gpu in CARD_LANES and bool(task.gpu_fallback)


def unconfined(task):
    """The task with its confinement lifted: no host pin, no local need, any card."""
    meta = {k: v for k, v in task.meta.items() if k not in ("local_inputs",)}
    return replace(any_card_task(task), hosts=None, local_only=False, hidden=False, meta=meta)


def confinement(task, job_spec):
    """What keeps the task to fewer hosts or cards than labd has, as short texts (no file reads)."""
    parts = []
    need = local_need(task)
    if need:
        parts.append(need)
    if task.hosts:
        parts.append("hosts = " + ", ".join(task.hosts))
    if isinstance(task.gpu, str):
        parts.append(f"names the {task.gpu} card")
    if in_timing_job(task, job_spec):
        parts.append("a timing job")
    elif same_host(task, job_spec):
        parts.append("same_host")
    if task.meta.get("timing_for") or task.meta.get("prebuild"):
        parts.append("a later phase pinned to its first phase's host")
    return parts


def confined_paths(task):
    """The local paths that tie a task to this machine (a tree job's stray paths, else argv and cwd)."""
    stray = (task.meta.get("portable") or {}).get("stray") or []
    if stray:
        return list(stray)[:6]
    found = []
    if task.cwd and "{" not in task.cwd:
        found.append(f"cwd {task.cwd}")
    try:
        from .kinds.command import local_paths
        found += local_paths(task.argv, task.cwd, task.files or {})
    except Exception:  # noqa: BLE001 - only a note
        pass
    return list(dict.fromkeys(found))[:6]


def card_probe(task, lane, default_vram):
    """The task as `lane` would run it, for a room check; None when its budget can never fit there."""
    if gpu_lane(task.gpu) == lane:
        return task
    if task.gpu is not True:
        return None
    budget = task.vram_gb or default_vram
    if lane in LANE_VRAM_GB and budget + 3 > LANE_VRAM_GB[lane]:
        return None
    if lane == FALLBACK_FROM:
        return replace(task, gpu=lane)
    env = {k: v for k, v in task.env.items() if k not in SELECTORS}
    return replace(task, gpu=lane, gpu_share=remote_lane(lane), vram_gb=budget, env=env)


def room_on(daemon, task, host, usage, live_mem):
    """Could `task` start on `host` now (threads, memory, L3 room and, for a GPU task, a card that is
    open: no labd task holding it, not in use outside labd)? Cheap: no probe runs."""
    if not host.up or not host.enabled or host.kind == "ec2":
        return False
    if host.kind != "local" and daemon.backing_off(host.name):
        return False
    memory = live_mem if host.kind == "local" else None
    if not task.gpu:
        return fits(task, host, usage[host.name], memory) is not None
    default = float(daemon.inv.get("gpu_default_vram_gb", DEFAULT_VRAM_GB))
    for lane in host.gpu_names:
        if task.gpu is True and lane not in CARD_LANES:
            continue
        probe = card_probe(task, lane, default)
        if probe is None or not could_ever_fit(probe, host):
            continue
        if lane == "5080" and probe is not task and not daemon.gpu.allow_5080():
            continue
        if daemon.gpu.in_use(host.name, lane):
            continue
        if fits(probe, host, usage[host.name], memory) is not None:
            return True
    return False


def no_host_reason(daemon, task):
    """Why no host can take the task now, host by host, for a wait that would otherwise say nothing
    (a pinned host that is down, a host the task can never fit)."""
    parts = []
    for host in daemon.hosts():
        if not allowed(task, host) and not task.hosts:
            continue
        if task.hosts and not (host.name in task.hosts or host.kind in task.hosts):
            continue
        if not host.enabled:
            parts.append(f"{host.name} is disabled")
        elif not host.up:
            parts.append(f"{host.name} is down")
        elif host.kind != "local" and daemon.backing_off(host.name):
            parts.append(f"{host.name} is backing off after transport failures")
        elif not could_ever_fit(task, host):
            parts.append(never_there(task, host))
        else:
            parts.append(f"{host.name} cannot take it in this phase")
    if task.hosts:
        head = f"waiting for its pinned host{'s' if len(task.hosts) > 1 else ''} ({', '.join(task.hosts)})"
    else:
        head = "waiting: no host can take it now"
    return head + (": " + "; ".join(parts) if parts else "")


def number(value):
    return isinstance(value, (int, float)) and not isinstance(value, bool) and math.isfinite(value)


class WaitClock:
    """Daemon.schedule's end-of-pass bookkeeping (the module docstring)."""

    def __init__(self, daemon):
        self.d = daemon

    def pass_end(self, usage, live_mem, busy):
        """After a pass: `usage` and `live_mem` as the pass left them; `busy`: (job, name) of tasks
        that are starting (staging, an EC2 claim), whose clocks are left alone."""
        try:
            rows = self.d.store.q(
                "SELECT t.job, t.name, t.reason, t.live, t.spec, j.spec AS js FROM tasks t JOIN jobs j "
                "ON t.job=j.id WHERE t.state='pending' AND j.state='running'")
        except Exception as error:  # noqa: BLE001 - bookkeeping never stops scheduling
            self.d.log(f"wait clock: {type(error).__name__}: {error}")
            return
        now = self.d.clock()
        for row in rows:
            try:
                self.track(row, now, usage, live_mem, busy)
            except Exception as error:  # noqa: BLE001
                self.d.log(f"wait clock {row['job']}/{row['name']}: {type(error).__name__}: {error}")

    def write(self, row, live):
        self.d.store.update("tasks", dict(job=row["job"], name=row["name"]), live=json.dumps(live))

    def track(self, row, now, usage, live_mem, busy):
        key = (row["job"], row["name"])
        reason = row["reason"] or ""
        if key in busy or reason.startswith("start uncertain:"):
            return
        live = json.loads(row["live"] or "{}")
        if not isinstance(live, dict):
            live = {}
        job_spec = json.loads(row["js"] or "{}")
        # Not eligible: its dependencies run, or the owner paused it. The clock starts when it is.
        if key in self.d.history.dep_wait or job_spec.get("paused"):
            if any(k in live for k in ("waiting_since", "stuck_level", "confined")):
                for k in ("waiting_since", "stuck_level", "confined"):
                    live.pop(k, None)
                self.write(row, live)
            return
        since = live.get("waiting_since")
        first = thresholds(self.d.inv.get("stuck_after_min", STUCK_AFTER_MIN), False)
        if number(since) and reason.strip() and (not first or now - since < first[0] * 60):
            return   # the common case, every pass: nothing to do, nothing parsed
        task = Task.from_dict(json.loads(row["spec"]))
        if not reason.strip():
            # Every pending task says why: a path that set nothing gets the hosts' own reasons.
            reason = no_host_reason(self.d, task)
            self.d.store.update("tasks", dict(job=row["job"], name=row["name"]), reason=reason)
        if not number(since):
            live.update(waiting_since=now, stuck_level=0)
            parts = confinement(task, job_spec)
            if parts:
                live["confined"] = "; ".join(parts)
            self.write(row, live)
            return
        timing = in_timing_job(task, job_spec)
        steps = thresholds(self.d.inv.get("stuck_after_min", STUCK_AFTER_MIN), timing)
        level = int(live.get("stuck_level") or 0)
        waited = now - since
        crossed = sum(1 for minutes in steps if waited >= minutes * 60)
        if crossed <= level:
            return
        what, widened = None, None
        if level == 0:
            try:
                what, widened = self.widen(row, task, job_spec, usage, live_mem)
            except Exception as error:  # noqa: BLE001 - not widened; the alarm still goes out
                self.d.log(f"widen {row['job']}/{row['name']}: {type(error).__name__}: {error}")
        live["stuck_level"] = crossed
        if widened is not None:
            parts = confinement(widened, job_spec)
            if parts:
                live["confined"] = "; ".join(parts)
            else:
                live.pop("confined", None)
        self.write(row, live)   # before the events: a restart never repeats one
        if what:
            self.d.events.emit("widened", job=row["job"], task=row["name"], what="; ".join(what))
        parts = confinement(task, job_spec)
        blocked = "; ".join(parts) if parts else reason.split(";")[0].strip()
        if parts and local_need(task) == "local files its argv or cwd names":
            paths = confined_paths(task)
            if paths:
                blocked += " (" + ", ".join(paths) + ")"
        try:
            free = unconfined(task)
            could = [h.name for h in self.d.hosts() if room_on(self.d, free, h, usage, live_mem)]
        except Exception as error:  # noqa: BLE001 - the event goes out without it
            self.d.log(f"could_run_on {row['job']}/{row['name']}: {type(error).__name__}: {error}")
            could = []
        for k in range(level + 1, crossed + 1):
            if k == 1 and what:
                continue   # widened instead: the next threshold says whether that was enough
            self.d.events.emit("stuck", job=row["job"], task=row["name"], waited_s=int(waited), level=k,
                               reason=reason, could_run_on=could, blocked_by=blocked)

    def widen(self, row, task, job_spec, usage, live_mem):
        """Lift a named card and a host pin where that is safe (module docstring): (what changed, the
        widened task), or (None, None). The task row's spec is rewritten; the next pass places it."""
        if not may_widen(task, job_spec):
            return None, None
        new, what = task, []
        if widens_card(task):
            new = any_card_task(new)
            what.append(f"the {task.gpu} card it named became any card")
        if new.hosts:
            free = replace(new, hosts=None)
            others = [h.name for h in self.d.hosts() if h.name not in new.hosts and h.kind not in new.hosts
                      and room_on(self.d, free, h, usage, live_mem)]
            if others:
                what.append(f"its hosts pin ({', '.join(new.hosts)}) was dropped: {others[0]} has room now")
                new = free
        if not what:
            return None, None
        new = replace(new, meta=dict(new.meta, widened=what))
        Task.from_dict(new.to_dict())   # still a valid task (raises: logged, nothing written)
        self.d.store.update("tasks", dict(job=row["job"], name=row["name"]), spec=json.dumps(new.to_dict()))
        return what, new
