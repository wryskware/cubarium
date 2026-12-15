"""labd: ingest specs, plan, resolve inputs, preflight, place, launch, reconcile, finish.

The loop is single-threaded except for preflights, host probes and stop hooks (thread pool)
and transfers: remote launch uploads (staging) and output mirrors run in transfer workers,
which hand their results back through a queue the loop drains (labkit/transfer.py). Only the
loop writes the store. All state lives in sqlite plus each job's output dir, so the daemon can
stop and restart at any point; a stage in flight is in memory only, so its task is still
`pending` after a restart and stages again. Tasks are separate systemd units and keep running
while it is down; on start the first poll reconciles them from their rc.json files and unit states.
"""

from concurrent.futures import ThreadPoolExecutor
from dataclasses import dataclass, replace
import datetime
import fcntl
import glob
import hashlib
import json
import math
import errno
import os
from pathlib import Path
import queue
import re
import shlex
import shutil
import signal
import subprocess
import sys
import tempfile
import time
import traceback

from .core import Abort, Context, Job, Spawn, SpecError, Task, TaskView, load_kinds, GPU_DEVICES, gpu_adapter, gpu_lane, validate_gpu
from .core import asked_threads, gpu_device_id, gpu_vendor
from .hosts import (Host, Inventory, Usage, allowed, could_ever_fit, late_reservations, misfit, needs_label, same_host, same_host_bind, event_group, fits, gpu_lane_ok, gpu_waiting, idle_overcommit_fit,
                    instance_groups, launch_argv, placements, mem_available_gb, placement_cpus, prefers_local, cpu_host_order, quick_timeout_h,
                    RELEASE_FILE, parse_released, read_released, released_indices, task_toolchain, timing_host_ok,
                    quiet_task, threads_hard, timing_task, toolchain_note, unprobed_benefit)
from . import hostos
from . import reserve
from . import toolchain
from .launch import LAUNCHERS, LocalTransport, SshTransport, systemd_user_works, write_file
from .preempt import Preemption, frozen_info, frozen_seconds, operator_end, own_threads, paused_info
from .store import TERMINAL, Events, Store, atomic_write, new_id, read_events
from . import budget
from .kinds.command import FILES_DIR
from .ec2 import Ec2Pool, estimate
from .evict import Evictions
from .gpuguard import GpuGuard, any_card, apply_spec, in_timing_job, moved_note, task_signals, unmoved_task
from .history import History
from .runwatch import RunWatch
from .stuck import WaitClock, any_card_task, may_widen, no_host_reason, widens_card
from .kinds.cargo_test import resume_skip
from .learn import Learner, booked_threads, task_out
from . import providers
from . import transfer
from .stops import band_decisions, evaluate, run_hook, validate_rules

ACTIVE = ("submitted", "inputs", "preflight", "running", "aborting")
QUICK_LIMIT = "exceeded the quick limit"
QUICK_SLACK_S = 5    # an end this close to the cap counts as the cap (systemd RuntimeMaxSec vs our tick)
UNCERTAIN_START = "start uncertain:"
VRAM_WATCHDOG = "VRAM watchdog:"   # a lane's free-VRAM watchdog stopped the task (labkit/gpuguard.py, taskwrap.py)
WATCHDOG_REQUEUES = 2   # [lab] watchdog_requeues: automatic requeues of one task after VRAM watchdog stops


def watchdog_retry(task, job_spec, out, kind=None):
    """A task a VRAM watchdog stopped, made ready to run again (Daemon.revive by hand, and
    Daemon.watchdog_requeue by itself): back on its own request if labd had moved it, a card it named
    widened to any card where labd may widen it (labkit/stuck.py may_widen, any_card_task: the same
    widening as a stuck task's), and a cargo-test nextest run leaving out the tests its log shows
    passed (`resume_skip`; `kind`: the job's, for a task planned before kinds marked their tasks).
    Returns (task, notes): what changed, as short texts."""
    notes = []
    if kind:
        task.meta.setdefault("kind", kind)
    if task.meta.get("gpu_moved"):
        task = unmoved_task(task)
    task.meta.pop("gpu_given", None)
    left_out = resume_skip(task, out)
    if left_out:
        notes.append(f"{left_out} tests that passed are left out")
    if widens_card(task) and may_widen(task, job_spec):
        named = task.gpu
        task = any_card_task(task)
        what = f"the {named} card it named became any card"
        task.meta["widened"] = [*(task.meta.get("widened") or []), what]
        notes.append(what)
    return task, notes


def quick_limit_reason(task, elapsed_s):
    return (f"{QUICK_LIMIT}: ran {elapsed_s / 60:.1f} min against a {task.timeout_h * 60:g} min cap "
            f"([lab] quick_timeout_min or the task's timeout_h); this was not a quick task, "
            f"resubmit it without quick")


def wait_cause(cause, owners):
    """The suffix a reserved thread wait's reason carries after `(reserved)`: `: host full`,
    `: no room in one L3 group`, or `: behind a reservation for JOB/TASK` (`(+N more)` when
    several would be delayed). `cause` is misfit()'s string or the list of reserved tasks EASY
    backfill refused to delay; `owners` maps id(task) to its job/task. Labelling only."""
    if not cause:
        return ""
    if isinstance(cause, str):
        return f": {cause}"
    first = owners.get(id(cause[0]), cause[0].name)
    return f": behind a reservation for {first}" + (f" (+{len(cause) - 1} more)" if len(cause) > 1 else "")


def running_phase_reason(task):
    if task.meta.get("prebuild_for"):
        return "prebuild phase: CPU only; no GPU reservation"
    if task.meta.get("timing_for"):
        return f"timing phase: exclusive GPU; {task.timeout_h * 60:g} min cap"
    if task.meta.get("timing"):
        return "GPU phase: running shared work before timing"
    moved = moved_note(task)   # the GPU fallback (labkit/gpuguard.py): where it runs and why
    if task.meta.get("prebuild"):
        return "GPU phase: running" + (f"; {moved}" if moved else "")
    return moved


def gpu_watch_card(task, host):
    """An AMD lane's card for the task-local VRAM watchdog (labkit/taskwrap.py): its sysfs path and
    vendor:device id; None for NVIDIA lanes (nvidia-smi) and CPU tasks."""
    lane = gpu_lane(task.gpu)
    if not lane or gpu_vendor(lane) != "amd":
        return None
    from .gpuguard import amd_sysfs
    return dict(path=amd_sysfs(host, lane), device=":".join(gpu_device_id(lane)))


TIMEOUT_LIMIT = "exceeded its time limit"


def timeout_limit_reason(task, elapsed_s):
    return (f"{TIMEOUT_LIMIT}: ran {elapsed_s / 60:.1f} min against its {task.timeout_h * 60:g} min cap "
            f"(the task's timeout_h; systemd RuntimeMaxSec stopped it): raise timeout_h or split the job")


def timing_limit_reason(task):
    return f"timing phase exceeded its {task.timeout_h * 60:g} min cap (timing_max_min / timeout_h)"


TOOLS = ("taskwrap.py", "snaprun.py", "build_cache.py", "census_resume.py", "transfer.py", "portrun.py")


def parse_probe(text):
    """A remote probe's `word value` lines: `l3` CPU lists become groups, `busy ticks clk secs` the
    cores busy over the sample, numbers become numbers, anything else stays a string."""
    info = dict(up=True, groups=[])
    for line in text.splitlines():
        word, _, value = line.partition(" ")
        if word == "l3":
            cpus = set()
            for part in value.split(","):
                a, _, b = part.partition("-")
                cpus.update(range(int(a), int(b or a) + 1))
            info["groups"].append(sorted(cpus))
        elif word in ("nproc", "mem", "disk_free_kb"):
            try:
                info[word] = int(value or 0)
            except ValueError:   # df printed nothing usable: no disk figure this probe
                pass
        elif word == "load":
            info[word] = float(value or 0)
        elif word == "toolchain":
            info.setdefault("toolchains", []).append(value)
        elif word == "busy":
            try:
                ticks, clk, secs = (float(x) for x in value.split())
                info[word] = max(0.0, ticks / clk / secs)
            except (ValueError, ZeroDivisionError):
                pass
        else:
            info[word] = value
    return info


def outside_threads(info, mine):
    """Threads busy outside labd: measured busy cores minus labd's declared threads, or loadavg
    minus them when the probe had no CPU sample."""
    measured = info["busy"] if "busy" in info else info.get("load", 0)
    return max(0.0, measured - mine)


def unit_name(job, task):
    return re.sub(r"[^A-Za-z0-9_.-]", "-", f"lab-{job}-{task}")[:200]


def current_row(store, row):
    """The task row as stored now (a caller's row may predate a column or a write)."""
    return store.one("SELECT * FROM tasks WHERE job=? AND name=?", row["job"], row["name"]) or row


def safe_key(key):
    return re.sub(r"[^A-Za-z0-9_.-]", "_", key)[:180]


def disk_probe_line(root):
    """Probe line `disk_free_kb N`: free space on the filesystem that holds (or will hold) root."""
    path = ('"$HOME"' + shlex.quote(root[1:])) if root.startswith("~") else shlex.quote(root)
    return (f'labd_r={path}; while [ ! -d "$labd_r" ] && [ "$labd_r" != / ]; do labd_r=$(dirname "$labd_r"); done; '
            'echo "disk_free_kb $(df -Pk "$labd_r" | awk \'NR==2 {print $4}\')"; ')


def task_trees(spec):
    """Tree names (commit[:16]) a task spec's snaprun command builds in or leases."""
    names = set()
    for argv in (spec.get("argv") or [], spec.get("remote_argv") or []):
        argv = [str(a) for a in argv]
        for flag, value in zip(argv, argv[1:]):
            if flag in ("--commit", "--lease-tree") and value:
                names.add(value[:16])
    tree = (spec.get("meta") or {}).get("tree")
    if tree:
        names.add(Path(str(tree)).name)
    return names


def builds_in_tree(task):
    """Does this task run snaprun in a per-commit tree on a remote host (a cargo-test or tree command)?"""
    argv = task.remote_argv or task.argv or []
    return any(str(a).endswith("snaprun.py") for a in argv) and "--trees" in [str(a) for a in argv]


# A remote cargo-test or tree command holds one of its host's shared cargo targets for its whole
# command (snaprun.py hold_target), and a host has SHARED_TARGETS of them ([lab] shared_targets,
# passed to snaprun as LABD_SHARED_TARGETS). labd counts them when it places a task: with every
# target of a host held by labd's running tasks, the next one goes to another host or waits here,
# pending and holding nothing, rather than inside snaprun on threads it was charged for.
SHARED_TARGETS = 2
MIRROR_SWEEP = "/build/cubarium-tools/slot-mirror.sh"   # [build] mirror_sweep (sweep_mirrors)
MIRROR_HOSTS = ("eidolon", "vesper", "wardian")          # [build] mirror_hosts: hosts cargo-slot mirrors to


def holds_shared_target(task):
    """Does this task, on a host that is not the desktop, hold one of the host's shared targets?"""
    argv = [str(a) for a in (task.remote_argv or [])]
    return any(a.endswith("snaprun.py") for a in argv) and "--target-dir" in argv


@dataclass
class Stage:
    """A remote launch whose uploads are running in a transfer worker. Its task stays
    `pending` in the store and is charged to the host in memory until finish_stage."""
    key: tuple
    token: int
    host: str
    group: int
    task: Task
    spec: dict
    start: dict
    after: list
    ops: list
    nbytes: int
    transport: object


class Daemon:
    def __init__(self, paths, inventory=None, kinds=None, clock=time.time, log=None):
        self.paths = paths.ensure()
        self.store = Store(paths)
        self.events = Events(paths, self.store)
        run_study = paths.repo / "scripts/run-study.py"
        self.inv = inventory or Inventory.load(paths.hosts, run_study)
        self.kinds = kinds if kinds is not None else load_kinds(self.inv.get("kind_paths", []))
        self.ctx = Context(paths, self.store, self.events, self.inv)
        self.clock = clock
        self.log = log or (lambda message: print(message, file=sys.__stdout__, flush=True))
        self.pool = ThreadPoolExecutor(max_workers=4, thread_name_prefix="labd")
        self.evictions = Evictions(self.pool, self.events.emit, self.log)
        # Transfers: one stage per remote host at a time (the home line is the bottleneck) and
        # at most [lab] fetch_workers output mirrors; results come back through self.done.
        self.fetch_limit = max(1, int(self.inv.get("fetch_workers", 3)))
        self.xfer = ThreadPoolExecutor(max_workers=self.fetch_limit + len(self.inv.hosts) + 2,
                                       thread_name_prefix="labd-xfer")
        self.done = queue.SimpleQueue()
        self.staging = {}
        self.reservations = {}   # host -> [(priority, start, task)] of the last schedule pass (EC2 tail moves)
        self.stage_seq = 0
        self.fetches = {}
        self.fetched = {}
        self.fetch_waiting = {}
        self.fetch_epoch = {}
        self.fetch_seen = {}
        self.fetch_seq = 0
        self.backoff = {}
        self.preflights = {}
        self.stop_hooks = {}
        self.probes = {}
        self.disk_at = {}   # remote host -> when disk_free_gb was measured (disk_claims_now)
        self.timers = {}
        self.transports = {}
        self.launchers = {}
        self.tools = set()
        self.stopping = False
        budget.migrate(self.store, paths.events)  # past ec2 spend from the event log, once
        self.ec2 = Ec2Pool(self)
        self.preempt = Preemption(self)
        self.gpu = GpuGuard(self)   # GPU faults are recorded as notes; VRAM guards (labkit/gpuguard.py)
        self.history = History(self)   # one post-mortem row per execution; wait seconds (labkit/history.py)
        self.wait_clock = WaitClock(self)   # per-task wait clock, `stuck` and `widened` (labkit/stuck.py)
        self.remote_cpu = {}   # {unit: (when, usec)}: a remote task's CPU so far, from the poll (cpu.json)
        self.run_watch = RunWatch(self)   # running tasks: `overrun`, `idle`, `test-failed` (labkit/runwatch.py)
        self.stopped_tries = {}   # (job, task) -> failed final fetches of a stopped remote task (finish_jobs)
        # Learned eta and admission bound per task and host (labkit/learn.py); rebuilt as executions close.
        self.learner = Learner(self.store, lambda key, default: self.inv.get(key, default), clock=lambda: self.clock())
        self.job_facts_cache = {}
        self.learn_memo = {}
        for host in self.inv.hosts.values():
            self._connect(host)

    # ------------------------------------------------------------------ hosts
    def hosts(self):
        hosts = list(self.inv.hosts.values())
        if self.ec2.host:
            hosts.append(self.ec2.host)
        return hosts

    def host(self, name):
        if self.ec2.host and name == self.ec2.host.name:
            return self.ec2.host
        return self.inv.hosts.get(name)

    def _connect(self, host, transport=None):
        if transport is None:
            local = host.kind == "local" or host.address in (None, "local")
            transport = LocalTransport() if local else SshTransport(host.address, host.ssh_options)
        self.transports[host.name] = transport
        python = self.ctx.python if host.kind == "local" else host.python
        choice = host.launcher if host.launcher != "auto" else "setsid"
        # Only a Darwin launcher keeps its host awake (hosts.toml caffeinate; Inventory checks the pair).
        extra = dict(caffeinate=host.caffeinate) if choice == "darwin" else {}
        self.launchers[host.name] = LAUNCHERS[choice](transport, python, **extra)

    def remote_poll_interval(self, rows):
        """How often a remote host's running tasks are polled: [lab] remote_poll_s, or the shorter
        quick_remote_poll_s while any of them is a quick task (LAB-SLOT, 2026-12-07: a cargo-slot run on
        eidolon finished in 0.2 s and its caller waited ~25 s more for the 30 s poll)."""
        interval = float(self.inv.get("remote_poll_s", 30))
        if any(json.loads(r["spec"] or "{}").get("quick") for r in rows):
            interval = min(interval, float(self.inv.get("quick_remote_poll_s", 3)))
        return interval

    def _due(self, name, interval):
        now = self.clock()
        if now - self.timers.get(name, -1e18) >= interval:
            self.timers[name] = now
            return True
        return False

    def probe(self, host):
        """Seconds-long: reachability, home, load, L3 groups (this host's own sysfs), linger, and
        labd's own toolchain under the host's root (labkit/toolchain.py probe_lines)."""
        transport = self.transports[host.name]
        # Linux reads /proc and sysfs, a Darwin host sysctl, vm_stat and top (labkit/hostos.py).
        root = getattr(host, "root", None)
        script = hostos.probe_script(host, self.PROBE_CPU_S,
                                     (toolchain.probe_lines(root) + disk_probe_line(root)) if root else "")
        sampled_at = time.time()
        done = transport.run(script, timeout=20)
        if done.returncode:
            return dict(up=False, error=done.stderr.strip()[-300:])
        info = parse_probe(done.stdout)
        info["sampled_at"] = sampled_at
        if host.launcher == "auto":
            works, detail = systemd_user_works(transport)
            info["launcher"] = "systemd" if works else "setsid"
            info["launcher_detail"] = detail
        return info

    def apply_probe(self, host, info):
        was = host.up
        host.up = info.get("up", False)
        if host.up:
            if info.get("groups"):
                host.groups = sorted(info["groups"])
                host.cpus = sum(map(len, host.groups))
            if host.root and host.root.startswith("~") and info.get("home"):
                host.root = info["home"] + host.root[1:]
            host.probed_tools = toolchain.probe_tools(info)
            if info.get("disk_free_kb") is not None:
                host.disk_free_gb = info["disk_free_kb"] * 1024 / 1e9
                self.disk_at[host.name] = self.clock()
            mine = own_threads(self.store.q("SELECT spec, live FROM tasks WHERE state='running' AND host=?",
                                            host.name), self.clock())
            host.external_threads = outside_threads(info, mine)
            host.cpu_busy = info.get("busy", info.get("load"))
            host.cpu_sample_at = info.get("sampled_at", self.clock())
            if "launcher" in info:
                launcher = self.launchers[host.name]
                if launcher.name != info["launcher"]:
                    self.launchers[host.name] = LAUNCHERS[info["launcher"]](launcher.transport, launcher.python)
        self.store.kv_set(f"host:{host.name}", dict(info, checked=self.clock()))
        if was != host.up or "announced" not in info:
            self.events.emit("host-up" if host.up else "host-down", host=host.name,
                             launcher=info.get("launcher"), detail=info.get("launcher_detail") or info.get("error"))

    def probe_hosts(self, force=False):
        for host in self.inv.hosts.values():
            if host.kind == "local" or not host.enabled:
                continue
            future = self.probes.get(host.name)
            if future and future.done():
                try:
                    info = future.result()
                except Exception as error:  # noqa: BLE001 - a probe never crashes the daemon
                    info = dict(up=False, error=str(error))
                previous = self.store.kv_get(f"host:{host.name}", {})
                if previous.get("up") == info.get("up") and previous.get("launcher") == info.get("launcher"):
                    info["announced"] = True
                self.apply_probe(host, info)
                del self.probes[host.name]
            elif not future and (force or self._due(f"probe:{host.name}", self.inv.get("probe_s", 300))):
                self.probes[host.name] = self.pool.submit(self.probe, host)

    PROBE_CPU_S = 3    # remote probe's busy-CPU sample
    PROC_STAT = "/proc/stat"
    LAB_CGROUPS = "/sys/fs/cgroup/user.slice/user-{uid}.slice/user@{uid}.service/*/lab-*.service/cpu.stat"
    # Transient scopes (`systemd-run --scope`, named run-*.scope) leave the unit that started them.
    SCOPES = ("/sys/fs/cgroup/user.slice/user-{uid}.slice/user@{uid}.service/*/run-*.scope",
              "/sys/fs/cgroup/user.slice/user-{uid}.slice/user@{uid}.service/*/*/run-*.scope")
    PROC = "/proc"

    def task_scopes(self):
        """Transient scopes a labd task started: a `systemd-run --scope` inside a task (a memory cap,
        an IO slice) moves its command out of the `lab-*` unit's cgroup, and its CPU read as outside
        load; two timing jobs waited 8 h behind one task's own sims (2026-10-27, caldera cap.sh). A
        scope is the task's when its first process's parent runs in a `lab-*.service` cgroup. The
        verdict is kept per scope, so the scope stays the task's after that parent exits."""
        seen = getattr(self, "_task_scope", None)
        if seen is None:
            seen = self._task_scope = {}
        found = set()
        uid = os.getuid()
        for scope in (d for pattern in self.SCOPES for d in glob.glob(pattern.format(uid=uid))):
            found.add(scope)
            if scope in seen:
                continue
            try:
                with open(os.path.join(scope, "cgroup.procs")) as f:
                    pid = f.readline().strip()
                if not pid:
                    continue
                with open(os.path.join(self.PROC, pid, "stat")) as f:
                    ppid = f.read().rsplit(")", 1)[1].split()[1]
                with open(os.path.join(self.PROC, ppid, "cgroup")) as f:
                    cgroup = f.read()
            except (OSError, IndexError):
                continue
            # The verdict is the owning unit's name (lab-JOB-TASK), or "" when no labd task owns it.
            owner = re.search(r"/(lab-[^/\s]*)\.service(/|$)", cgroup, re.M)
            seen[scope] = owner[1] if owner else ""
        for gone in set(seen) - found:
            del seen[gone]
        return sorted(s for s in found if seen.get(s))

    def local_load(self):
        for host in self.inv.hosts.values():
            if host.kind == "local" and (host.external_load or host.idle_overcommit):
                self._cpu_busy = None
                external = self.external_cpu()
                self.note_unit_cpu()
                if external is None:
                    # No CPU sample yet (or no cgroups): loadavg minus labd's declared threads
                    # (a frozen unit uses no CPU, so the cgroup measure above needs no correction).
                    mine = own_threads(self.store.q("SELECT spec, live FROM tasks WHERE state='running' AND host=?",
                                                    host.name), self.clock())
                    load = os.getloadavg()[0]
                    external = max(0.0, load - mine)
                else:
                    load = None
                host.cpu_busy = self._cpu_busy if self._cpu_busy is not None else load
                host.cpu_sample_at = (self.clock() - self._cpu_busy_window if self._cpu_busy is not None else self.clock())
                if host.idle_overcommit:
                    self.store.kv_set(f"idle-cpu:{host.name}", dict(busy=host.cpu_busy, sampled_at=host.cpu_sample_at))
                host.external_threads = external

    def note_unit_cpu(self):
        """Each local task unit's CPU time so far (usage_usec of its `lab-*` unit plus the scopes it
        started), from the cgroup reads external_cpu just made: `unit_cpu` = (when, {unit: usec}),
        set only by a new sample (labkit/runwatch.py reads it for `idle` events; no read of its own)."""
        try:
            sample = getattr(self, "_cpu_sample", None)
            if sample is None or sample is getattr(self, "_unit_cpu_from", None):
                return
            self._unit_cpu_from = sample
            scopes = getattr(self, "_task_scope", None) or {}
            units = {}
            for path, usec in sample[2].items():
                folder = os.path.dirname(path)
                name = os.path.basename(folder)
                unit = name[:-len(".service")] if name.endswith(".service") else scopes.get(folder)
                if unit:
                    units[unit] = units.get(unit, 0) + usec
            self.unit_cpu = (self.clock(), units)
        except Exception as error:  # noqa: BLE001 - only a note for the run watch
            self.log(f"unit cpu: {type(error).__name__}: {error}")

    def external_cpu(self):
        """Cores busy outside labd's task units, smoothed: total busy CPU (/proc/stat) minus the CPU
        the `lab-*` units and the scopes their tasks started (`task_scopes`) used (their cgroups'
        cpu.stat). Loadavg counts runnable threads, so idle-class sims queueing for CPU read as
        outside load and starved every build (2026-10-10)."""
        try:
            with open(self.PROC_STAT) as f:
                fields = [int(x) for x in f.readline().split()[1:]]
            busy = sum(fields[:3]) + sum(fields[5:8])  # user nice system, irq softirq steal
            units = {}
            for path in glob.glob(self.LAB_CGROUPS.format(uid=os.getuid())):
                with open(path) as f:
                    for line in f:
                        if line.startswith("usage_usec"):
                            units[path] = int(line.split()[1])
        except (OSError, ValueError, IndexError):
            return None
        for scope in self.task_scopes():
            path = os.path.join(scope, "cpu.stat")
            try:  # a scope can end between the listing and the read
                with open(path) as f:
                    for line in f:
                        if line.startswith("usage_usec"):
                            units[path] = int(line.split()[1])
            except (OSError, ValueError, IndexError):
                pass
        now = time.monotonic()
        prev = getattr(self, "_cpu_sample", None)
        self._cpu_sample = (now, busy, units)
        if prev is None or now <= prev[0]:
            return getattr(self, "_cpu_external", None)
        dt = now - prev[0]
        busy_cores = (busy - prev[1]) / os.sysconf("SC_CLK_TCK") / dt
        self._cpu_busy = max(0.0, busy_cores)
        self._cpu_busy_window = dt
        # A unit first seen in this interval counts its whole usage; one that ended drops out.
        lab_usec = sum(u - prev[2].get(p, 0) for p, u in units.items() if u >= prev[2].get(p, 0))
        sample = max(0.0, busy_cores - lab_usec / 1e6 / dt)
        last = getattr(self, "_cpu_external", None)
        self._cpu_external = sample if last is None else 0.8 * last + 0.2 * sample
        return self._cpu_external

    # ------------------------------------------------------------------ jobs
    def job(self, job_id, inputs=None):
        row = self.store.one("SELECT * FROM jobs WHERE id=?", job_id)
        return Job(row, self.store.q("SELECT * FROM tasks WHERE job=? ORDER BY seq", job_id), inputs) if row else None

    def save_kstate(self, job):
        self.store.update("jobs", dict(id=job.id), kstate=json.dumps(job.state))

    def insert_job(self, job_id, spec, submitted=None, parent=None):
        kind = self.kinds.get(spec.get("kind"))
        if kind is None:
            raise SpecError(f"unknown kind {spec.get('kind')!r}; known: {', '.join(sorted(self.kinds))}")
        spec = validate_rules(kind.validate(dict(spec), self.ctx), self.ctx, kind)
        apply_spec(spec, self.ctx)   # a no-op for a spec `lab submit` already checked
        out = Path(spec["out"]) if spec.get("out") else self.paths.runs / job_id
        self.store.x("INSERT INTO jobs(id, kind, name, state, spec, out, priority, submitted, parent) "
                     "VALUES(?, ?, ?, 'submitted', ?, ?, ?, ?, ?)", job_id, spec["kind"], spec.get("name"),
                     json.dumps(spec), str(out), int(spec.get("priority", 0)), submitted or self.clock(), parent)
        self.events.emit("submitted", job=job_id, kind=spec["kind"], name=spec.get("name"), parent=parent)
        gpu = spec.get("_gpu") or {}
        if gpu.get("source") in ("inferred", "opt-out") and gpu.get("signals"):
            self.events.emit("gpu-flagged" if gpu["source"] == "inferred" else "gpu-opt-out", job=job_id,
                             signals=gpu["signals"])
        return job_id

    def ingest(self):
        incoming = self.paths.state / "incoming"
        for file in sorted(incoming.iterdir()):
            if file.name.startswith(".") or file.suffix not in (".json", ".toml"):
                continue
            try:
                if file.suffix == ".toml":
                    import tomllib
                    payload = dict(spec=tomllib.loads(file.read_text()))
                    payload["spec"].setdefault("_cwd", str(self.paths.repo))
                else:
                    payload = json.loads(file.read_text())
                    if "spec" not in payload:
                        payload = dict(spec=payload)
                spec = payload["spec"]
                job_id = payload.get("id") or new_id(spec.get("kind", "job"), spec.get("name"))
            except (OSError, ValueError) as error:
                file.rename(self.paths.state / "rejected" / file.name)
                self.events.emit("rejected", file=file.name, reason=f"unreadable spec: {error}")
                continue
            if self.store.one("SELECT id FROM jobs WHERE id=?", job_id):
                file.unlink()
                continue
            try:
                self.insert_job(job_id, spec, payload.get("submitted"))
            except Exception as error:  # noqa: BLE001 - a bad spec is rejected, never fatal
                self.store.x("INSERT INTO jobs(id, kind, name, state, spec, out, submitted, finished, reason) "
                             "VALUES(?, ?, ?, 'rejected', ?, '', ?, ?, ?)", job_id, str(spec.get("kind")),
                             spec.get("name"), json.dumps(spec, default=str), self.clock(), self.clock(), str(error))
                self.events.emit("rejected", job=job_id, reason=str(error))
                file.rename(self.paths.state / "rejected" / file.name)
                continue
            file.unlink()

    def controls(self):
        control = self.paths.state / "control"
        for file in sorted(control.iterdir()):
            if file.name.startswith(".") or file.suffix != ".json":
                continue
            try:
                command = json.loads(file.read_text())
                if command["op"] == "cancel":
                    self.cancel(command["job"])
                elif command["op"] == "revive":
                    self.revive(command["job"])
                elif command["op"] == "grant":
                    budget.grant(self.store, float(command["usd"]), command.get("note"),
                                 float(command.get("at") or self.clock()))
                    self.events.emit("budget-granted", usd=float(command["usd"]), note=command.get("note"),
                                     budget_left_usd=round(self.ec2.budget()["remaining"], 2))
                elif command["op"] == "transfer":
                    budget.check_transfer(float(command["gb"]), command.get("note"))
                    budget.record_transfer(self.store, float(command.get("at") or self.clock()), None,
                                           float(command["gb"]) * budget.GB, f"entered: {command['note']}")
                    self.events.emit("budget-transfer", gb=float(command["gb"]), note=command.get("note"),
                                     budget_left_usd=round(self.ec2.budget()["remaining"], 2))
                elif command["op"] == "priority":
                    self.set_priority(command["job"], int(command["priority"]), command.get("preempt"))
                elif command["op"] == "estimate":
                    self.set_estimate(command["target"], command["left_h"])
                elif command["op"] in ("pause", "resume"):
                    self.pause_control(command["op"], command["target"])
                elif command["op"] == "share":
                    self.share_job(command["job"], command["vram_gb"])
                elif command["op"] == "unpin":
                    self.unpin_job(command["job"], command.get("hosts"))
                elif command["op"] == "gpu-resume":
                    self.gpu.resume(command.get("host"))
                elif command["op"] == "approve" and command.get("what") == "ec2":
                    self.ec2.approve(command["id"], float(command["max_hours"]), float(command["max_usd"]),
                                     command.get("type"))
                else:
                    raise ValueError(f"unknown control {command}")
            except Exception as error:  # noqa: BLE001
                self.events.emit("control-error", file=file.name, reason=str(error))
            file.unlink(missing_ok=True)

    def share_job(self, job_id, vram_gb):
        """Update pending 5090 tasks only; running and already-staged launches keep their contract."""
        validate_gpu(True, vram_gb, gpu_share=True)
        row = self.store.one("SELECT state, spec FROM jobs WHERE id=?", job_id)
        if row is None or row["state"] in TERMINAL:
            raise ValueError(f"no active job {job_id}")
        spec = json.loads(row["spec"])
        pending = self.store.q("SELECT name, spec, reason FROM tasks WHERE job=? AND state='pending'", job_id)
        updates = []
        for item in pending:
            task = Task.from_dict(json.loads(item["spec"]))
            if not task.gpu or task.meta.get("timing_for"):
                continue
            if (job_id, task.name) in self.staging or (item["reason"] or "").startswith(UNCERTAIN_START):
                raise ValueError(f"{job_id}/{task.name} already launching; try again after it starts")
            validate_gpu(task.gpu, vram_gb, task.env, gpu_share=True)
            task.gpu_share, task.vram_gb = True, vram_gb
            updates.append(task)
        # Unplanned tasks inherit the job defaults. Refuse CPU/display-only jobs.
        if not updates and gpu_lane(spec.get("gpu")) != "5090":
            raise ValueError(f"job {job_id} has no queued 5090 tasks")
        spec.update(gpu_share=True, vram_gb=vram_gb)
        self.store.update("jobs", dict(id=job_id), spec=json.dumps(spec))
        for task in updates:
            self.store.update("tasks", dict(job=job_id, name=task.name), spec=json.dumps(task.to_dict()), reason=None)
        self.events.emit("gpu-sharing-changed", job=job_id, tasks=[t.name for t in updates], vram_gb=vram_gb)

    def unpin_job(self, job_id, hosts=None):
        """`lab unpin JOB [--to HOST ...]`: widen a queued job's host pin to its needs (or to `hosts`).
        Pending tasks only; running ones keep their host, and a job with nothing pending is refused.
        EC2 is never granted or revoked here: each task (and the job, for tasks it plans later) keeps
        exactly the EC2 opt-in it had, whatever `hosts` says. Its needs are worked out again first."""
        from .kinds.command import refresh_local_inputs
        row = self.store.one("SELECT state, kind, spec FROM jobs WHERE id=?", job_id)
        if row is None or row["state"] in TERMINAL:
            raise ValueError(f"no active job {job_id}")
        spec = json.loads(row["spec"])
        hosts = [h for h in hosts if h != "ec2"] if hosts else None

        def widened(had):
            """`hosts` (None: any owned host) plus EC2 only where `had` already named it."""
            if "ec2" not in (had or []):
                return hosts
            return [*(hosts if hosts is not None else self.inv.hosts), "ec2"]
        pending = self.store.q("SELECT name, spec, reason FROM tasks WHERE job=? AND state='pending'", job_id)
        running = [r["name"] for r in self.store.q("SELECT name FROM tasks WHERE job=? AND state='running'", job_id)]
        if not pending:
            raise ValueError(f"job {job_id} has no pending tasks" + (f" ({len(running)} running keep their host)"
                                                                       if running else ""))
        updates = []
        for item in pending:
            if (job_id, item["name"]) in self.staging or (item["reason"] or "").startswith(UNCERTAIN_START):
                raise ValueError(f"{job_id}/{item['name']} already launching; try again after it starts")
            task = Task.from_dict(json.loads(item["spec"]))
            was = task.hosts
            task.hosts = widened(was)
            if row["kind"] == "command":
                refresh_local_inputs(task, self.ctx.repo)
            if not self.placeable(task):
                raise ValueError(f"{job_id}/{task.name} could never be placed on {task.hosts or 'its needs'}"
                                 + (f" (needs {needs_label(task)})" if needs_label(task) else ""))
            updates.append((task, was))
        job_hosts = widened(spec.get("hosts"))
        if job_hosts is None:
            spec.pop("hosts", None)
        else:
            spec["hosts"] = job_hosts
        self.store.update("jobs", dict(id=job_id), spec=json.dumps(spec))
        for task, _ in updates:
            self.store.update("tasks", dict(job=job_id, name=task.name), spec=json.dumps(task.to_dict()), reason=None)
        self.events.emit("unpinned", job=job_id, hosts=job_hosts, tasks=[t.name for t, _ in updates],
                         was=sorted({str(w) for _, w in updates}), running=running,
                         needs={t.name: needs_label(t) for t, _ in updates if needs_label(t)})

    def set_priority(self, job_id, priority, preempt=None):
        """`lab priority JOB N [--preempt|--no-preempt]`: a queued or running job's priority, and
        whether its waiting tasks may freeze lower-priority work (labkit/preempt.py)."""
        row = self.store.one("SELECT state, priority, spec FROM jobs WHERE id=?", job_id)
        if not row:
            raise ValueError(f"no job {job_id}")
        if row["state"] in TERMINAL:
            raise ValueError(f"job {job_id} already ended ({row['state']})")
        spec = json.loads(row["spec"] or "{}")
        if preempt is not None:
            spec["preempt"] = bool(preempt)
        self.store.update("jobs", dict(id=job_id), priority=priority, spec=json.dumps(spec))
        self.events.emit("priority-changed", job=job_id, priority=priority, was=row["priority"],
                         preempt=bool(spec.get("preempt")))

    def set_estimate(self, target, left_h):
        """`lab estimate JOB[/TASK] --left H`: a running task has H hours left from now (each running
        task of a job given alone). Kept in the attempt's live column, so it survives a restart and
        ends with the attempt; predicted_end uses it first. Never learned from: est_h and history stay."""
        left_h = float(left_h)
        if not (math.isfinite(left_h) and left_h > 0):
            raise ValueError(f"--left must be a positive number of hours, not {left_h}")
        job_id, _, name = target.partition("/")
        job = self.store.one("SELECT state FROM jobs WHERE id=?", job_id)
        if not job:
            raise ValueError(f"no job {job_id}")
        if job["state"] in TERMINAL:
            raise ValueError(f"job {job_id} already ended ({job['state']})")
        rows = self.store.q("SELECT * FROM tasks WHERE job=?" + (" AND name=?" if name else ""),
                            *((job_id, name) if name else (job_id,)))
        if name and not rows:
            raise ValueError(f"no task {target}")
        if name and rows[0]["state"] != "running":
            raise ValueError(f"task {target} is {rows[0]['state']}, not running")
        rows = [row for row in rows if row["state"] == "running"]
        if not rows:
            raise ValueError(f"job {job_id} has no running tasks")
        now = self.clock()
        stamp = lambda t: datetime.datetime.fromtimestamp(t).isoformat(timespec="seconds")
        for row in rows:
            try:
                was = self.predicted_end(row, self.running_task(row), row["host"], now)
            except Exception:  # noqa: BLE001 - the old end is only reported
                was = None
            live = json.loads(row["live"] or "{}")
            live["estimate"] = dict(at=now, left_h=left_h, frozen_s=frozen_seconds(row, now))
            self.store.update("tasks", dict(job=job_id, name=row["name"]), live=json.dumps(live))
            self.events.emit("estimate-set", job=job_id, task=row["name"], left_h=left_h,
                             end=stamp(now + left_h * 3600), was=stamp(was) if was is not None else "unknown",
                             was_overdue=was is not None and was <= now)

    def pause_control(self, op, target):
        """`lab pause|resume JOB` or `JOB/TASK`. A job pause freezes its running tasks and holds its
        pending ones (job spec `paused`); a task pause needs the task running. labkit/preempt.py
        holds the record and the resume rule."""
        job_id, _, name = target.partition("/")
        job = self.store.one("SELECT state, spec FROM jobs WHERE id=?", job_id)
        if not job:
            raise ValueError(f"no job {job_id}")
        if job["state"] in TERMINAL:
            raise ValueError(f"job {job_id} already ended ({job['state']})")
        rows = self.store.q("SELECT * FROM tasks WHERE job=?" + (" AND name=?" if name else ""),
                            *((job_id, name) if name else (job_id,)))
        if name and not rows:
            raise ValueError(f"no task {target}")
        if not name:
            spec = json.loads(job["spec"] or "{}")
            spec["paused"] = op == "pause"
            self.store.update("jobs", dict(id=job_id), spec=json.dumps(spec))
            self.events.emit(f"job-{'paused' if op == 'pause' else 'resumed'}", job=job_id)
        running = [r for r in rows if r["state"] == "running"]
        if name and not running:
            raise ValueError(f"task {target} is {rows[0]['state']}, not running"
                             + ("; pause its job to hold it" if op == "pause" else ""))
        errors = []
        for row in running:
            try:
                (self.preempt.pause if op == "pause" else self.preempt.resume)(row)
            except ValueError as error:
                errors.append(str(error))
        if errors:
            raise ValueError("; ".join(errors))

    def watch_freezer(self, force=False):
        """FreezerState is the truth for local systemd units: a unit frozen from outside (Wrysk's
        `systemctl --user freeze`) is recorded as paused, so its threads are free for other work; a
        recorded freeze whose unit was thawed from outside is cleared. Runs at [lab] freezer_poll_s
        and at start, before the freeze reconcile (which thaws any unrecorded frozen unit)."""
        for host in self.hosts():
            launcher = self.launchers.get(host.name)
            if host.kind != "local" or not hasattr(launcher, "freezer_states"):
                continue
            if not (force or self._due(f"freezer:{host.name}", float(self.inv.get("freezer_poll_s", 10)))):
                continue
            rows = [r for r in self.store.q("SELECT * FROM tasks WHERE state='running' AND host=? AND launcher='systemd'",
                                            host.name) if r["unit"]]
            if not rows:
                continue
            try:
                states = launcher.freezer_states([(r["unit"], self.lab_dir(r)) for r in rows])
            except Exception as error:  # noqa: BLE001
                self.log(f"freezer states on {host.name}: {error}")
                continue
            for row in rows:
                state, active = states.get(row["unit"], (None, None))
                if active not in ("active", "activating", "deactivating", "reloading"):
                    continue   # ended or unknown: the poll handles it
                frozen = state in ("frozen", "freezing")
                if frozen and not frozen_info(row):
                    self.preempt.pause(row, by="external")
                elif state in ("running", "thawing") and frozen_info(row):
                    if paused_info(row):
                        self.preempt.resume(row, by="external")
                    else:
                        self.preempt.clear(row, host.name, "thawed from outside")

    def cancel(self, job_id):
        row = self.store.one("SELECT state FROM jobs WHERE id=?", job_id)
        if not row:
            raise ValueError(f"no job {job_id}")
        if row["state"] in TERMINAL:
            return
        self.abort(job_id, "cancelled", final="cancelled")

    def revive(self, job_id):
        """Run an aborted or done job again from where its runs stopped (2026-10-27: a spot loss
        marked 12 runs lost and aborted their jobs while their checkpoints sat in S3). An aborted
        job's lost and skipped tasks requeue, and either job's tasks its host's shutdown killed
        before labd requeued such kills (`recorded_shutdown_kills`; 2026-10-29: a reboot of
        eidolon recorded 8 runs "exit -15"). A lost or killed one goes on its resume path, so it
        starts from its newest checkpoint at home or in S3 as a spot-loss requeue does; finished
        tasks and real failures stay as they are.
        A task a VRAM watchdog stopped (LAB-UNBLOCK 2026-12-06: the render suite, twice in a day) is no
        failure of its own either: an aborted job's such tasks requeue too, on whichever lane is open
        (a moved one asks for its own lane again, a named card becomes any card where labd may widen
        it: watchdog_retry), and a cargo-test nextest run leaves out the tests its earlier attempts
        passed (`resume_skip`). Such a task normally requeues by itself first (watchdog_requeue); a
        revive is for one that ran out of [lab] watchdog_requeues, and gives it that many again."""
        row = self.store.one("SELECT state, out, spec, kind FROM jobs WHERE id=?", job_id)
        if not row:
            raise ValueError(f"no job {job_id}")
        if row["state"] not in ("aborted", "done"):
            raise ValueError(f"{job_id} is {row['state']}; only an aborted or done job revives")
        rows = self.store.q("SELECT * FROM tasks WHERE job=? AND state IN ('lost', 'skipped')", job_id) \
            if row["state"] == "aborted" else []
        killed = {r["name"] for r in self.recorded_shutdown_kills(job_id)}
        rows += [r for r in self.store.q("SELECT * FROM tasks WHERE job=?", job_id) if r["name"] in killed]
        watchdog = {r["name"] for r in self.store.q("SELECT name, reason FROM tasks WHERE job=? AND state='failed'",
                                                   job_id)
                    if row["state"] == "aborted" and VRAM_WATCHDOG in (r["reason"] or "") and r["name"] not in killed}
        rows += [r for r in self.store.q("SELECT * FROM tasks WHERE job=?", job_id) if r["name"] in watchdog]
        if not rows:
            raise ValueError(f"{job_id} has no lost, skipped or shutdown-killed task to run again")
        job_spec = json.loads(row["spec"] or "{}")
        for task_row in rows:
            task = Task.from_dict(json.loads(task_row["spec"]))
            if (task_row["state"] == "lost" or task_row["name"] in killed) and task.resume_argv:
                task.argv = task.resume_argv
            why = "revived (host-reboot)" if task_row["name"] in killed else "revived"
            if task_row["name"] in watchdog:
                # A revive by hand starts the automatic requeue count again (watchdog_requeue).
                task.meta.pop("watchdog_requeue", None)
                task, notes = watchdog_retry(task, job_spec, Path(task.outputs) if task.outputs
                                             else Path(row["out"]) / task.name, row["kind"])
                why = "revived (VRAM watchdog stop)" + (": " + "; ".join(notes) if notes else "")
            self.store.update("tasks", dict(job=job_id, name=task_row["name"]), state="pending",
                              spec=json.dumps(task.to_dict()), reason=f"requeued: {why}", attempts=0,
                              finished=None, rc=None)
            self.events.emit("requeued", job=job_id, task=task_row["name"], host=task_row["host"], reason=why)
        (Path(row["out"]) / "DONE").unlink(missing_ok=True)
        self.store.update("jobs", dict(id=job_id), state="running", reason=None, finished=None, summary=None)
        self.events.emit("revived", job=job_id, tasks=len(rows))

    def watchdog_requeue(self, row, reason):
        """LAB-REQUEUE (Wrysk 2026-12-07: "when the VRAM watchdog kills a task, labd re-queues it by
        itself, on any open card, for jobs that are not timings"). Called by GpuGuard.stop_gpu_tasks for
        each running task it stopped. A stop whose reason names a VRAM watchdog (VRAM_WATCHDOG: the
        free-VRAM floor or "cannot sample free VRAM", labd's own or the task's taskwrap watcher) of a
        task outside any timing job (gpuguard.in_timing_job), of a job still running, that has had fewer
        than [lab] watchdog_requeues (default 2) such requeues goes back to pending through
        watchdog_retry, and its job runs on. The count is kept in the task's spec (meta
        `watchdog_requeue`), so it survives every launch and a labd restart; `lab revive` starts it
        again. Returns the `requeued` event's fields (reason, attempt, of), or None: the caller then
        records today's failure.
        The lane that stopped it gets it back only through normal admission, which refuses a shared or
        5080 task while free VRAM is below its budget plus the 3 GiB reserve (GpuGuard.admission)."""
        if VRAM_WATCHDOG not in (reason or ""):
            return None
        job = self.store.one("SELECT state, out, spec, kind FROM jobs WHERE id=?", row["job"])
        if not job or job["state"] not in ("running", "inputs", "preflight"):
            return None
        job_spec = json.loads(job["spec"] or "{}")
        task = Task.from_dict(json.loads(row["spec"]))
        if in_timing_job(task, job_spec) or same_host(task, job_spec):   # a same_host job is a comparison too
            return None
        cap = int(self.inv.get("watchdog_requeues", WATCHDOG_REQUEUES))
        count = int((task.meta.get("watchdog_requeue") or {}).get("count", 0))
        if count >= cap:
            return None
        task, notes = watchdog_retry(task, job_spec, Path(task.outputs) if task.outputs
                                     else Path(job["out"]) / task.name, job["kind"])
        task.meta["watchdog_requeue"] = dict(count=count + 1, of=cap)
        why = f"VRAM watchdog stop, attempt {count + 1} of {cap}: {reason}" + "".join(f"; {n}" for n in notes)
        live = json.loads(row["live"] or "{}")
        live = dict(live if isinstance(live, dict) else {}, requeued=why)
        # Blameless, as a host's loss is: the attempt the watchdog cut off does not count against retries.
        self.store.update("tasks", dict(job=row["job"], name=row["name"]), state="pending",
                          spec=json.dumps(task.to_dict()), reason=f"requeued: {why}", finished=None, rc=None,
                          attempts=max(0, (row["attempts"] or 0) - 1), live=json.dumps(live))
        self.history.close(row["job"], row["name"], "failed", f"requeued: {why}", state="pending")
        return dict(reason=why, attempt=count + 1, of=cap)

    # A run its host's shutdown or reboot killed is the host's fault, as a spot loss is: it requeues
    # blamelessly on its resume path from its newest checkpoint (2026-10-29: Wrysk rebooted eidolon;
    # the shutdown's SIGTERM ended 8 runs, which labd recorded failed "exit -15" with their
    # checkpoints intact). A signal death on a host that stayed up keeps its usual handling.
    def host_downs(self, host_name, since, until=None):
        """Times of labd's own `host-down` events for `host_name` in (since, until]."""
        records, _ = read_events(self.events.path)
        return [r["t"] for r in records if r.get("event") == "host-down" and r.get("host") == host_name
                and r.get("t", 0) > since and (until is None or r["t"] <= until)]

    def shutdown_kill(self, row, ran_boot, now_boot):
        """Why a dead run counts as killed by its host's shutdown or reboot (a `host-reboot: ...`
        reason), or None. When both boot ids are known (taskwrap's rc.json or pid.json: the boot
        the run ran in; the poll's: the host's boot now) they alone decide, since a host-down
        alone may be a network blip. Otherwise labd's own record decides: a host-down after the
        run started (an older taskwrap, or a host whose boot id could not be read)."""
        if ran_boot and now_boot:
            if ran_boot == now_boot:
                return None
            return f"host-reboot: {row['host']} booted again since the run started"
        if row["started"] is None or not self.host_downs(row["host"], row["started"]):
            return None
        return f"host-reboot: {row['host']} went down after the run started"

    def recorded_shutdown_kills(self, job_id):
        """Task rows of `job_id` labd recorded failed or cancelled for a host shutdown before it
        requeued such kills: a signal death whose reason is task_ended's own `exit -N` (never a
        stop rule, cancel, check kill or limit, which set their own reason or none of this rc),
        and a host-down of its host after the run started and at or before labd read that rc
        (its task-failed event)."""
        rows = [r for r in self.store.q("SELECT * FROM tasks WHERE job=? AND state IN ('failed', 'cancelled') "
                                        "AND rc < 0 AND started IS NOT NULL", job_id)
                if r["reason"] == f"exit {r['rc']}"]
        if not rows:
            return []
        records, _ = read_events(self.events.path)
        downs, read_at = {}, {}
        for record in records:
            if record.get("event") == "host-down":
                downs.setdefault(record.get("host"), []).append(record.get("t", 0))
            elif record.get("event") == "task-failed" and record.get("job") == job_id:
                read_at[record.get("task")] = record.get("t", 0)
        return [r for r in rows if r["name"] in read_at
                and any(r["started"] < t <= read_at[r["name"]] for t in downs.get(r["host"], ()))]

    def abort(self, job_id, reason, final="aborted", outcome="cancelled"):
        """`outcome`: what the executions it stops record (a [[stop]] rule: stopped-early)."""
        self.store.update("jobs", dict(id=job_id), state="aborting", reason=reason,
                          summary=json.dumps(dict(final=final)))
        self.preflights.pop(job_id, None)
        self.drop_stages(job=job_id)
        for row in self.store.q("SELECT * FROM tasks WHERE job=? AND state IN ('pending', 'running')", job_id):
            if row["state"] == "running" or (row["reason"] or "").startswith(UNCERTAIN_START):
                self.stop_task(row, "cancelled", reason, outcome=outcome)
            else:
                self.store.update("tasks", dict(job=job_id, name=row["name"]), state="skipped", reason=reason)
        self.events.emit("aborting", job=job_id, reason=reason)

    def stop_task(self, row, state, reason, outcome=None):
        """Stop a running task and record `state`; its execution closes with `outcome` (by default
        cancelled for `cancelled`, limit for a quick or timing cap, else failed)."""
        launcher = self.launchers.get(row["host"])
        if launcher:
            try:
                launcher.stop(row["unit"], self.lab_dir(row))  # every launcher thaws before it stops
            except Exception as error:  # noqa: BLE001
                reason = f"{reason}; stop failed: {error}"
        self.store.update("tasks", dict(job=row["job"], name=row["name"]), state=state,
                          reason=reason, finished=self.clock())
        if outcome is None:
            outcome = ("cancelled" if state == "cancelled" else
                       "limit" if reason.startswith((QUICK_LIMIT, "timing phase exceeded")) else "failed")
        self.history.close(row["job"], row["name"], outcome, reason, state=state)
        if frozen_info(row):
            self.events.emit("task-thawed", job=row["job"], task=row["name"], host=row["host"],
                             reason=f"stopped while frozen: {reason}")

    def lab_dir(self, row):
        host = self.host(row["host"])
        if host and host.kind != "local" and host.root:
            return f"{host.root}/jobs/{row['job']}/.lab/{row['name']}"
        job = self.store.one("SELECT out FROM jobs WHERE id=?", row["job"])
        return f"{job['out']}/.lab/{row['name']}"

    def call(self, job, method, *args):
        """Call a kind hook; a kind error aborts its job, never the daemon."""
        try:
            return getattr(self.kinds[job.kind], method)(job, *args, self.ctx)
        except Exception as error:  # noqa: BLE001
            Path(job.out).mkdir(parents=True, exist_ok=True)
            with (Path(job.out) / "lab-error.log").open("a") as log:
                log.write(traceback.format_exc())
            return Abort(f"kind {job.kind}.{method} error: {error}")

    def placeable(self, task):
        hosts = list(self.inv.hosts.values()) + self.ec2.potential_hosts()
        return any(could_ever_fit(task, unprobed_benefit(task, h)) for h in hosts)

    def add_tasks(self, job, tasks):
        existing = self.store.q("SELECT name FROM tasks WHERE job=?", job.id)
        names = {r["name"] for r in existing}
        seq = len(existing)
        for task in tasks:
            if task.name in names:
                raise ValueError(f"duplicate task name {task.name}")
            # Every GPU task is flagged, whatever kind planned it (labkit/gpuguard.py); a job's
            # explicit gpu = false opts all its tasks out. Command prebuilds also declare
            # CPU-only work, so a GPU job's defaults must not flag its build phase.
            if not task.gpu and not task.meta.get("prebuild_for") and job.spec.get("gpu") is not False:
                signals = task_signals(task, self.ctx)
                if signals:
                    task.gpu = job.spec.get("gpu") or True
                    task.meta = dict(task.meta, gpu_inferred=signals)
                    self.events.emit("gpu-flagged", job=job.id, task=task.name, signals=signals)
            if task.gpu:
                if job.spec.get("gpu"):
                    task.gpu = job.spec["gpu"]
                if task.vram_gb is None:
                    task.vram_gb = job.spec.get("vram_gb")
                if not task.meta.get("timing_for"):
                    task.gpu_share = task.gpu_share or job.spec.get("gpu_share", False)
                validate_gpu(task.gpu, task.vram_gb, task.env, task.gpu_share)
            if not self.placeable(task):
                raise ValueError(f"task {task.name} can never be placed ({task.threads} threads, "
                                 f"{task.mem_gb} GB, l3={task.l3}, arch={task.arch}, hosts={task.hosts}"
                                 + (", gpu=True" if task.gpu else "")
                                 + (f", needs {needs_label(task)}" if needs_label(task) else "") + ")")
            names.add(task.name)
            self.store.x("INSERT INTO tasks(job, name, seq, state, spec) VALUES(?, ?, ?, 'pending', ?)",
                         job.id, task.name, seq, json.dumps(task.to_dict()))
            seq += 1

    def plan_jobs(self):
        for row in self.store.q("SELECT id FROM jobs WHERE state='submitted' ORDER BY submitted"):
            job = self.job(row["id"])
            job.out.mkdir(parents=True, exist_ok=True)
            tasks = self.call(job, "plan")
            if isinstance(tasks, Abort):
                self.save_kstate(job)
                self.abort(job.id, tasks.reason)
                continue
            try:
                self.add_tasks(job, tasks or [])
            except ValueError as error:
                self.save_kstate(job)
                self.abort(job.id, f"plan: {error}")
                continue
            self.save_kstate(job)
            self.store.update("jobs", dict(id=job.id), state="inputs")
            self.events.emit("planned", job=job.id, tasks=len(tasks or []))

    def needed_inputs(self, job):
        keys = list(self.call(job, "inputs") or [])
        if isinstance(keys, Abort):
            return keys
        for view in job.tasks.values():
            if view.state == "pending":
                keys += [k for k in view.task.inputs if k not in keys]
        return keys

    def resolve_inputs(self):
        for row in self.store.q("SELECT id, started FROM jobs WHERE state='inputs' ORDER BY submitted"):
            job = self.job(row["id"])
            keys = self.needed_inputs(job)
            if isinstance(keys, Abort):
                self.abort(job.id, keys.reason)
                continue
            missing, problem = [], None
            for key in keys:
                try:
                    if not self.ensure_input(key, job.id):
                        missing.append(key)
                except Exception as error:  # noqa: BLE001
                    problem = str(error)
                    break
            if problem:
                self.abort(job.id, problem)
            elif not missing:
                if row["started"]:
                    self.store.update("jobs", dict(id=job.id), state="running")
                    continue
                job.inputs = {k: str(self.ctx.artifact(k)) for k in keys}
                self.store.update("jobs", dict(id=job.id), state="preflight")
                self.preflights[job.id] = (self.pool.submit(self.call, job, "preflight"), job)

    def ensure_input(self, key, parent):
        """Use the normal provider path; return whether the artifact is ready now."""
        if self.ctx.artifact(key):
            return True
        provider = self.store.one("SELECT job FROM providers WHERE key=?", key)
        if provider:
            state = self.store.one("SELECT state, reason FROM jobs WHERE id=?", provider["job"])
            if state and state["state"] in TERMINAL:
                self.store.x("DELETE FROM providers WHERE key=?", key)
                raise SpecError(f"input {key}: provider job {provider['job']} ended {state['state']} ({state['reason']})")
            return False
        recipe = self.store.one("SELECT spec FROM recipes WHERE key=?", key)
        if not recipe:
            raise SpecError(f"no artifact and no recipe for input {key}")
        spec = providers.spec_for(key, json.loads(recipe["spec"]), self.ctx)
        child = self.insert_job(new_id(spec["kind"], spec.get("name")), spec, parent=parent)
        self.store.x("INSERT OR REPLACE INTO providers(key, job) VALUES(?, ?)", key, child)
        self.events.emit("input-wait", job=parent, key=key, provider=child)
        return False

    def home_task(self, task):
        """Retarget only task placement and binaries, preserving each input's source commit."""
        keys = {}
        for key in task.inputs:
            if not key.startswith("binary:"):
                continue
            row = self.store.one("SELECT spec FROM recipes WHERE key=?", key)
            if not row:
                return None
            recipe = json.loads(row["spec"])
            keys[key] = self.ctx.binary(recipe["repo"], recipe["commit"], recipe["name"], arch="x86_64",
                                        **{k: recipe[k] for k in ("package", "example", "bin", "features", "dirty")
                                           if k in recipe})
        if not keys:
            return None
        encoded = json.dumps(task.to_dict())
        for old, new in keys.items():
            encoded = encoded.replace(old, new)
        home = Task.from_dict(json.loads(encoded))
        home.arch = "x86_64"
        home.hosts = [name for name in (task.hosts or []) if name != "ec2"] or None
        home.remote_argv = None
        home.meta["moved_binaries"] = keys
        return home

    def collect_preflights(self):
        for job_id, (future, job) in list(self.preflights.items()):
            if not future.done():
                continue
            del self.preflights[job_id]
            result = future.result()
            self.save_kstate(job)
            if isinstance(result, Abort):
                self.events.emit("preflight-abort", job=job_id, reason=result.reason)
                self.abort(job_id, f"preflight: {result.reason}")
            else:
                self.store.update("jobs", dict(id=job_id), state="running", started=self.clock())
                self.events.emit("preflight-ok", job=job_id)

    # ------------------------------------------------------------------ tasks
    def poll_tasks(self, force=False):
        rows = self.store.q("SELECT * FROM tasks WHERE state='running' OR "
                            "(state='pending' AND reason LIKE 'start uncertain:%')")
        by_host = {}
        for row in rows:
            by_host.setdefault(row["host"], []).append(row)
        remote_cpu = self.__dict__.setdefault("remote_cpu", {})
        for unit in set(remote_cpu) - {row["unit"] for row in rows}:
            del remote_cpu[unit]   # ended
        for name, items in by_host.items():
            host = self.host(name)
            if host is None or not host.up:
                continue
            if host.kind != "local" and not (force or self._due(f"poll:{name}", self.remote_poll_interval(items))):
                continue
            launcher = self.launchers[name]
            try:
                states = launcher.poll([(r["unit"], self.lab_dir(r)) for r in items])
            except Exception as error:  # noqa: BLE001
                self.log(f"poll {name}: {error}")
                continue
            for row in items:
                # The task-local GPU watcher survives a daemon restart and writes its cause
                # before killing its entire unit (including itself, so rc.json can be absent).
                task_spec = json.loads(row["spec"]) if host.kind == "local" else {}
                if host.kind == "local" and (gpu_lane(task_spec.get("gpu")) == "5080"
                                             or task_spec.get("gpu_share", False)):
                    try:
                        fault = json.loads(Path(self.lab_dir(row), "gpu-failure.json").read_text())
                    except (OSError, ValueError):
                        fault = None
                    if fault:
                        self.gpu.stop_gpu_tasks(self.gpu.lane_key(name, gpu_lane(task_spec.get("gpu"))),
                                                dict(source="watchdog", line=fault["reason"]),
                                                reason=fault["reason"])
                        continue
                rc, alive = states.get(row["unit"], (None, True))
                if rc and rc.get("gpu_failure"):
                    self.gpu.stop_gpu_tasks(self.gpu.lane_key(name, gpu_lane(json.loads(row["spec"]).get("gpu"))),
                                            dict(source="watchdog", line=rc["gpu_failure"]),
                                            reason=rc["gpu_failure"])
                    continue
                if (row["reason"] or "").startswith(UNCERTAIN_START):
                    if row["unit"] not in states:
                        continue  # A missing probe answer is not evidence that the start failed.
                    if not self.reconcile_start(row, rc, alive):
                        continue
                    row = self.store.one("SELECT * FROM tasks WHERE job=? AND name=?", row["job"], row["name"])
                boot = getattr(states, "boot", None)
                if rc is not None:
                    self.task_ended(row, rc, boot=boot)
                elif not alive:
                    ran = (getattr(states, "pids", {}).get(row["unit"]) or {}).get("boot_id")
                    why = self.shutdown_kill(row, ran, boot)
                    if why:
                        self.task_lost(row, f"{why} (gone without rc.json)", blameless=True, outcome="host-reboot")
                    else:
                        self.task_lost(row, "unit/process gone without rc.json")
                else:
                    self.note_wait(row, getattr(states, "waits", {}).get(row["unit"]))
                    if host.kind != "local":
                        cpu = getattr(states, "cpu", {}).get(row["unit"])
                        if cpu is not None:
                            # runwatch.py reads it as a local unit's cgroup reading: (when, usec)
                            remote_cpu[row["unit"]] = (self.clock() - cpu[1], int(cpu[0] * 1e6))
                        self.note_released(row, getattr(states, "released", {}).get(row["unit"]))
                        if not frozen_info(row):
                            self.fetch_async(row)  # off the loop; S3 checkpoint copies ride along

    def note_wait(self, row, wait):
        """Keep what a running task's wrapper waits for (snaprun.py write_wait, read by the poll) in
        its live column as `wrapper_wait` = {what, holder, since}, and drop it when the poll finds none.
        `lab status` shows it; the task makes no progress meanwhile, and its idle CPU raises the run
        watch's `idle` event."""
        if row["state"] != "running":
            return
        try:
            polled = json.loads((row["live"] if "live" in row.keys() else None) or "{}")
        except ValueError:
            polled = {}
        has_wait = isinstance(wait, dict) and wait.get("what")
        if not has_wait and not (isinstance(polled, dict) and "wrapper_wait" in polled):
            return   # nothing to note or clear: no store read
        current = self.store.one("SELECT live FROM tasks WHERE job=? AND name=?", row["job"], row["name"])
        live = json.loads((current and current["live"]) or "{}")
        live = live if isinstance(live, dict) else {}
        if has_wait:
            entry = dict(what=str(wait["what"])[:200], holder=str(wait.get("holder") or "")[:300],
                         since=wait.get("since") if isinstance(wait.get("since"), (int, float)) else None)
            if live.get("wrapper_wait") == entry:
                return
            live["wrapper_wait"] = entry
            self.log(f"{row['job']}/{row['name']} waits inside its wrapper for {entry['what']}"
                     + (f" (held by {entry['holder']})" if entry["holder"] else ""))
        elif "wrapper_wait" in live:
            live.pop("wrapper_wait")
        else:
            return
        self.store.update("tasks", dict(job=row["job"], name=row["name"]), live=json.dumps(live))

    def note_released(self, row, text):
        """Keep a remote multi-instance task's released instances (RELEASE_FILE text from the
        status poll) in its live column, as the union of every set read: sets only grow, so a
        missing, failed or garbled read keeps the last known set."""
        if row["state"] != "running" or text is None:
            return
        count = Task.from_dict(json.loads(row["spec"])).instances
        found = parse_released(text, count)
        if not found:
            return
        key = dict(job=row["job"], name=row["name"])
        current = self.store.one("SELECT live FROM tasks WHERE job=? AND name=?", row["job"], row["name"])
        live = json.loads((current and current["live"]) or "{}")
        known = released_indices(live.get("released"), count)
        if found <= known:
            return
        live["released"] = sorted(known | found)
        self.store.update("tasks", key, live=json.dumps(live))
        self.history.released(current_row(self.store, row), found)

    def track_releases(self):
        """Note when each instance of a local multi-instance task is first seen released (its
        RELEASE_FILE); remote ones come through note_released."""
        if not self._due("releases", float(self.inv.get("release_poll_s", 5))):
            return
        for row in self.store.q("SELECT * FROM tasks WHERE state='running' AND exec_id IS NOT NULL"):
            host = self.host(row["host"])
            if host is None or host.kind != "local":
                continue
            count = Task.from_dict(json.loads(row["spec"])).instances
            if count > 1:
                self.history.released(row, read_released(Path(self.lab_dir(row), RELEASE_FILE), count))

    def task_ended(self, row, rc, boot=None):
        """`boot`: the host's boot id at the poll that read `rc` (None if unknown)."""
        job = self.job(row["job"])
        task = Task.from_dict(json.loads(row["spec"]))
        view = job.tasks[row["name"]]
        host = self.host(row["host"])
        reason = None
        if host and host.kind != "local":
            fetched = self.fetch_result(row, final=True)
            if fetched is None:
                self.fetch_async(row, final=True)  # a later poll finishes the task
                return
            if not fetched[0]:
                self.log(f"fetch {job.id}/{view.name}: {fetched[1]}; will retry")
                return  # Keep the rc and remote outputs until a complete fetch succeeds.
        code = rc.get("rc", 1)
        if code != 0 and (code < 0 or rc.get("cancelled")):   # a signal death: was it the host's shutdown?
            why = self.shutdown_kill(row, rc.get("boot_id"), boot)
            if why:
                self.task_lost(row, f"{why} (exit {code})", blameless=True, outcome="host-reboot")
                return
        state = "done" if code == 0 else ("cancelled" if rc.get("cancelled") else "failed")
        if state == "done" and task.done_marker and not (view.out / task.done_marker).exists():
            state, reason = "failed", f"exit 0 but no done marker {task.done_marker}"
        if state == "done" and task.fail_marker and (view.out / task.fail_marker).exists():
            # A census run that fails a staged liveness check writes run/FAILED and still exits 0.
            try:
                first = (view.out / task.fail_marker).read_text(errors="replace").strip().splitlines()[0]
            except (OSError, IndexError):
                first = "present"
            state, reason = "failed", f"{task.fail_marker}: {first}"[:300]
        if state == "done":
            for key, relative in task.produces.items():
                try:
                    self.register_artifact(key, view.out / relative, job.id)
                except OSError as error:
                    state, reason = "failed", f"artifact {key}: {error}"
        elapsed = rc.get("ended", self.clock()) - (row["started"] or self.clock()) - frozen_seconds(row, self.clock())
        # systemd's RuntimeMaxSec keeps counting while paused, including across daemon restarts.
        timing_elapsed = (rc.get("ended", self.clock()) - row["started"]
                          if row["launcher"] == "systemd" and row["started"] is not None else elapsed)
        if task.meta.get("timing_for") and state != "done" and task.timeout_h \
                and timing_elapsed >= task.timeout_h * 3600 - QUICK_SLACK_S:
            state, reason = "failed", timing_limit_reason(task)
        elif task.quick and state != "done" and task.timeout_h \
                and elapsed >= task.timeout_h * 3600 - QUICK_SLACK_S:
            state, reason = "failed", quick_limit_reason(task, elapsed)  # systemd's RuntimeMaxSec got there first
        elif row["launcher"] == "systemd" and state == "cancelled" and task.timeout_h \
                and timing_elapsed >= task.timeout_h * 3600 - QUICK_SLACK_S:
            # RuntimeMaxSec's SIGTERM reaches taskwrap as a cancel; nobody cancelled it (RENDER-OFFDESK:
            # two render checks read "cancelled" at exactly their 90 min cap).
            state, reason = "failed", timeout_limit_reason(task, timing_elapsed)
        if reason is None and state != "done":
            reason = f"exit {code}"
        self.store.update("tasks", dict(job=row["job"], name=row["name"]), state=state, rc=code,
                          finished=rc.get("ended", self.clock()), reason=reason)
        outcome = state if state in ("done", "cancelled") else (
            "limit" if (reason or "").startswith((QUICK_LIMIT, "timing phase exceeded", TIMEOUT_LIMIT)) else "failed")
        self.history.close(row["job"], row["name"], outcome, reason, rc=rc, state=state)
        if host and host.kind != "local":
            self.cleanup_task(row)
        # Measured peak beside the ask, so kind defaults (`[build] mem_gb`) can follow real use.
        self.events.emit("task-done" if state == "done" else "task-failed", job=job.id, task=row["name"],
                         host=row["host"], rc=code, reason=reason, kind=job.kind,
                         mem_gb=task.mem_gb, mem_peak_gb=rc.get("mem_peak_gb"))
        self.after_task(job.id, row["name"])

    def task_lost(self, row, reason, *, replacement=None, blameless=False, outcome=None):
        """A running task lost its host. `blameless` (a spot loss, or an EC2 down labd chose): the
        host went away, not the task, so it requeues whatever its retries, and the attempt it lost
        is not counted. `outcome` overrides the history outcome (a planned EC2 down: "lost")."""
        moving, fetched = replacement is not None, True
        task = Task.from_dict(json.loads(row["spec"]))
        host = self.host(row["host"])
        self.fence_fetch(row)
        if moving:
            try:
                self.launchers[row["host"]].stop(row["unit"], self.lab_dir(row))
            except Exception as error:  # noqa: BLE001
                self.log(f"tail stop {row['job']}/{row['name']}: {error}")
                return False
        fetch_error = None
        if host and host.kind != "local" and host.up:
            try:
                self.fetch_task(row)  # Retain the latest checkpoint before a retry changes hosts.
                self.cleanup_task(row)
            except Exception as error:  # noqa: BLE001
                self.log(f"lost task fetch {row['job']}/{row['name']}: {error}")
                fetched = False
                fetch_error = f"; fetch failed: {error}"[:300]
        outcome = outcome or ("tail-move" if moving else "spot-loss" if blameless else "lost")
        if moving and fetched:
            task = replacement
        if moving or blameless or row["attempts"] <= task.retries:
            if task.resume_argv:
                task.argv = task.resume_argv
            changes = dict(attempts=max(0, row["attempts"] - 1), finished=None) if moving or blameless else {}
            self.store.update("tasks", dict(job=row["job"], name=row["name"]), state="pending",
                              spec=json.dumps(task.to_dict()), reason=f"requeued: {reason}", **changes)
            self.history.close(row["job"], row["name"], outcome, f"requeued: {reason}{fetch_error or ''}",
                               state="pending")
            self.events.emit("requeued", job=row["job"], task=row["name"], host=row["host"], reason=reason)
            return fetched
        self.store.update("tasks", dict(job=row["job"], name=row["name"]), state="lost",
                          finished=self.clock(), reason=reason)
        self.history.close(row["job"], row["name"], outcome, f"{reason}{fetch_error or ''}", state="lost")
        self.events.emit("task-lost", job=row["job"], task=row["name"], host=row["host"], reason=reason)
        self.after_task(row["job"], row["name"])
        return False

    def after_task(self, job_id, name):
        job = self.job(job_id)
        if job.status not in ("running", "inputs", "preflight"):
            return
        if self.check_stops(job):
            return
        self.handle(job, self.call(job, "progress", job.tasks[name]))

    def fire_stop(self, job, result):
        job.state.setdefault("_lab_stop", {})["fired"] = result
        self.save_kstate(job)
        self.events.emit("stopped", job=job.id, **result)
        self.abort(job.id, result["reason"], final="done" if result["action"] == "finish" else "aborted",
                   outcome="stopped-early")

    def check_stops(self, job):
        """Evaluate mirrored census output, and schedule due local hooks off the loop."""
        if not job.spec.get("stop"):
            return False
        try:
            result = (evaluate(job, self.kinds[job.kind].census_runs(job, self.ctx))
                      if any("when" in rule for rule in job.spec["stop"]) else None)
        except Exception as error:  # noqa: BLE001 - bad conditions are visible job errors
            reason = f"stop rule error: {error}"
            self.log(f"{job.id}: {reason}")
            self.events.emit("stop-error", job=job.id, reason=reason)
            self.abort(job.id, reason)
            return True
        if result:
            self.fire_stop(job, result)
            return True
        if self.band_stops(job):
            return True
        state = job.state.setdefault("_lab_stop", {}).setdefault("hooks", {})
        now = self.clock()
        for index, rule in enumerate(job.spec["stop"]):
            key = (job.id, index)
            if "hook" not in rule or key in self.stop_hooks:
                continue
            if str(index) in state and now - state[str(index)] < rule["every_min"] * 60:
                continue
            state[str(index)] = now
            self.stop_hooks[key] = self.pool.submit(run_hook, rule, job.out)
        self.save_kstate(job)
        return False

    def band_stops(self, job):
        """Band stop rules (stops.validate_band): each start_library pair whose paired delta every
        band rule has decided ends early, its tasks stopped the way a finish stop stops them
        (graceful, checkpoints kept, outcome stopped-early); the other pairs run on. The job ends
        as usual once nothing is left to run. True when a rule error aborted the job."""
        if not any("band" in rule for rule in job.spec["stop"]):
            return False
        decided = job.state.setdefault("_lab_stop", {}).setdefault("band", {})
        try:
            found = band_decisions(job, self.kinds[job.kind].census_runs(job, self.ctx), decided)
        except Exception as error:  # noqa: BLE001 - a broken band rule is a visible job error
            reason = f"stop rule error: band: {error}"
            self.log(f"{job.id}: {reason}")
            self.events.emit("stop-error", job=job.id, reason=reason)
            self.abort(job.id, reason)
            return True
        for unit, verdict in found.items():
            decided[unit] = verdict
            reason = verdict["reason"][:300]
            for row in self.store.q("SELECT * FROM tasks WHERE job=? AND state IN ('pending', 'running')", job.id):
                if str(json.loads(row["spec"]).get("meta", {}).get("seed")) != unit:
                    continue
                if row["state"] == "running" or (row["reason"] or "").startswith(UNCERTAIN_START):
                    self.stop_task(row, "cancelled", reason, outcome="stopped-early")
                else:
                    self.store.update("tasks", dict(job=job.id, name=row["name"]), state="skipped", reason=reason)
                self.events.emit("band-stopped", job=job.id, task=row["name"], pair=unit, reason=reason)
            self.log(f"{job.id}: {reason}")
        if found:
            self.save_kstate(job)
        return False

    def collect_stop_hooks(self):
        for (job_id, index), future in list(self.stop_hooks.items()):
            if not future.done():
                continue
            del self.stop_hooks[job_id, index]
            job = self.job(job_id)
            try:
                result = future.result()
            except Exception as error:  # noqa: BLE001 - a bad hook means continue
                reason = f"stop hook {index}: {error}"
                self.log(f"{job_id}: {reason}")
                self.events.emit("stop-hook-error", job=job_id, rule=index, reason=reason)
                continue
            if result and job.status == "running":
                self.fire_stop(job, dict(rule=index, action=result["action"], reason=result["reason"]))

    def handle(self, job, result):
        self.save_kstate(job)
        if isinstance(result, Abort):
            self.abort(job.id, result.reason)
        elif isinstance(result, Spawn):
            try:
                self.add_tasks(job, result.tasks)
            except ValueError as error:
                self.abort(job.id, f"spawn: {error}")
                return
            self.events.emit("spawned", job=job.id, tasks=[t.name for t in result.tasks])
            if any(not self.ctx.artifact(k) for t in result.tasks for k in t.inputs):
                self.store.update("jobs", dict(id=job.id), state="inputs")

    def register_artifact(self, key, source, job_id):
        from .core import binary_key  # noqa: F401 - keys are opaque here
        if not source.is_file():
            raise OSError(f"missing {source}")
        destination = self.paths.cache / "artifacts" / safe_key(key) / source.name
        destination.parent.mkdir(parents=True, exist_ok=True)
        temporary = destination.with_name(f".{source.name}.tmp")
        subprocess.run(["cp", "--reflink=auto", "-p", str(source), str(temporary)], check=True)
        temporary.replace(destination)
        meta = {}
        if (source.parent / "meta.json").is_file():
            meta = json.loads((source.parent / "meta.json").read_text())
        from .snaprun import sha256
        self.store.x("INSERT OR REPLACE INTO artifacts(key, path, sha256, meta, created) VALUES(?, ?, ?, ?, ?)",
                     key, str(destination), sha256(destination), json.dumps(dict(meta, job=job_id)), self.clock())
        self.events.emit("artifact", job=job_id, key=key, path=str(destination))

    def cadence(self):
        interval = self.inv.get("progress_s", 60)
        now = self.clock()
        for row in self.store.q("SELECT id, last_progress FROM jobs WHERE state='running'"):
            if now - (row["last_progress"] or 0) < interval:
                continue
            self.store.update("jobs", dict(id=row["id"]), last_progress=now)
            job = self.job(row["id"])
            for view in job.tasks.values():
                if view.state == "running" and view.task.liveness:
                    self.check_liveness(job, view)
            job = self.job(row["id"])
            if job.status == "running":
                if not self.check_stops(job):
                    self.handle(job, self.call(job, "progress", None))

    def quick_timeouts(self):
        """Quick and timing tasks end at their cap on every launcher (including setsid)."""
        now = self.clock()
        for row in self.store.q("SELECT * FROM tasks WHERE state='running'"):
            task = Task.from_dict(json.loads(row["spec"]))
            if not (task.quick or task.meta.get("timing_for")) or not task.timeout_h or row["started"] is None:
                continue
            if frozen_info(row):
                continue  # the clock does not run while frozen
            elapsed = now - row["started"] - frozen_seconds(row, now)
            if elapsed < task.timeout_h * 3600:
                continue
            reason = timing_limit_reason(task) if task.meta.get("timing_for") else quick_limit_reason(task, elapsed)
            self.stop_task(row, "failed", reason)   # stop_task closes its execution as a limit
            self.events.emit("task-failed", job=row["job"], task=row["name"], host=row["host"], reason=reason)
            self.after_task(row["job"], row["name"])

    def check_liveness(self, job, view):
        row = self.store.one("SELECT * FROM tasks WHERE job=? AND name=?", job.id, view.name)
        spec = view.task.liveness
        host = self.host(row["host"])
        out = view.out
        live = json.loads(row["live"] or "{}")
        now = self.clock()
        if live.get("frozen"):
            return  # paused: a frozen task cannot grow output; the thaw moves `since` on by the frozen time
        if host and host.kind != "local" and spec.get("minute_file"):
            seen = self.fetch_seen.get((job.id, view.name))
            if seen is None or seen[0][:3] != (row["started"], False, row["host"]) \
                    or seen[0][3] == live.get("fetch"):
                # Time spent waiting for a mirror cannot be evidence of a stalled simulator.
                live["since"] = now
                self.store.update("tasks", dict(job=job.id, name=view.name), live=json.dumps(live))
                return
            live["fetch"] = seen[0][3]
        if host and host.kind != "local" and not spec.get("minute_file"):
            script = hostos.output_signature_script(host, self.remote_out(host, job, view))
            done = self.transports[host.name].run(script, timeout=30)
            signature = done.stdout.split() if done.returncode == 0 else None
        elif spec.get("minute_file"):
            try:
                match = re.search(r"\bminute=(\d+)", (out / spec["minute_file"]).read_text())
                signature = int(match[1]) if match else None
            except OSError:
                signature = None
        else:
            signature = Context.output_signature([str(out / p) for p in spec.get("paths", ["**/*"])])
        if signature is not None and signature != live.get("sig"):
            live.update(sig=signature, since=now)
            self.store.update("tasks", dict(job=job.id, name=view.name), live=json.dumps(live))
            return
        self.store.update("tasks", dict(job=job.id, name=view.name), live=json.dumps(live))
        since = live.get("since") or row["started"] or now
        if now - since >= float(spec.get("stall_min", 30)) * 60:
            reason = f"stalled: no output growth for {spec.get('stall_min', 30)} min"
            self.stop_task(row, "stalled", reason)
            self.events.emit("task-stalled", job=job.id, task=view.name, reason=reason)
            self.after_task(job.id, view.name)

    def remote_out(self, host, job, view):
        if not view.out.is_relative_to(job.out):
            # A tree job writes to a literal local folder (kinds/command.py): elsewhere it writes
            # under the job's folder there and is mirrored home into that folder.
            return f"{host.root}/jobs/{job.id}/{view.name}"
        relative = view.out.relative_to(job.out)
        return f"{host.root}/jobs/{job.id}/{relative.as_posix()}"

    def mirror_args(self, row, final):
        """What a mirror of this task's outputs needs, read on the daemon thread."""
        host = self.host(row["host"])
        job = self.job(row["job"])
        view = job.tasks[row["name"]]
        return dict(host=host.name, transport=self.transports[host.name], remote=self.remote_out(host, job, view),
                    local=view.out, batch=view.task.meta.get("remote_paths", {}) if view.task.meta.get("batch") else None,
                    lab=(self.lab_dir(row), job.out / ".lab" / view.name) if final else None,
                    ckpt=self.ckpt_policy(host, job, view.task, final))

    def ckpt_policy(self, host, job, task, final):
        """Which checkpoints a mirror brings home. None: everything (LAN hosts, unchanged).

        EC2 egress is billed (2026-10-20: ~200 GB in a week, nearly all census checkpoints), so
        an EC2 mirror is compressed and leaves `ckpt/` behind unless asked: `mode` "all" (the
        task or job spec says fetch_checkpoints = true; and the progress mirrors of an instance
        without S3, where home holds the only copy a spot loss leaves) or "filtered" with
        `newest` (each run's newest complete checkpoint: a final mirror of fetch_checkpoints =
        "newest") and `wanted` (a final mirror's listed checkpoint dirs). A blocking fetch
        (loss, tail move, EC2 down) adds the newest, since the task may resume at home next."""
        if host is None or host.kind != "ec2":
            return None
        want = task.fetch_checkpoints if task.fetch_checkpoints not in (None, False) \
            else job.spec.get("fetch_checkpoints", False)
        if want is True or want == "all":
            return dict(mode="all")
        if final:
            return dict(mode="filtered", newest=want == "newest",
                        wanted=[str(p) for p in want] if isinstance(want, (list, tuple)) else [])
        if self.ec2.s3(host.name) is None:
            return dict(mode="all")
        return dict(mode="filtered", newest=False, wanted=[])

    @staticmethod
    def mirror(args):
        """rsync a task's outputs home (only changed files); no store access, so a worker may run it.

        Returns dict(bytes=received over the wire (0 when unmeasured), seen={run_rel: name} of
        the host's newest complete checkpoints, listed before the copy, or None when unlisted).
        Listing first keeps S3 behind home's census: a checkpoint that completed before the
        census was copied cannot be ahead of it."""
        policy, transport = args.get("ckpt"), args["transport"]
        moved, seen = 0, None
        if policy is None:
            transport.get(args["remote"], args["local"])
        elif policy["mode"] == "all":
            moved += transport.get(args["remote"], args["local"], compress=True) or 0
        else:
            done = transport.run(transfer.checkpoint_list_script(args["remote"], policy["wanted"]), timeout=120)
            if done.returncode:
                raise RuntimeError(f"checkpoint listing failed: {done.stderr.strip()[-300:]}")
            listing = transfer.parse_checkpoint_list(done.stdout)
            seen = listing["newest"]
            moved += transport.get(args["remote"], args["local"], exclude=("ckpt/",), compress=True) or 0
            dirs = set(listing["wanted"])
            if policy["newest"]:
                dirs |= {f"{rel}/ckpt/{name}" for rel, name in seen.items()}
            if dirs:
                moved += transport.get(args["remote"], args["local"], compress=True, paths=sorted(dirs)) or 0
        manifest_path = Path(args["local"]) / "batch/batch.json"
        if args["batch"] is not None and manifest_path.is_file():
            manifest = json.loads(manifest_path.read_text())
            manifest["lab_paths"] = args["batch"]
            manifest_path.write_text(json.dumps(manifest, indent=2) + "\n")
        if args["lab"]:
            if policy is None:
                transport.get(*args["lab"])
            else:
                moved += transport.get(*args["lab"], compress=True) or 0
        return dict(bytes=moved, seen=seen)

    def record_mirror(self, key, host_name, result, what, seen_valid=True):
        """Daemon thread: count a mirror's egress (EC2 only) and remember the host's newest checkpoints."""
        if not result:
            return
        try:
            if result.get("bytes"):
                host = self.host(host_name)
                if host is not None and host.kind == "ec2":
                    budget.record_transfer(self.store, self.clock(), self.ec2.s.get("instance"), result["bytes"],
                                           f"{what} {key[0]}/{key[1]}")
            if seen_valid and result.get("seen") is not None:
                self.store.kv_set(f"ckptseen:{key[0]}:{key[1]}", result["seen"])
        except Exception as error:  # noqa: BLE001 - accounting never fails a mirror
            self.log(f"record mirror {key[0]}/{key[1]}: {type(error).__name__}: {error}")

    def fetch_task(self, row, final=False):
        """Mirror outputs now (blocking): only a loss, a tail move and EC2 down use this. From
        EC2 it brings each run's newest checkpoint too: the task may resume at home next."""
        self.fence_fetch(row)
        host = self.host(row["host"])
        if not host or host.kind == "local":
            return
        args = self.mirror_args(row, final)
        if args.get("ckpt") and args["ckpt"]["mode"] == "filtered":
            args["ckpt"] = dict(args["ckpt"], newest=True)
        result = self.mirror(args)
        self.record_mirror((row["job"], row["name"]), host.name, result, "fetch")

    def fence_fetch(self, row):
        """Invalidate earlier mirrors before another attempt takes ownership of the outputs."""
        key = (row["job"], row["name"])
        self.fetch_epoch[key] = self.fetch_epoch.get(key, 0) + 1
        self.fetch_waiting.pop(key, None)
        self.fetched.pop(key, None)
        self.fetch_seen.pop(key, None)

    def fetch_async(self, row, final=False):
        """Mirror a remote task's outputs in a transfer worker; at most one per task and
        [lab] fetch_workers in all. On an S3-capable instance a progress mirror also copies
        each run's newest mirrored checkpoint to S3 (in-region). False when not started."""
        key = (row["job"], row["name"])
        if key in self.fetches and (not final or self.fetches[key][1]):
            return False
        previous = self.fetch_waiting.get(key)
        self.fetch_waiting[key] = (dict(row), final or bool(previous and previous[1]))
        self.start_fetches()
        return key in self.fetches

    def start_fetches(self):
        """FIFO service across polls/hosts, with final mirrors ahead of progress mirrors."""
        for key, (row, final) in sorted(list(self.fetch_waiting.items()), key=lambda item: not item[1][1]):
            if len(self.fetches) >= self.fetch_limit:
                break
            if key in self.fetches:
                continue
            del self.fetch_waiting[key]
            current = self.store.one("SELECT * FROM tasks WHERE job=? AND name=?", *key)
            if current is None or (current["started"], current["host"]) != (row["started"], row["host"]) \
                    or (not final and current["state"] != "running"):
                continue
            self.start_fetch(row, final)

    def start_fetch(self, row, final):
        key = (row["job"], row["name"])
        args = self.mirror_args(row, final)
        s3 = None if final else self.ec2.s3(args["host"])
        if s3:
            args.update(s3=s3, job=row["job"], task=row["name"], timeout=float(self.inv.ec2.get("s3_timeout_s", 900)),
                        known=self.store.kv_get(f"s3ckpt:{row['job']}:{row['name']}", {}))
        self.fetch_seq += 1
        token = (row["started"], final, row["host"], self.fetch_seq, self.fetch_epoch.get(key, 0))
        self.fetches[key] = token
        self.xfer.submit(self._fetch_worker, key, token, args)

    def _fetch_worker(self, key, token, args):
        pushed, error, moved = {}, None, None
        stage = None
        publish = []
        try:
            # Separate inodes even when cp falls back from reflinks: no worker can mutate
            # the live outputs. Seeding preserves rsync's incremental network transfers.
            stage = Path(tempfile.mkdtemp(prefix=".lab-fetch-", dir=Path(args["local"]).parent))
            staged = dict(args)
            staged["local"] = stage / "out"
            staged["local"].mkdir()
            if Path(args["local"]).is_dir():
                subprocess.run(["cp", "-a", "--reflink=auto", f"{args['local']}/.", str(staged["local"])],
                               check=True, capture_output=True, timeout=270)
            publish.append((staged["local"], Path(args["local"])))
            if args["lab"]:
                staged["lab"] = (args["lab"][0], stage / "lab")
                publish.append((stage / "lab", Path(args["lab"][1])))
            moved = self.mirror(staged)
            if staged.get("s3"):
                pushed = self.push_checkpoints(staged, (moved or {}).get("seen"))
        except Exception as failure:  # noqa: BLE001
            error = f"{type(failure).__name__}: {failure}"
        self.done.put(("fetch", key, token, args["host"], error, pushed, stage, publish, moved))

    @staticmethod
    def push_checkpoints(args, seen=None):
        """Copy each run's newest checkpoint to S3 from the instance (in-region), unless S3
        already has it: the ones the host listed before this mirror (`seen`), else the ones
        home just mirrored. Either way S3 is never ahead of home's census."""
        if seen is None:
            _, checkpoints, _ = transfer.resume_plan(args["local"])
            seen = {rel: item[1] for rel, item in checkpoints.items()}
        items = [(rel, name) for rel, name in sorted(seen.items()) if args["known"].get(rel) != name]
        if not items:
            return {}
        bucket, region = args["s3"]
        done = args["transport"].run(transfer.s3_push_script(bucket, region, args["job"], args["task"],
                                                             args["remote"], items), timeout=args["timeout"])
        return transfer.parse_pushed(done.stdout)

    @staticmethod
    def put_file(path, destination):
        """Move a staged file into place. The stage sits beside the outputs folder, so a target
        on another drive (the job's records under the checkout, outputs under /build) cannot be
        renamed into: copy it beside the target first, then rename, so the target is never half
        written."""
        try:
            os.replace(path, destination)
        except OSError as failure:
            if failure.errno != errno.EXDEV:
                raise
            part = destination.with_name(destination.name + ".lab-part")
            shutil.copy2(path, part)
            os.replace(part, destination)

    def finish_fetch(self, key, token, host, error, pushed, stage, publish, moved=None):
        valid = self.fetches.get(key) == token and self.fetch_epoch.get(key, 0) == token[4]
        if self.fetches.get(key) == token:
            del self.fetches[key]
        row = self.store.one("SELECT * FROM tasks WHERE job=? AND name=?", *key)
        valid = valid and row is not None and (row["started"], row["host"]) == (token[0], token[2])
        # The bytes crossed the wire whether or not this attempt still owns the outputs.
        self.record_mirror(key, host, moved, "final mirror" if token[1] else "mirror",
                           seen_valid=valid and error is None)
        try:
            if not valid:
                return
            if error is None:
                # The daemon owns publication as well as sqlite. Rename files only after
                # accepting this attempt's token; a fenced worker leaves no live writes.
                for source, target in publish:
                    target.mkdir(parents=True, exist_ok=True)
                    for path in sorted(source.rglob("*")):
                        destination = target / path.relative_to(source)
                        if path.is_dir():
                            destination.mkdir(parents=True, exist_ok=True)
                        else:
                            self.put_file(path, destination)
                self.fetch_seen[key] = (token, self.clock())
        except Exception as failure:  # noqa: BLE001
            error = f"publish: {type(failure).__name__}: {failure}"
        finally:
            if stage is not None:
                shutil.rmtree(stage)
        if token[1]:  # a final fetch: the next tick polls that host again and finishes the task there
            self.fetched[key] = (token, error)
            self.timers.pop(f"poll:{host}", None)
        if error:
            self.log(f"fetch {key[0]}/{key[1]}: {error}")
        if pushed:
            mark = f"s3ckpt:{key[0]}:{key[1]}"
            self.store.kv_set(mark, dict(self.store.kv_get(mark, {}), **pushed))
            self.events.emit("s3-checkpoint", job=key[0], task=key[1], host=host, checkpoints=pushed)

    def fetch_result(self, row, final):
        """(ok, error) of the last finished mirror of this kind for this attempt, consumed; None if
        none finished yet."""
        key = (row["job"], row["name"])
        result = self.fetched.get(key)
        if result is None or result[0][:3] != (row["started"], final, row["host"]):
            return None
        del self.fetched[key]
        return (result[1] is None, result[1])

    def abandon_fetch(self, row, rc, why):
        """A stopped remote task finishes without its final output (finish_jobs): any fetch still in
        flight is fenced off, its rc recorded (1 when the host left none), its remote folder removed."""
        key = (row["job"], row["name"])
        self.fence_fetch(row)
        self.stopped_tries.pop(key, None)
        code = (rc or {}).get("rc", 1)
        self.store.update("tasks", dict(job=row["job"], name=row["name"]), rc=code)
        self.history.late_rc(row["job"], row["name"], code)
        self.cleanup_task(row)
        self.log(f"stopped task {row['job']}/{row['name']}: final output not fetched ({why})")
        self.events.emit("fetch-abandoned", job=row["job"], task=row["name"], host=row["host"], why=why)

    def cleanup_task(self, row):
        host = self.host(row["host"])
        job = self.job(row["job"])
        remote = self.remote_out(host, job, job.tasks[row["name"]])
        try:
            done = self.transports[host.name].run(
                f"rm -rf -- {shlex.quote(remote)} {shlex.quote(self.lab_dir(row))}\n")
            if done.returncode:
                self.log(f"remote cleanup {job.id}/{row['name']}: {done.stderr.strip()}")
        except Exception as error:  # noqa: BLE001
            self.log(f"remote cleanup {job.id}/{row['name']}: {error}")

    def running_task(self, row):
        """A running task row's Task, with the instances its launcher has released (Task.released;
        hosts.py header). A local task's RELEASE_FILE is read from its lab dir; a remote task's
        comes from the last status polls, kept in its live column (note_released)."""
        task = Task.from_dict(json.loads(row["spec"]))
        host = self.host(row["host"])
        if task.instances > 1 and row["state"] == "running" and host:
            if host.kind == "local":
                task.released = read_released(Path(self.lab_dir(row), RELEASE_FILE), task.instances)
            else:
                try:
                    live = json.loads(row["live"] or "{}")
                except ValueError:
                    live = {}
                task.released = released_indices(live.get("released") if isinstance(live, dict) else None,
                                                 task.instances)
        return task

    def usage(self, skip_claim=None):
        """Charges per host: running and start-uncertain tasks, staging tasks and EC2 tail-move
        claims (labkit/ec2.py) not yet charged otherwise; `skip_claim` (job, name) leaves one out."""
        usage = {h.name: Usage() for h in self.hosts()}
        guard = getattr(self, "gpu", None)
        joinable = guard.joinable() if guard is not None else set()   # idle exclusive holders (gpuguard idle_tick)
        for row in self.store.q("SELECT job, name, state, host, grp, spec, live FROM tasks WHERE state='running' OR "
                                "(state='pending' AND reason LIKE 'start uncertain:%')"):
            if row["host"] in usage:
                task = self.running_task(row)
                usage[row["host"]].add(task, row["grp"])
                if (row["job"], row["name"]) in joinable and row["state"] == "running":
                    usage[row["host"]].gpu_joinable.append(task)
                if paused_info(row):   # paused: its threads are free for everyone; memory and GPU stay
                    usage[row["host"]].release(task, row["grp"])
        for stage in self.staging.values():  # a staging task holds its place
            if stage.host in usage:
                usage[stage.host].add(stage.task, stage.group)
        self.ec2.charge_claims(usage, skip=skip_claim)  # a tail move's room, from decision to start
        return usage

    def book_threads(self, row, task, job_spec):
        """Book a pending task at the threads it was measured to use (LAB-IDLE, 2026-12-07: eidolon showed
        24/24 threads booked at load 8, wardian 8/12 at load ~2). Task.threads becomes the booking, the ask
        stays in meta threads_asked (labkit/learn.py booked_threads: repeated clean runs of its key used
        far fewer). A quiet task (a timing, a hard thread need: hosts.threads_hard) and an A/B arm keep
        their ask, and say why in meta threads_hard. Each pass starts again from the ask, so a retry or a
        changed history books afresh. The spec is written only when the booking changes."""
        if (row["job"], row["name"]) in self.staging or (row["reason"] or "").startswith(UNCERTAIN_START):
            return
        before = (task.threads, task.meta.get("threads_asked"), task.meta.get("threads_learned"),
                  task.meta.get("threads_hard"))
        asked = asked_threads(task)
        task.threads = asked
        for key in ("threads_asked", "threads_learned", "threads_hard"):
            task.meta.pop(key, None)
        hard = threads_hard(task, job_spec, self.inv.hosts)
        if hard:
            task.meta["threads_hard"] = hard
        elif task.meta.get("kind") != "ab":
            kind, job_name, _, _ = self.job_facts(row["job"])
            if self.learner.version is None:
                self.learner.refresh()
            keys = self.learner.keys(task, job_spec, job_name, kind)
            booked, note = booked_threads(self.learner.model, keys, asked, task.instances, task)
            if booked < asked:
                task.threads = booked
                task.meta["threads_asked"] = asked
                task.meta["threads_learned"] = note
        after = (task.threads, task.meta.get("threads_asked"), task.meta.get("threads_learned"),
                 task.meta.get("threads_hard"))
        if after != before:
            self.store.update("tasks", dict(job=row["job"], name=row["name"]), spec=json.dumps(task.to_dict()))

    def idle_unmeasured(self, host):
        """Debit every new launch since the CPU sample began, plus uploads not yet running.
        Include finished/paused launches conservatively until the next sample; restart-safe.
        """
        if not host.idle_overcommit or host.cpu_sample_at is None:
            return 0
        rows = self.store.q("SELECT spec FROM tasks WHERE host=? AND (started>=? OR "
                            "(state='pending' AND reason LIKE 'start uncertain:%'))",
                            host.name, host.cpu_sample_at)
        return (sum(json.loads(row["spec"])["threads"] for row in rows)
                + sum(stage.task.threads for stage in self.staging.values() if stage.host == host.name))

    def schedule(self):
        self.evictions.begin()
        self.local_load()
        self.learner.refresh()
        self.learn_memo.clear()
        usage = self.usage()
        live_mem = mem_available_gb()
        rows = self.store.q(
            "SELECT t.*, j.priority AS jp, j.kind AS jk, j.spec AS js FROM tasks t JOIN jobs j ON t.job=j.id "
            "WHERE t.state='pending' AND j.state='running' ORDER BY j.submitted, t.seq, j.id")
        # Stable sorting preserves FIFO when job + task priorities are equal.
        rows = [(row, Task.from_dict(json.loads(row["spec"]))) for row in rows]
        for index, (row, task) in enumerate(rows):
            # A task moved to the 5080 that is pending again (a retry) asks for its own lane again.
            if (task.meta.get("gpu_moved") or task.meta.get("gpu_given")) and (row["job"], row["name"]) not in self.staging \
                    and not (row["reason"] or "").startswith(UNCERTAIN_START):
                if task.meta.get("gpu_moved"):
                    task = unmoved_task(task)
                task.meta.pop("gpu_given", None)
                self.store.update("tasks", dict(job=row["job"], name=row["name"]), spec=json.dumps(task.to_dict()))
                rows[index] = (row, task)
        # Tasks planned before kinds marked themselves (build lane) take their job's kind.
        quick_min = self.inv.get("quick_timeout_min", 15)
        specs = {}
        for row, task in rows:
            task.meta.setdefault("kind", row["jk"])
            job_spec = specs.setdefault(row["job"], json.loads(row["js"] or "{}"))
            # quick = true on the job spec applies to all its tasks; quick tasks get the time cap.
            # A source archive (a seconds-long `git archive`) takes the quick lane too, so a full
            # desktop never holds the builds and the EC2 instance that wait on it.
            task.quick = bool(task.quick or job_spec.get("quick")
                              or any(key.startswith("source:") for key in task.produces or {}))
            if task.quick:
                task.timeout_h = quick_timeout_h(task, quick_min)
            # LAB-IDLE (2026-12-07): a task that asks for any card shares whichever card it gets, as it
            # already did off the desktop (moved_task: a remote card is always shared) under the default
            # budget when it declared none. Only a timing job, a task naming its card and gpu_fallback =
            # false (none of them any-card) hold a card alone; the 5080 stays one task by its own rule.
            if any_card(task, job_spec) and not task.gpu_share and (row["job"], row["name"]) not in self.staging \
                    and not (row["reason"] or "").startswith(UNCERTAIN_START):
                task.gpu_share = True
                task.vram_gb = task.vram_gb or self.gpu.default_vram()
                self.store.update("tasks", dict(job=row["job"], name=row["name"]), spec=json.dumps(task.to_dict()))
            self.book_threads(row, task, job_spec)
        rows.sort(key=lambda item: item[0]["jp"] + item[1].priority, reverse=True)
        # job/task of each reserved task, for a wait reason naming what holds a backfill back.
        owners = {id(task): f"{row['job']}/{row['name']}" for row, task in rows}
        states = {}
        reservations = {}
        ends = {}  # host -> running_ends, read once per pass for the backfill rule
        exclusive_waiters = set()  # (host, lane); priority/FIFO order above governs each pass
        disk_claims = self.disk_claims_now()   # remote host -> GB its tasks may write since free space was read
        now = self.clock()
        idle_spent = {h.name: self.idle_unmeasured(h) for h in self.hosts()}
        idle_factor = float(self.inv.get("idle_overcommit_timeout_factor", 1.5))
        slot_cap, slot_commits = self.slot_use()
        target_cap, target_users = self.shared_target_use()
        self.preempt.begin()
        self.history.dep_wait.clear()
        claimed = self.ec2.claimed()
        reserve_hosts, gpu_for, waiters, l3_waiters = self.gpu_reserve_waiters(rows, specs, states, usage, claimed)
        for row, task in rows:
            if (row["job"], row["name"]) in self.staging or (row["reason"] or "").startswith(UNCERTAIN_START):
                continue
            if (row["job"], row["name"]) in claimed:
                continue  # an EC2 tail move starts it on its claimed host (Ec2Pool.keep_claims)
            priority = row["jp"] + task.priority
            # None: this task may freeze lower-priority work; False: its job did not opt in.
            refusal = self.preempt.refusal(specs[row["job"]], task,
                                           self.preempt_h(task, row["job"]) if specs[row["job"]].get("preempt") else None)
            key = dict(job=row["job"], name=row["name"])
            self.store.update("tasks", key, reason=None)
            if specs[row["job"]].get("paused"):
                self.store.update("tasks", key, reason=f"paused (lab resume {row['job']})")
                continue
            if row["job"] not in states:
                states[row["job"]] = {r["name"]: r["state"] for r in self.store.q(
                    "SELECT name, state FROM tasks WHERE job=?", row["job"])}
            if any(states[row["job"]].get(d) != "done" for d in task.deps):
                self.history.dep_wait.add((row["job"], row["name"]))
                if task.meta.get("timing_for"):
                    self.store.update("tasks", key, reason=f"timing phase: waiting for {task.meta['timing_for']}")
                elif task.meta.get("prebuild"):
                    self.store.update("tasks", key, reason=f"prebuild phase: waiting for {task.meta['prebuild']}")
                else:
                    running = [d for d in task.deps if states[row["job"]].get(d) != "done"]
                    self.store.update("tasks", key, reason=f"waiting for {', '.join(running)} to finish (dependency)")
                continue
            # Tasks with local inputs try local hosts first; CPU-only work tries eidolon first and the
            # desktop last (labkit/hosts.py cpu_host_order); otherwise most free threads first.
            free_now = lambda h: (  # noqa: E731
                h.usable - usage[h.name].threads - (h.external_threads if h.external_load else 0))
            candidates = cpu_host_order(task, self.hosts(), free_now, usage)
            # The order before the policy, for the reserve's "sent to" note: it names a move only
            # where most-free order would have put the reserve host first.
            most_free = [h.name for h in sorted(self.hosts(), key=lambda h: -free_now(h))]
            if task.meta.get("prebuild_for"):
                target = self.store.one("SELECT spec FROM tasks WHERE job=? AND name=?",
                                        row["job"], task.meta["prebuild_for"])
                gpu_task = Task.from_dict(json.loads(target["spec"]))
                candidates = [h for h in candidates if could_ever_fit(gpu_task, h)]
            elif task.meta.get("prebuild") or task.meta.get("timing_for"):
                previous = task.meta.get("timing_for") or task.meta["prebuild"]
                built = self.store.one("SELECT host FROM tasks WHERE job=? AND name=?",
                                       row["job"], previous)
                # Compiled files are host-local. A retry must not silently run elsewhere.
                candidates = [h for h in candidates if h.name == built["host"]]
                phase = "timing phase" if task.meta.get("timing_for") else "GPU phase"
                self.store.update("tasks", key, reason=f"{phase}: waiting for admission on {built['host']}")
            if same_host(task, specs[row["job"]]):
                bound = same_host_bind(task, self.job_places(row["job"], row["name"]), self.inv.hosts)
                if bound:
                    candidates = [h for h in candidates if h.name == bound]
                # A timing job lands on a reference host (hosts.toml timing_named_only) only by name.
                candidates = [h for h in candidates if timing_host_ok(task, h)]
            # Remote disk (disk_refusal): a host short of free space at its labd root is skipped.
            disk_notes = {h.name: why for h in candidates
                          for why in [self.disk_refusal(task, h, disk_claims.get(h.name, 0.0))] if why}
            if disk_notes:
                candidates = [h for h in candidates if h.name not in disk_notes]
            closed = []
            guard_reasons = {}
            idle_reasons = {}
            causes = {}  # host -> why a thread wait was refused there (the reason only; nothing reads it)
            moved = moved_host = moved_from = None   # the GPU fallback: this pass's moved task, its host, the refuser
            requested = task
            if task.gpu:
                # LAB-ANY-GPU: a task that asked for any card (gpu = true) takes the 5090 only while it is
                # really free; otherwise the first other card that can run it now (labkit/gpuguard.py).
                anywhere = any_card(task, specs[row["job"]])
                # Can a lane's host start the moved task now: threads, memory, L3, its upload slot, its
                # disk and the reservations there. A lane refused here passes to the next one (LAB-SCHED).
                room = lambda option, target: self.fallback_room(  # noqa: E731
                    option, target, usage, live_mem, disk_claims, reservations, ends, now, row["job"])
                for h in candidates:
                    if could_ever_fit(task, h):
                        lane_key = (h.name, gpu_lane(task.gpu))
                        reason = (self.gpu.idle_reason(task, h) or f"waiting for an earlier exclusive GPU task on {h.name}"
                                  if task.gpu_share and lane_key in exclusive_waiters
                                  else self.gpu.any_card_refusal(task, h, usage[h.name]) if anywhere
                                  else self.gpu.admission(task, h, usage[h.name]))
                        if reason and moved is None:
                            # The 5090 refused it for VRAM: another open lane may take it (labkit/gpuguard.py).
                            option, target, note = self.gpu.fallback(task, h, usage, reason, specs[row["job"]], room,
                                                                     owner=f"{row['job']}/{row['name']}")
                            if option is not None:
                                moved, moved_host, moved_from = option, target, h
                            elif note:
                                reason = f"{reason}; {note}"
                        elif not reason and anywhere and moved is None and not room(task, h):
                            # LAB-SCHED: the 5090 is free but its host has no room for the task now (threads,
                            # memory, L3 or a reservation): the other open cards are tried in this pass. None
                            # can take it: it stays a candidate here and waits (or reserves) as before.
                            try:
                                crowded = misfit(task, h, usage[h.name], live_mem if h.kind == "local" else None)
                                crowded = f"waiting: {h.name} has no room for it now ({crowded or 'behind a reservation'})"
                                option, target, _ = self.gpu.fallback(task, h, usage, crowded, specs[row["job"]], room,
                                                                      owner=f"{row['job']}/{row['name']}")
                            except Exception as error:  # noqa: BLE001 - never stops the pass
                                self.log(f"any-card fallback {row['job']}/{row['name']}: {type(error).__name__}: {error}")
                                option = None
                            if option is not None:
                                moved, moved_host, moved_from = option, target, h
                                guard_reasons[h.name] = crowded
                        if not task.gpu_share and moved is None:
                            exclusive_waiters.add(lane_key)   # a moved exclusive task waits on no 5090
                        if reason:
                            closed.append(h)
                            guard_reasons[h.name] = reason
                candidates = [h for h in candidates if h not in closed]
                if moved is not None:
                    task, candidates = moved, [moved_host]
                    why = self.disk_refusal(moved, moved_host, disk_claims.get(moved_host.name, 0.0))
                    if why:
                        disk_notes[moved_host.name] = why
                        candidates = []
                elif anywhere and candidates:
                    task.meta["gpu_given"] = gpu_lane(task.gpu)   # the 5090, free: shown as given
            # A local build or test needs a build slot: one per distinct commit (jobs at one commit share
            # a slot). With every slot taken by other commits it waits here, holding no reservation,
            # rather than waiting inside snaprun on threads it was charged for.
            slot = task.meta.get("slot")
            if slot and slot_cap and slot not in slot_commits and len(slot_commits) >= slot_cap:
                candidates = [h for h in candidates if h.kind != "local"]
                if not candidates:
                    self.store.update("tasks", key, reason=f"waiting for a build slot ({len(slot_commits)}/{slot_cap} "
                                      "in use by other commits)")
                    continue
            # A host's shared targets ("SHARED_TARGETS" above): all held, the task goes elsewhere or waits,
            # and its reason names the targets' holders.
            target_notes = {}
            if holds_shared_target(task):
                target_notes = {h.name: f"{h.name}: all {target_cap} shared targets held by "
                                        f"{', '.join(target_users[h.name])}"
                                for h in candidates
                                if h.kind != "local" and len(target_users.get(h.name, ())) >= target_cap}
                candidates = [h for h in candidates if h.name not in target_notes]
            # Desktop GPU reserve (labkit/reserve.py): a CPU task that can run elsewhere tries the other
            # hosts first; none starts there into the reserve, or reserves it, while one of its GPU tasks
            # waits. A task that can run only there is never held: priority and reservations decide.
            owner = f"{row['job']}/{row['name']}"
            gpu_here = {h.name for h in reserve_hosts if reserve.gpu_task_of(task, h, gpu_for.get(owner))}
            had_note = task.meta.pop("placement_note", None) is not None
            away = None   # (reserve host, why, the order before) when it was moved last
            mobile = set()   # reserve hosts this CPU task could leave for another host
            if reserve_hosts and not same_host(task, specs[row["job"]]):
                for h in reserve_hosts:
                    if h.name in gpu_here or not any(c.name == h.name for c in candidates) \
                            or not reserve.can_leave(task, h, candidates):
                        continue
                    mobile.add(h.name)
                    why = reserve.busy_reason(task, h, usage[h.name], live_mem, waiters[h.name],
                                              reserve.running_gpu(h, usage[h.name]),
                                              any(o in l3_waiters for o in waiters[h.name]))
                    if why:
                        away = (h, why, most_free if not task.gpu else [c.name for c in candidates])
                        candidates = [c for c in candidates if c.name != h.name] + [h]
            held_on = {h.name for h in reserve_hosts if waiters[h.name] and h.name in mobile}
            for host in candidates:
                if host.kind != "local" and self.backing_off(host.name):
                    continue  # repeated transport failures: treated as down until the backoff ends
                # A preempting task may use threads of tasks already frozen below its priority.
                view = self.preempt.view(usage[host.name], host, priority) if refusal is None else usage[host.name]
                group = fits(task, host, view, live_mem if host.kind == "local" else None)
                idle_reason = None
                if group is None:
                    causes.setdefault(host.name, misfit(task, host, view, live_mem if host.kind == "local" else None))
                    # This path sees full charges, never the preemptor's discounted view.
                    idle_max_h = float(self.inv.get("idle_overcommit_max_h", 1))
                    idle_h = (self.idle_h(task, host, row["job"], idle_max_h)
                              if host.idle_overcommit else task.est_h)
                    group, idle_reason = idle_overcommit_fit(
                        task, host, usage[host.name], live_mem if host.kind == "local" else None,
                        max_threads=int(self.inv.get("idle_overcommit_max_threads", 8)),
                        max_h=idle_max_h, hours=idle_h,
                        margin=float(self.inv.get("idle_overcommit_margin_threads", 1)),
                        now=now, max_age=float(self.inv.get("probe_s", 300)),
                        unmeasured=idle_spent[host.name])
                    if idle_reason:
                        idle_reasons[host.name] = idle_reason
                    if group is None:
                        continue
                    view = usage[host.name]
                if host.kind != "local" and self.stage_busy(host.name):
                    # One upload at a time per remote host; the task keeps its choice of host.
                    self.store.update("tasks", key, reason=f"waiting for the upload slot on {host.name}")
                    break
                if host.name in held_on and not reserve.keeps_reserve(
                        task, host, view, group, live_mem if host.kind == "local" else None,
                        any(o in l3_waiters for o in waiters[host.name])):
                    continue   # a GPU task waits here: the reserve stays free (the reason is set below)
                # A quick task never waits behind a reservation (its own pool is above usable).
                # Other backfill, including equal priority, may start on a reserved host only where
                # it cannot delay any reserved start (EASY backfill): it ends by that start, or the
                # reserved task still fits then with this one still running. It may take another L3
                # group for that. A small GPU task may pass CPU-only reservations (the GPU lane).
                if host.name in reservations and (idle_reason or not task.quick):
                    # An idle-overcommit task may run to its capped timeout, so it must end by then.
                    # Otherwise the span is the learned bound once earned, else est_h (labkit/learn.py).
                    hours = idle_h if idle_reason else self.admission_h(task, host, row["job"])
                    span_h = hours * (idle_factor if idle_reason else 1.0) if hours else hours
                    late = late_reservations(reservations[host.name], span_h, now)
                    blockers = [other for _, other in late]
                    if late and not idle_reason:
                        # Idle-overcommit tasks borrow unmeasured CPU, so they keep the first rule only.
                        if host.name not in ends:
                            ends[host.name] = self.running_ends(host, now)
                        memory = live_mem if host.kind == "local" else None
                        group, blockers = self.backfill_group(task, host, view, group, late, usage[host.name],
                                                              ends[host.name], memory)
                    if blockers and (idle_reason or not gpu_lane_ok(
                            task, host, group, usage[host.name], blockers,
                            int(self.inv.get("gpu_lane_max_threads", 8)))):
                        causes.setdefault(host.name, blockers)
                        if idle_reason:
                            idle_reasons[host.name] = "idle overcommit: would overlap a reserved start"
                        continue
                if idle_reason:
                    task.meta["idle_overcommit"] = idle_reason
                    # The cap is the span admission used (idle_h: est_h, raised to a longer
                    # learned bound, never lowered), so the task ends by that span.
                    task.timeout_h = min(task.timeout_h or idle_h * idle_factor, idle_h * idle_factor)
                # A cargo task kept home because a remote host lacks labd's toolchain says so (lab status).
                barred = toolchain_note(task, self.hosts()) if host.kind == "local" and task_toolchain(task) else None
                if barred:
                    task.meta["toolchain_note"] = f"on {host.name}: {barred}"
                # A task sent past the reserve host says why (lab status), when that host came first before.
                sent = (away is not None and host.name != away[0].name and host.name in away[2]
                        and away[2].index(away[0].name) < away[2].index(host.name))
                if sent:
                    task.meta["placement_note"] = f"sent to {host.name}: {away[1]}"
                if self.launch(row, task, host, group):
                    usage[host.name].add(task, group)
                    if host.kind != "local":
                        disk_claims[host.name] = disk_claims.get(host.name, 0.0) + self.disk_need_gb(task, host)
                    idle_spent[host.name] += task.threads
                    if idle_reason or barred or sent or had_note:
                        self.store.update("tasks", key, spec=json.dumps(task.to_dict()))
                    if sent:
                        self.events.emit("sent-away", job=row["job"], task=row["name"], host=host.name,
                                         instead_of=away[0].name, why=away[1])
                    for h in reserve_hosts:
                        if h.name in gpu_here and owner in waiters[h.name]:
                            waiters[h.name].remove(owner)
                    if slot and host.kind == "local":
                        slot_commits.add(slot)
                    if host.kind != "local" and holds_shared_target(task):
                        target_users.setdefault(host.name, []).append(owner)
                    if host.kind == "local":
                        live_mem -= task.mem_gb
                    if view is not usage[host.name]:
                        self.preempt.adopt(host, priority, (row["job"], row["name"]))
                break
            else:
                if moved is not None:
                    # A move holds no reservation: unplaced this pass, it waits for the 5090 as before.
                    reason = (f"{guard_reasons[moved_from.name]}; not moved to the {gpu_lane(moved.gpu)}: "
                              f"no room for it on {moved_host.name} now")
                    self.store.update("tasks", key, reason=reason + self.gpu_evict_note(
                        row, requested, moved_from, usage[moved_from.name], live_mem, reason))
                    continue
                note = refusal or None
                if disk_notes:
                    note = "; ".join(n for n in (note, *disk_notes.values()) if n)
                if target_notes:
                    note = "; ".join(n for n in (note, *target_notes.values()) if n)
                if idle_reasons:
                    note = "; ".join(f"{name}: {reason}" for name, reason in idle_reasons.items())
                    if refusal:
                        note += f"; {refusal}"
                barred = toolchain_note(task, self.hosts()) if task_toolchain(task) else None
                if barred:
                    note = "; ".join(n for n in (note, barred) if n)
                if away is not None:
                    note = "; ".join(n for n in (note, f"not on {away[0].name}: {away[1]}") if n)
                if refusal is None:
                    # A preemptor never freezes its way into a reserve kept for a waiting GPU task.
                    open_hosts = [h for h in candidates if h.name not in held_on]
                    placed, preempt_note = self.preempt.place(row, task, priority, open_hosts, usage, reservations, live_mem)
                    note = "; ".join(n for n in (note, preempt_note) if n) or None
                    if placed:
                        idle_spent[placed[0].name] += task.threads
                        usage[placed[0].name].add(task, placed[1])
                        if placed[0].kind == "local":
                            live_mem -= task.mem_gb
                        continue
                eligible = [h for h in candidates if h.up and could_ever_fit(task, h)
                            and (not task.l3 or h.groups)]
                if not eligible and not any(h.up and could_ever_fit(task, h) for h in closed) \
                        and not barred and not disk_notes and not target_notes:
                    # No host can take it now (a pinned host down, every host out of reach): say why.
                    try:
                        why = no_host_reason(self, task)
                    except Exception as error:  # noqa: BLE001 - never stops the pass
                        why = f"waiting: no host can take it now ({type(error).__name__}: {error})"
                    self.store.update("tasks", key, reason=why + (f"; {note}" if note else ""))
                    continue
                # While a GPU task waits on a reserve host, a CPU task neither waits in line there nor
                # reserves it (its reservation would hold the GPU task's start back): it is held.
                held = [h for h in eligible if h.name in held_on]
                if held and len(held) < len(eligible):
                    eligible = [h for h in eligible if h.name not in held_on]
                    held = []
                if not eligible and any(h.up and could_ever_fit(task, h) for h in closed):
                    host = next(h for h in closed if h.up and could_ever_fit(task, h))
                    reason = guard_reasons[host.name]
                    self.store.update("tasks", key, reason=reason + self.gpu_evict_note(
                        row, task, host, usage[host.name], live_mem, reason))
                elif not eligible and barred:
                    # Pinned to hosts that lack labd's toolchain: say so instead of waiting silently.
                    self.store.update("tasks", key, reason=f"waiting for labd's toolchain: {barred}")
                elif not eligible and disk_notes:
                    self.store.update("tasks", key, reason="waiting for disk space: " + note)
                elif not eligible and target_notes:
                    self.store.update("tasks", key, reason="waiting for a shared target: " + note)
                elif held:
                    host = held[0]
                    self.store.update("tasks", key, reason=reserve.hold_reason(host, waiters[host.name])
                                      + (f"; {note}" if note else ""))
                elif eligible and all(gpu_waiting(task, h, usage[h.name]) for h in eligible):
                    # Only the GPU is taken: holding CPUs for it would stall CPU work for nothing.
                    host = eligible[0]
                    reason = self.gpu.idle_reason(task, host) or f"waiting for the GPU on {host.name}"
                    self.store.update("tasks", key, reason=reason + (f"; {note}" if note else "")
                                      + self.gpu_evict_note(row, task, host, usage[host.name], live_mem, reason))
                elif eligible and task.quick:
                    # Quick tasks hold no reservation: their pool turns over within the time cap.
                    self.store.update("tasks", key, reason=f"waiting for {task.threads} threads on "
                                      f"{eligible[0].name} (quick pool)" + (f"; {note}" if note else ""))
                elif eligible:
                    # Only reserve capacity labd can eventually free. Outside memory and CPU
                    # load have no release estimate; reserving for them would stall an idle host.
                    reservable = [h for h in eligible if h.kind != "local" or
                                  task.mem_gb <= live_mem + usage[h.name].mem - h.reserve_mem_gb]
                    if not reservable:
                        host = eligible[0]
                        self.store.update("tasks", key,
                                          reason=f"waiting for {task.mem_gb:g} GB live memory on {host.name}"
                                          + (f"; {note}" if note else "")
                                          + self.evictions.ask(host, row["job"], task.name, "live-memory"))
                        continue
                    cpu_reservable = [h for h in reservable if fits(task, h, Usage()) is not None]
                    if not cpu_reservable:
                        host = reservable[0]
                        self.store.update("tasks", key,
                                          reason=f"waiting for outside load to drop on {host.name} "
                                          f"({host.external_threads:g} threads busy outside labd)"
                                          + (f"; {note}" if note else ""))
                        continue
                    host = cpu_reservable[0]
                    reservations.setdefault(host.name, []).append(
                        (priority, self.reservation_start(task, host, live_mem, now), task))
                    cause = (causes[host.name] if host.name in causes else
                             misfit(task, host, usage[host.name], live_mem if host.kind == "local" else None))
                    self.store.update("tasks", key,
                                      reason=f"waiting for {task.threads} threads on {host.name} (reserved)"
                                      + wait_cause(cause, owners) + (f"; {note}" if note else ""))
        # Keep the normal admission reason (VRAM, CPU, upload, hold) visible with its phase.
        # Never prefix an uncertain start: its prefix is part of crash reconciliation.
        for row, task in rows:
            if not (task.meta.get("prebuild_for") or task.meta.get("prebuild")
                    or task.meta.get("timing_for") or task.meta.get("timing")):
                continue
            current = self.store.one("SELECT state, reason FROM tasks WHERE job=? AND name=?",
                                     row["job"], row["name"])
            reason = current["reason"] or "waiting for admission"
            if current["state"] != "pending" or reason.startswith((UNCERTAIN_START, "prebuild phase:", "GPU phase:", "timing phase:")):
                continue
            phase = ("prebuild phase" if task.meta.get("prebuild_for") else
                     "timing phase" if task.meta.get("timing_for") else "GPU phase")
            self.store.update("tasks", dict(job=row["job"], name=row["name"]), reason=f"{phase}: {reason}")
        self.reservations = reservations
        # Wait clocks, `stuck` and safe widening (labkit/stuck.py); it never raises into the pass.
        self.wait_clock.pass_end(usage, live_mem, set(self.staging) | set(claimed))
        self.run_watch.pass_end()   # overrun, idle and failed-test alarms of running tasks; never raises
        self.history.waits(self.clock())
        self.preempt.thaw_pass(self.usage)

    def fallback_room(self, option, target, usage, live_mem, disk_claims, reservations, ends, now, job_id):
        """May GPU fallback option `option` start on `target` now: it fits there, and the start is not
        held back by the host's upload slot, transport backoff, disk or an earlier task's reservation
        (the checks the placement loop below makes once a host is chosen). `ends` is the pass's cache.
        A failure here refuses the lane and is logged: it never stops the pass."""
        try:
            return self._fallback_room(option, target, usage, live_mem, disk_claims, reservations, ends, now, job_id)
        except Exception as error:  # noqa: BLE001
            self.log(f"fallback room on {target.name}: {type(error).__name__}: {error}")
            return False

    def _fallback_room(self, option, target, usage, live_mem, disk_claims, reservations, ends, now, job_id):
        memory = live_mem if target.kind == "local" else None
        group = fits(option, target, usage[target.name], memory)
        if group is None:
            return False
        if target.kind != "local" and (self.backing_off(target.name) or self.stage_busy(target.name)):
            return False
        if self.disk_refusal(option, target, disk_claims.get(target.name, 0.0)):
            return False
        if target.name in reservations and not option.quick:
            late = late_reservations(reservations[target.name], self.admission_h(option, target, job_id), now)
            if late:
                if target.name not in ends:
                    ends[target.name] = self.running_ends(target, now)
                group, blockers = self.backfill_group(option, target, usage[target.name], group, late,
                                                      usage[target.name], ends[target.name], memory)
                if blockers and not gpu_lane_ok(option, target, group, usage[target.name], blockers,
                                                int(self.inv.get("gpu_lane_max_threads", 8))):
                    return False
        return True

    def gpu_evict_note(self, row, task, host, usage, live_mem, reason):
        lane = gpu_lane(task.gpu)
        if host.kind != "local" or not any(config.gpu == lane for config in host.evict):
            return ""
        # Fault holds, probe errors and the display's Godot guard cannot be helped by an unload.
        # Live memory is not asked to fit: an idle ComfyUI holding the card holds RAM too, and the
        # unload is what frees both (LAB-SCHED: asking only when RAM already fit never asked then; a
        # render waited 2.4 h). Threads, labd's memory budget and L3 room must fit, as an unload
        # cannot help those. A ComfyUI with work in its queue is never asked (evict.py, release).
        if (reason.startswith((f"waiting for {lane} VRAM:", "waiting for the GPU on ",
                               "waiting for an earlier exclusive GPU task on ", "waiting behind exclusive "))
                and fits(replace(task, gpu=False, gpu_share=False), host, usage) is not None):
            return self.evictions.ask(host, row["job"], task.name, "gpu-wait", lane, task.vram_gb)
        return ""

    def job_places(self, job_id, name):
        """(host, group) of a job's other tasks that run, ran or are staging: a same-host job's anchor."""
        rows = self.store.q("SELECT name, host, grp FROM tasks WHERE job=? AND name!=? AND host IS NOT NULL AND "
                            "(state IN ('running', 'done') OR (state='pending' AND reason LIKE ?)) ORDER BY started",
                            job_id, name, UNCERTAIN_START + "%")
        places = [(r["host"], r["grp"]) for r in rows]
        return places + [(stage.host, stage.group) for key, stage in self.staging.items()
                         if key[0] == job_id and key[1] != name]

    def slot_use(self):
        """([build] slots, the commits of running local tasks that hold a build slot)."""
        from .kinds.build import DEFAULT_SLOTS
        cap = max(0, int(self.inv.build.get("slots", DEFAULT_SLOTS)))
        local = {h.name for h in self.hosts() if h.kind == "local"}
        commits = set()
        for row in self.store.q("SELECT spec, host FROM tasks WHERE state='running'"):
            if row["host"] in local:
                slot = json.loads(row["spec"]).get("meta", {}).get("slot")
                if slot:
                    commits.add(slot)
        return cap, commits

    def shared_target_use(self):
        """([lab] shared_targets, {remote host: [job/task of each running task there holding one]})."""
        cap = max(1, int(self.inv.get("shared_targets", SHARED_TARGETS)))
        remote = {h.name for h in self.hosts() if h.kind != "local"}
        users = {}
        for row in self.store.q("SELECT job, name, spec, host FROM tasks WHERE state='running'"):
            if row["host"] in remote and holds_shared_target(Task.from_dict(json.loads(row["spec"]))):
                users.setdefault(row["host"], []).append(f"{row['job']}/{row['name']}")
        return cap, users

    def running_ends(self, host, now):
        """([(task, stored group, estimated end or None)] for labd's running tasks on `host`, the Usage
        of its paused ones). Overdue estimates slide to now + overdue_grace_min; a frozen task's end
        is unknown (None), as is an unestimated one's. Paused tasks hold memory and GPU slots but no
        threads, with no known end."""
        running = []
        paused = Usage()
        for row in self.store.q("SELECT job, name, state, host, spec, grp, started, live, exec_id FROM tasks "
                                "WHERE state='running' AND host=?", host.name):
            other = self.running_task(row)
            if paused_info(row):
                paused.add(other, row["grp"])
                paused.release(other, row["grp"])
                continue
            # A frozen task's end is unknown (it holds its threads for everyone but a preemptor).
            end = self.predicted_end(row, other, host, now) if not frozen_info(row) else None
            if end is not None and end <= now:
                end = now + float(self.inv.get("overdue_grace_min", 30)) * 60
            running.append((other, row["grp"], end))
        return running, paused

    # ------------------------------------------------------------------ learned run times
    def job_facts(self, job_id):
        """(kind, name, spec dict, out) of a job, cached (none of them change once planned)."""
        facts = self.job_facts_cache.get(job_id)
        if facts is None:
            row = self.store.one("SELECT kind, name, spec, out FROM jobs WHERE id=?", job_id)
            try:
                spec = json.loads(row["spec"] or "{}") if row else {}
            except ValueError:
                spec = {}
            facts = (row["kind"], row["name"], spec, row["out"]) if row else (None, None, {}, None)
            if len(self.job_facts_cache) > 2000:
                self.job_facts_cache.clear()
            self.job_facts_cache[job_id] = facts
        return facts

    def learned(self, task, host, job_id, running=None):
        """labkit/learn.py's Estimate for `task` on `host` (a Host or its name): the eta (typical,
        for forecasts and running ends) and the bound (conservative, for admission; None until
        earned). `running`: the task's open execution row (or True), for a running task.
        Memoized per schedule pass."""
        name = host if isinstance(host, str) else host.name
        # A running simulation's eta counts from now: memoize it for 10 s at most.
        memo = (job_id, task.name, name, task.est_h, int(self.clock() // 10) if running is not None else None)
        found = self.learn_memo.get(memo)
        if found is None:
            if self.learner.version is None:
                self.learner.refresh()
            kind, job_name, spec, out = self.job_facts(job_id)
            found = self.learner.estimate(task, name, spec, job_name, kind, task_out(task, out), running)
            self.learn_memo[memo] = found
        return found

    def predicted_end(self, row, task, host, now):
        """A running task's estimated end: the end `lab estimate` set, else the learned eta (from now when a simulation reports
        its minute, else from its start, frozen time added), else started + est_h, else None.
        The caller slides an end at or before now (overdue_grace_min)."""
        if row["started"] is None:
            return None
        set_end = operator_end(row, now)   # `lab estimate`: first, ahead of the eta and est_h
        if set_end is not None:
            return set_end
        execution = None
        if row["exec_id"] is not None:
            execution = self.store.one("SELECT progress_start FROM executions WHERE id=?", row["exec_id"])
        learned = self.learned(task, host, row["job"], running=execution or True)
        if learned.usable:
            if learned.from_now:
                return now + learned.eta_h * 3600
            return row["started"] + learned.eta_h * 3600 + frozen_seconds(row, now)
        if task.est_h:
            return row["started"] + task.est_h * 3600 + frozen_seconds(row, now)
        return None

    def admission_h(self, task, host, job_id):
        """Backfill span: the learned bound on this host once earned, else est_h as given."""
        bound = self.learned(task, host, job_id).bound_h
        return bound if bound is not None else task.est_h

    def idle_h(self, task, host, job_id, max_h):
        """Idle-overcommit hours: est_h, raised to the bound when one is earned and longer. This
        lane caps the task's timeout from these hours, so a bound only ever raises them: a task
        whose est_h doesn't qualify never enters on a learned number, and one the bound shows
        longer than max_h stays out (nothing learned shortens a timeout)."""
        bound = self.learned(task, host, job_id).bound_h
        est = task.est_h
        if bound is None or not isinstance(est, (int, float)) or not math.isfinite(est) or est <= 0:
            return est
        return max(bound, est)

    def preempt_h(self, task, job_id):
        """Preemption's hours: the largest bound over every host the task could run on, when
        each has one; else est_h as given."""
        hosts = [h for h in self.hosts() if could_ever_fit(task, h)]
        bounds = [self.learned(task, h, job_id).bound_h for h in hosts]
        if hosts and all(b is not None for b in bounds):
            return max(bounds)
        return task.est_h

    def backfill_group(self, task, host, view, group, late, usage, ends, live_mem):
        """EASY backfill's second rule: the first of `placements` (from `group`) at which every
        `late` (deadline, reserved task) still fits at its reserved start with `task` running.
        Returns (that placement, []) or (group, the reserved tasks it would delay)."""
        blockers = [other for _, other in late]
        for choice in placements(task, host, view, group):
            left = [other for deadline, other in late if not self.still_fits_at(
                other, deadline, task, choice, host, usage, ends, live_mem)]
            if not left:
                return choice, []
            if choice == group:
                blockers = left
        return group, blockers

    @staticmethod
    def still_fits_at(reserved, start, task, group, host, usage, ends, live_mem):
        """Would `reserved` still fit `host` at its reserved `start` with `task` running at `group`
        then? Everything charged now stays charged except the running tasks estimated to end by
        `start` (the same estimates that set it); a local host's live memory gains theirs back and
        loses the backfill's. An unknown start is never safe."""
        if start is None:
            return False
        running, _ = ends
        then = usage.copy()
        memory = live_mem
        for other, other_group, end in running:
            if end is not None and end <= start:
                then.remove(other, other_group)
                if memory is not None:
                    memory += other.mem_gb
        then.add(task, group)
        if memory is not None:
            memory -= task.mem_gb
        return fits(reserved, host, then, memory) is not None

    def gpu_reserve_waiters(self, rows, specs, states, usage, claimed):
        """For the desktop GPU reserve (labkit/reserve.py), once per pass: the hosts that keep one, the
        GPU value of the task each pending prebuild serves ("job/name" -> gpu), and per reserve host the
        "job/name" of its GPU tasks that wait to start: deps done, not paused, staging or claimed, a
        free GPU slot of their lane there and able ever to fit the host; and the set of those that need
        one L3 group (the reserve is then kept inside one group). Fills `states` as the pass does."""
        reserve_hosts = [h for h in self.hosts() if reserve.reserve_of(h)]
        gpu_for, waiters, l3_waiters = {}, {h.name: [] for h in reserve_hosts}, set()
        if not reserve_hosts:
            return reserve_hosts, gpu_for, waiters, l3_waiters
        for row, task in rows:
            owner = f"{row['job']}/{row['name']}"
            if task.meta.get("prebuild_for"):
                target = self.store.one("SELECT spec FROM tasks WHERE job=? AND name=?",
                                        row["job"], task.meta["prebuild_for"])
                gpu_for[owner] = json.loads(target["spec"]).get("gpu") if target else None
            if not (task.gpu or gpu_for.get(owner)):
                continue
            if ((row["job"], row["name"]) in self.staging or (row["job"], row["name"]) in claimed
                    or (row["reason"] or "").startswith(UNCERTAIN_START) or specs[row["job"]].get("paused")):
                continue
            if row["job"] not in states:
                states[row["job"]] = {r["name"]: r["state"] for r in self.store.q(
                    "SELECT name, state FROM tasks WHERE job=?", row["job"])}
            if any(states[row["job"]].get(d) != "done" for d in task.deps):
                continue
            for h in reserve_hosts:
                if (reserve.gpu_task_of(task, h, gpu_for.get(owner)) and h.up and could_ever_fit(task, h)
                        and not (task.gpu and gpu_waiting(task, h, usage[h.name]))):
                    waiters[h.name].append(owner)
                    if task.l3:
                        l3_waiters.add(owner)
        return reserve_hosts, gpu_for, waiters, l3_waiters

    def reservation_start(self, task, host, live_mem, now):
        """Earliest estimated fit; overdue estimates slide, unknown ends stay charged."""
        running, paused = self.running_ends(host, now)
        for end in sorted({end for _, _, end in running if end is not None}):
            remaining = paused.copy()
            freed_mem = 0
            for other, group, finish in running:
                if finish is None or finish > end:
                    remaining.add(other, group)
                else:
                    freed_mem += other.mem_gb
            memory = live_mem + freed_mem if host.kind == "local" else None
            if fits(task, host, remaining, memory) is not None:
                return end
        return None

    def ensure_tools(self, host, transport, after=None):
        if host.name in self.tools:
            return
        for name in TOOLS:
            transport.put(self.ctx.lab_dir / name, f"{host.root}/tools/{name}")
        transport.put(self.ctx.run_study, f"{host.root}/tools/run-study.py")
        for name in ("batch.py", "study_contract.py"):
            transport.put(self.ctx.repo / "scripts/studies" / name, f"{host.root}/tools/studies/{name}")
        if after is None:
            self.tools.add(host.name)
        else:
            after.append(("tools", host.name))

    # ------------------------------------------------------------------ launch and staging
    def launch(self, row, task, host, group):
        """Local hosts launch now. A remote launch is prepared here against a Recorder and
        staged: a transfer worker uploads, then `finish_stage` (daemon thread) starts it.
        True means the task holds its place (running or staging)."""
        if (row["reason"] or "").startswith(UNCERTAIN_START):
            return False  # Reconciliation must precede even writes to launch.json or outputs.
        job = self.job(row["job"])
        view = job.tasks[row["name"]]
        remote = host.kind != "local"
        key = (job.id, task.name)
        if remote and key in self.staging:
            return False
        transport = transfer.Recorder() if remote else self.transports[host.name]
        try:
            spec, start, after = self.prepare(job, view, task, host, group, transport)
        except Exception as error:  # noqa: BLE001
            self.launch_failed(job.id, task.name, host.name, f"launch: {error}")
            return False
        if not remote:
            return self.start_unit(row["attempts"], job.id, task, host, group, spec, start)
        self.stage_seq += 1
        stage = Stage(key=key, token=self.stage_seq, host=host.name, group=group, task=task, spec=spec,
                      start=start, after=after, ops=transport.ops, nbytes=transport.bytes(),
                      transport=self.transports[host.name])
        self.staging[key] = stage
        megabytes = stage.nbytes / 1e6
        self.store.update("tasks", dict(job=job.id, name=task.name),
                          reason=f"staging on {host.name}: uploading {megabytes:.1f} MB")
        self.events.emit("staging", job=job.id, task=task.name, host=host.name, mb=round(megabytes, 2),
                         ops=len(stage.ops))
        self.xfer.submit(self._stage_worker, stage)
        return True

    def _stage_worker(self, stage):
        """Transfer thread: replay the recorded uploads; never touches the store."""
        misses = []
        try:
            transfer.replay(stage.ops, stage.transport, self.inv.lab, misses)
            error = None
        except Exception as failure:  # noqa: BLE001 - every staging failure is a transport failure
            error = str(failure) or type(failure).__name__
        self.done.put(("stage", stage, error, misses))

    def drain_transfers(self):
        """Apply finished transfers on the daemon thread (the only store writer)."""
        while True:
            try:
                item = self.done.get_nowait()
            except queue.Empty:
                self.start_fetches()
                return
            try:
                if item[0] == "stage":
                    self.finish_stage(*item[1:])
                else:
                    self.finish_fetch(*item[1:])
            except Exception:  # noqa: BLE001 - one bad result never stops the loop
                self.log(traceback.format_exc())

    def finish_stage(self, stage, error, misses):
        if self.staging.get(stage.key) is not stage:
            return  # dropped: the job aborted or the host went down meanwhile
        if misses:
            mark = f"s3ckpt:{stage.key[0]}:{stage.key[1]}"
            records = self.store.kv_get(mark, {})
            for rel in misses:
                records.pop(rel, None)
            self.store.kv_set(mark, records)
        del self.staging[stage.key]
        job_id, name = stage.key
        row = self.store.one("SELECT * FROM tasks WHERE job=? AND name=?", job_id, name)
        if row is None or row["state"] != "pending":
            return
        if error:
            delay = self.transport_failed(stage.host)
            self.store.update("tasks", dict(job=job_id, name=name),
                              reason=f"requeued: staging on {stage.host} failed; host retry in {delay:.0f} s")
            self.events.emit("stage-failed", job=job_id, task=name, host=stage.host, reason=error,
                             attempts=row["attempts"], retry_in_s=round(delay, 1))
            return
        self.backoff.pop(stage.host, None)
        for item in stage.after:
            if item[0] == "kv":
                self.store.kv_set(item[1], item[2])
            elif item[0] == "tools":
                self.tools.add(item[1])
        host = self.host(stage.host)
        if host is None or not host.up:
            self.store.update("tasks", dict(job=job_id, name=name), reason=f"staged; {stage.host} is down")
            return
        self.start_unit(row["attempts"], job_id, stage.task, host, stage.group, stage.spec, stage.start)

    def transport_failed(self, name):
        """Back off a host after a transport failure: base * 2^(n-1) up to the cap (seconds)."""
        failures = self.backoff.get(name, (0, 0))[0] + 1
        base = float(self.inv.get("transport_backoff_s", 30))
        cap = float(self.inv.get("transport_backoff_max_s", 900))
        delay = min(cap, base * 2 ** (failures - 1))
        self.backoff[name] = (failures, self.clock() + delay)
        return delay

    def backing_off(self, name):
        return self.backoff.get(name, (0, 0))[1] > self.clock()

    def stage_busy(self, name):
        return any(stage.host == name for stage in self.staging.values())

    def drop_stages(self, host=None, job=None, reason="dropped"):
        """Forget in-flight stages (their tasks stay pending); a late worker result is ignored."""
        for key, stage in list(self.staging.items()):
            if (host is not None and stage.host == host) or (job is not None and key[0] == job):
                del self.staging[key]
                if job is None:
                    self.store.update("tasks", dict(job=key[0], name=key[1]), reason=f"requeued: {reason}")

    def launch_failed(self, job_id, name, host, reason):
        self.store.update("tasks", dict(job=job_id, name=name), state="failed", host=host,
                          reason=reason, finished=self.clock())
        self.history.close(job_id, name, "failed", reason, state="failed", adopt=False)
        self.events.emit("task-failed", job=job_id, task=name, host=host, reason=reason)
        self.after_task(job_id, name)

    def start_unit(self, attempts, job_id, task, host, group, spec, start):
        """Mark running, then start the unit (a crash between the two is a lost task, never a
        duplicate). An uncertain remote start must be reconciled before staging/relaunch."""
        row = self.store.one("SELECT * FROM tasks WHERE job=? AND name=?", job_id, task.name)
        if row is not None and (row["reason"] or "").startswith(UNCERTAIN_START):
            try:
                states = self.launchers[row["host"]].poll([(row["unit"], start["lab"])])
                if row["unit"] in states:
                    self.reconcile_start(row, *states[row["unit"]])
            except Exception as error:  # noqa: BLE001
                self.log(f"reconcile start {job_id}/{task.name}: {error}")
            return False
        reason = self.gpu.admission(task, host) if task.gpu else None
        if reason:
            self.store.update("tasks", dict(job=job_id, name=task.name), reason=reason)
            return False
        if task.gpu:
            self.evictions.ask(host, job_id, task.name, "gpu-launch", gpu_lane(task.gpu), task.vram_gb)
        self.fence_fetch(dict(job=job_id, name=task.name))
        launcher = self.launchers[host.name]
        unit = unit_name(job_id, task.name)
        key = dict(job=job_id, name=task.name)
        now = self.clock()
        exec_id = self.history.open(job_id, task, host.name, group, attempts + 1, now)
        self.store.update("tasks", key, state="running", host=host.name, grp=group, unit=unit,
                          launcher=launcher.name, started=now, attempts=attempts + 1,
                          reason=running_phase_reason(task), exec_id=exec_id, wait=None,
                          live=json.dumps(dict(since=now)), spec=json.dumps(task.to_dict()))
        if task.meta.get("gpu_moved"):
            self.events.emit("gpu-moved", job=job_id, task=task.name, host=host.name,
                             lane=gpu_lane(task.gpu), why=task.meta["gpu_moved"]["why"])
            self.log(f"{job_id}/{task.name}: {moved_note(task)}")
        if task.gpu and host.kind == "local":
            job_out = self.store.one("SELECT out FROM jobs WHERE id=?", job_id)["out"]
            self.gpu.launched(job_id, task.name, spec, task.outputs or f"{job_out}/{task.name}")
        try:
            launcher.start(unit, f"{start['lab']}/launch.json", start["lab"], spec["cwd"], mem_gb=host.max_mem_gb,
                           timeout_h=task.timeout_h, taskwrap=start["taskwrap"])
        except Exception as error:  # noqa: BLE001
            if host.kind != "local" and (getattr(error, "returncode", None) == 255
                                         or isinstance(error, subprocess.TimeoutExpired)):
                delay = self.transport_failed(host.name)
                self.store.update("tasks", key, state="pending", attempts=attempts,
                                  reason=f"{UNCERTAIN_START} {error}; reconcile on {host.name}")
                self.events.emit("stage-failed", job=job_id, task=task.name, host=host.name,
                                 reason=f"start: {error}", attempts=attempts, retry_in_s=round(delay, 1))
                return False
            if isinstance(error, subprocess.TimeoutExpired):
                self.log(f"start {job_id}/{task.name} on {host.name} timed out: {error}; the poll decides")
                return True
            self.launch_failed(job_id, task.name, host.name, f"launch: {error}")
            return False
        self.events.emit("started", job=job_id, task=task.name, host=host.name,
                         group=event_group(group), unit=unit, launcher=launcher.name)
        return True

    def reconcile_start(self, row, rc, alive):
        """Adopt an observed process/result; only an explicit absence permits a fresh stage."""
        key = dict(job=row["job"], name=row["name"])
        if rc is not None or alive:
            task = Task.from_dict(json.loads(row["spec"]))
            self.store.update("tasks", key, state="running", attempts=row["attempts"] + 1,
                              reason=running_phase_reason(task))
            self.events.emit("started", job=row["job"], task=row["name"], host=row["host"],
                             unit=row["unit"], launcher=row["launcher"], reconciled=True)
            return True
        self.store.update("tasks", key, state="pending", started=None, unit=None,
                          reason="requeued: uncertain start absent on host")
        self.history.close(row["job"], row["name"], "lost", "uncertain start absent on host", state="pending")
        self.events.emit("requeued", job=row["job"], task=row["name"], host=row["host"],
                         reason="uncertain start absent on host")
        return False

    def artifact_sha(self, key, source):
        row = self.store.one("SELECT sha256 FROM artifacts WHERE key=?", key)
        if row and row["sha256"]:
            return row["sha256"]
        from .snaprun import sha256
        return sha256(source)

    def put_outputs(self, transport, job, task, local_out, out, s3):
        """Existing outputs (a retry or resume) without old checkpoints: everything outside
        `ckpt/`, and per run its newest complete checkpoint, pulled from S3 instead when S3
        holds one at least as new. True when every run has its own checkpoint there."""
        if not any(local_out.iterdir()):
            return False
        files, checkpoints, runs = transfer.resume_plan(local_out)
        records = self.store.kv_get(f"s3ckpt:{job.id}:{task.name}", {}) if s3 else {}
        pulls, covered = [], set(checkpoints)
        for rel in sorted(set(checkpoints) | set(records)):
            home, name = checkpoints.get(rel), records.get(rel)
            if name and (home is None or transfer.name_minute(name) >= home[0]):
                bucket, region = s3
                pulls.append(dict(rel=rel, local=str(local_out), remote=out, fallback=home[2] if home else [],
                                  timeout=float(self.inv.ec2.get("s3_timeout_s", 900)),
                                  pull=dict(uri=transfer.ckpt_uri(bucket, job.id, task.name, rel, name),
                                            region=region, dest=f"{out}/{rel}/ckpt/{name}")))
                covered.add(rel)
            elif home:
                files += home[2]
        transport.put_files(local_out, out, files)
        for pull in pulls:
            transport.add(("s3_ckpt", pull))
        return bool(runs) and all(rel in covered for rel in runs)

    def prepare(self, job, view, task, host, group, transport):
        """Everything a launch writes, through `transport`: the real one for a local host, a
        transfer.Recorder for a remote one. Returns (launch spec, start arguments, marks to
        apply once the uploads have landed)."""
        launcher = self.launchers[host.name]
        after = []
        local_out = view.out
        local_out.mkdir(parents=True, exist_ok=True)
        own_checkpoints = False
        s3 = self.ec2.s3(host.name)
        if host.kind == "local":
            out, jobdir, tools = str(local_out), str(job.out), str(self.ctx.lab_dir)
            run_study = str(self.ctx.run_study)
            inputs = {k: str(self.ctx.artifact(k)) for k in task.inputs}
        else:
            if not host.root:
                raise RuntimeError(f"host {host.name} has no root")
            self.ensure_tools(host, transport, after)
            out, jobdir = self.remote_out(host, job, view), f"{host.root}/jobs/{job.id}"
            tools = run_study = f"{host.root}/tools"
            run_study += "/run-study.py"
            inputs = {}
            for key in task.inputs:
                source = self.ctx.artifact(key)
                remote = f"{host.root}/artifacts/{safe_key(key)}/{source.name}"
                mark = f"uploaded:{host.name}:{key}"
                if self.store.kv_get(mark) != host.root:
                    if s3 and key.startswith("binary:"):
                        bucket, region = s3
                        transport.add(("s3_input", dict(
                            source=str(source), remote=remote, bytes=transfer.tree_size(source),
                            timeout=float(self.inv.ec2.get("s3_timeout_s", 900)),
                            fetch=dict(bucket=bucket, region=region, safe=safe_key(key), name=source.name,
                                       sha256=self.artifact_sha(key, source), dest=remote))))
                    else:
                        transport.put(source, remote)
                    after.append(("kv", mark, host.root))
                inputs[key] = remote
            # Retries and explicit resumes carry checkpoints: the newest only (transfer.resume_plan).
            own_checkpoints = self.put_outputs(transport, job, task, local_out, out, s3)
        lab = f"{jobdir}/.lab/{task.name}"

        replacements = {}
        if host.kind != "local":
            replacements[str(job.out)] = jobdir
            replacements[str(self.ctx.repo / "scripts/studies/batch.py")] = f"{tools}/studies/batch.py"
            replacements.update({str(self.ctx.artifact(k)): v for k, v in inputs.items()})

        def subst(value):
            value = str(value)
            for source in sorted(replacements, key=len, reverse=True):
                value = value.replace(source, replacements[source])
            value = str(value).replace("{out}", out).replace("{job}", jobdir).replace("{lab}", tools)
            if host.kind != "local" and host.root:
                value = value.replace("{root}", host.root)   # labd's folder there (labkit/toolchain.py homes)
            value = value.replace("{python}", launcher.python)
            return re.sub(r"\{input:([^}]+)\}", lambda m: inputs[m[1]], value)

        resuming = bool(task.resume_argv) and task.argv == task.resume_argv
        if host.kind != "local":
            for source, destination in task.files.items():
                remote = os.path.normpath(subst(destination))
                if not Path(remote).is_relative_to(Path(jobdir)):
                    raise ValueError(f"staged input escapes remote job root: {destination}")
                replacements[str(source)] = remote
                if resuming and own_checkpoints and not task.meta.get("batch") and transfer.is_checkpoint_dir(source):
                    continue  # the run resumes from its own checkpoint; the one it started from stays home
                if Path(source).is_dir():
                    transport.put_dir(source, remote)
                else:
                    transport.put(source, remote)
        port = task.meta.get("portable")
        if port and host.kind == "local":
            # LAB_FILES here too (kinds/command.py FILES_DIR): each file of the list form of `files`,
            # used in place, is linked under the job's folder by its name, where a run elsewhere has it.
            for source, destination in task.files.items():
                if not destination.startswith(FILES_DIR + "/"):
                    continue
                place = Path(subst(destination))
                if place.is_symlink() and os.readlink(place) != str(source):
                    place.unlink()
                if not place.is_symlink() and not place.exists():
                    place.parent.mkdir(parents=True, exist_ok=True)
                    place.symlink_to(source)
        if port and host.kind != "local":
            # A tree job elsewhere (kinds/command.py, labkit/portrun.py): its outputs folder is the
            # remote out, and portrun gets every local path it must rewrite in the job's scripts.
            replacements[port["outputs"]] = out
            mapping = {port["outputs"]: out, port["tree"]: "{TREE}"}
            for source, destination in task.files.items():
                mapping[str(source)] = os.path.normpath(subst(destination))
            scripts = []
            for script in port.get("scripts", []):
                if script in task.files:
                    scripts.append(mapping[script])
                elif Path(script).is_relative_to(port["outputs"]):
                    scripts.append(f"{out}/{Path(script).relative_to(port['outputs']).as_posix()}")
            links = {rel: os.path.normpath(subst(dest)) for rel, dest in port.get("links", {}).items()}
            write_file(transport, f"{jobdir}/.portable/{task.name}.json",
                       json.dumps(dict(map=mapping, scripts=scripts, links=links, out=out), indent=1))
        # Saved batch commands/identities contain absolute paths from the previous host.
        manifest_path = local_out / "batch/batch.json"
        current_paths = dict(replacements)
        for previous_key, current_key in task.meta.get("moved_binaries", {}).items():
            previous_binary = self.ctx.artifact(previous_key)
            if previous_binary:
                current_paths[str(previous_binary)] = inputs[current_key]
        # Staged census arguments carry vitals/config paths from the previous host.
        for source, previous in task.meta.get("remote_paths", {}).items():
            replacements[previous] = current_paths.get(source, source)
        replacements.update(current_paths)
        if task.resume_argv:
            argfiles = [local_out / "run/args", *local_out.glob("batch/*/s*/run/args")]
            for argfile in argfiles:
                if argfile.is_file():
                    relocated = subst(argfile.read_text())
                    write_file(transport, f"{out}/{argfile.relative_to(local_out)}", relocated)
        if task.meta.get("batch") and manifest_path.is_file():
            manifest = json.loads(manifest_path.read_text())
            for source, previous in manifest.get("lab_paths", task.meta.get("remote_paths", {})).items():
                replacements[previous] = current_paths.get(source, source)

            def relocate(value):
                if isinstance(value, str):
                    return subst(value)
                if isinstance(value, list):
                    return [relocate(v) for v in value]
                if isinstance(value, dict):
                    return {subst(k): relocate(v) for k, v in value.items()}
                return value

            manifest = relocate(manifest)
            if task.meta.get("moved_binaries"):
                # Only home_task can authorize this: the exact source commit is unchanged.
                binary = self.ctx.artifact(next(k for k in task.inputs if k.startswith("binary:")))
                manifest["binary_sha256"] = hashlib.sha256(binary.read_bytes()).hexdigest()
            manifest["lab_paths"] = current_paths
            write_file(transport, f"{out}/batch/batch.json", json.dumps(manifest, indent=2))
        if task.resume_argv:
            task.meta["remote_paths"] = current_paths

        env = {}
        if host.kind == "local":
            env = {k: os.environ[k] for k in ("PATH", "HOME", "USER", "LANG", "CARGO_HOME", "RUSTUP_HOME")
                   if k in os.environ}
        env.update({k: subst(v) for k, v in task.env.items()})
        if host.kind != "local":
            # snaprun.py shared_targets: the count labd places by (shared_target_use)
            env["LABD_SHARED_TARGETS"] = str(max(1, int(self.inv.get("shared_targets", SHARED_TARGETS))))
        if task.gpu:
            validate_gpu(task.gpu, task.vram_gb, env, task.gpu_share)
            env["MESA_VK_DEVICE_SELECT"] = GPU_DEVICES[gpu_lane(task.gpu)]
            # GPU-WATER-DEFAULT: the GPU water opens only a named card under labd (taskwrap sets
            # CLAUDECODE=1; cubarium_water_gpu::guard). A lane task's card is always its lane's,
            # whatever the spec names (a spec naming the display card on the 5090 lane would
            # otherwise open the 5080). The display card's lane keeps the water on the CPU unless
            # the spec asks for it (CUBARIUM_WATER_GPU=on): its vram_gb budgets never counted the water's.
            # A task moved off the 5090 (gpu_moved) keeps that lane's water: its vram_gb was declared
            # for the 5090, where the water opens, and the merge checks' water job tests that device.
            if gpu_lane(task.gpu) == "5080" and task.env.get("CUBARIUM_WATER_GPU") != "on" \
                    and not task.meta.get("gpu_moved"):
                env["CUBARIUM_WATER_GPU"] = "off"
            env["CUBARIUM_GPU"] = gpu_adapter(gpu_lane(task.gpu))   # "3080 ti" for the 3080ti lane
        else:
            # Off a GPU lane the water steps on the CPU, whatever the spec asks: no device opens.
            env["CUBARIUM_WATER_GPU"] = "off"
        argv = task.remote_argv if host.kind != "local" and task.remote_argv else task.argv
        argv = launch_argv(task, host, argv)   # cargo off the desktop: labd's toolchain there
        build_key = task.meta.get("key") if task.meta.get("kind") == "build" else None
        if s3 and build_key in task.produces:
            # A capable instance takes a checksum-matched binary from S3 instead of building.
            bucket, region = s3
            wrapper = transfer.s3_build_wrapper(bucket, region, safe_key(build_key),
                                                "{out}/" + task.produces[build_key])
            argv = ["bash", "-c", wrapper, "labd-s3-build", *argv]
        cwd = task.cwd
        if host.kind != "local" and cwd == str(self.ctx.repo) and not task.meta.get("local_inputs"):
            cwd = None   # the command kind's default cwd; a task naming local paths never gets here
        if host.kind != "local" and port:
            cwd = None   # snaprun runs the command in the commit's tree there
        spec = dict(argv=[subst(a) for a in argv], cwd=subst(cwd) if cwd else out,
                    env=env, stdout=subst(task.stdout or "{out}/stdout.log"),
                    stderr=subst(task.stderr or "{out}/stderr.log"), lab_dir=lab,
                    group=group if isinstance(group, int) and group >= 0 else None,
                    cpus=placement_cpus(host, group) if host.kind == "local" else None,
                    instance_groups=instance_groups(task, group),
                    instance_cpus=([host.groups[g] for g in instance_groups(task, group)]
                                   if host.kind == "local" and instance_groups(task, group) else None),
                    idle=host.idle, rlimit_as_gb=task.rlimit_as_gb, run_study=run_study,
                    gpu_watch_unit=(unit_name(job.id, task.name)
                                    if gpu_lane(task.gpu) == "5080" or task.gpu_share
                                    else None),
                    gpu_watch_lane=gpu_lane(task.gpu),
                    gpu_watch_launcher=(launcher.name
                                        if gpu_lane(task.gpu) == "5080" or task.gpu_share else None),
                    gpu_watch_card=gpu_watch_card(task, host),
                    hidden_script=str(self.paths.repo / "scripts/hidden.sh") if task.hidden else None)
        if task.hidden and host.kind != "local":
            raise RuntimeError("hidden tasks run only on the local host")
        # A requeue into the same lab dir (a local host's, or one no cleanup reached) must not let
        # the next poll read the last attempt's rc.json as this one's end before taskwrap clears it.
        transport.run("rm -f -- " + " ".join(shlex.quote(f"{lab}/{name}") for name in ("rc.json", "pid.json",
                                                                                     "gpu-failure.json")) + "\n")
        write_file(transport, f"{lab}/launch.json", json.dumps(spec, indent=1))
        transport.run(f"mkdir -p {shlex.quote(spec['cwd'])} {shlex.quote(out)}\n")
        return spec, dict(lab=lab, taskwrap=f"{tools}/taskwrap.py"), after

    def finish_jobs(self):
        for row in self.store.q("SELECT id, state FROM jobs WHERE state IN ('running', 'aborting')"):
            if row["id"] in self.preflights:
                continue
            if row["state"] == "running" and any(key[0] == row["id"] for key in self.stop_hooks):
                continue
            busy = self.store.one("SELECT COUNT(*) AS n FROM tasks WHERE job=? AND state IN ('pending', 'running')",
                                  row["id"])["n"]
            if busy:
                continue
            job = self.job(row["id"])
            fetching = False
            for view in job.tasks.values():
                host = self.host(view.host)
                stopped = self.store.one("SELECT * FROM tasks WHERE job=? AND name=?", job.id, view.name)
                killed = view.state in ("cancelled", "stalled") or (
                    view.state == "failed" and (view.reason or "").startswith(QUICK_LIMIT))
                if not host or host.kind == "local" or not host.up or not stopped["unit"] \
                        or not killed or view.rc is not None:
                    continue
                try:
                    rc, alive = self.launchers[host.name].poll([(stopped["unit"], self.lab_dir(stopped))])[stopped["unit"]]
                    if rc is None and alive:
                        fetching = True
                        continue
                    # LAB-SCHED: a stopped task finishes aborting in a bounded number of tries, its
                    # output fetched or not. A caller that deleted the outputs folder after `lab
                    # cancel` (cargo-slot.sh) made every fetch fail: seven jobs sat in `aborting` up to 5 h.
                    tries = self.stopped_tries.get((job.id, view.name), 0)
                    limit = max(1, int(self.inv.get("stopped_fetch_tries", 3)))
                    if not view.out.parent.exists():
                        self.abandon_fetch(stopped, rc, "its outputs folder was removed")
                        continue
                    fetched = self.fetch_result(stopped, final=True)
                    if fetched is None or not fetched[0]:
                        if fetched:
                            self.log(f"stopped task fetch {job.id}/{view.name}: {fetched[1]}")
                            tries = self.stopped_tries[(job.id, view.name)] = tries + 1
                            if tries >= limit:
                                self.abandon_fetch(stopped, rc, f"{tries} final fetches failed: {fetched[1]}")
                                continue
                        self.fetch_async(stopped, final=True)
                        fetching = True
                        continue
                    self.stopped_tries.pop((job.id, view.name), None)
                    self.store.update("tasks", dict(job=job.id, name=view.name), rc=(rc or {}).get("rc", 1))
                    self.history.late_rc(job.id, view.name, (rc or {}).get("rc", 1))
                    self.cleanup_task(stopped)
                except Exception as error:  # noqa: BLE001
                    self.log(f"stopped task fetch {job.id}/{view.name}: {error}")
                    fetching = True
            if fetching:
                continue
            job = self.job(row["id"])
            summary = self.call(job, "finish")
            self.save_kstate(job)
            if isinstance(summary, Abort):
                summary = summary.reason
            summary = str(summary or "")
            if row["state"] == "aborting":
                final = json.loads(self.store.one("SELECT summary FROM jobs WHERE id=?", job.id)["summary"]
                                   or "{}").get("final", "aborted")
                reason = (f"stopped (finish): {job.reason}" if final == "done" else
                          job.reason if final == "cancelled" else f"aborted: {job.reason}")
            else:
                final, reason = "done", "ok: " + (summary.splitlines()[0] if summary else "finished")
            table = "\n".join(f"{v.name}\t{v.state}\t{v.host or '-'}\t{v.rc if v.rc is not None else '-'}\t{v.reason or ''}"
                              for v in job.tasks.values())
            atomic_write(job.out / "summary.txt", f"{reason}\n\n{summary}\n\ntask\tstate\thost\trc\treason\n{table}\n")
            atomic_write(job.out / "DONE", reason + "\n")
            self.store.update("jobs", dict(id=job.id), state=final, finished=self.clock(), reason=reason,
                              summary=reason + "\n" + summary if job.state.get("_lab_stop", {}).get("fired") else summary)
            for name in {v.host for v in job.tasks.values() if v.host}:
                host = self.host(name)
                views = [v for v in job.tasks.values() if v.host == name]
                if host and host.kind != "local" and all(v.rc is not None for v in views):
                    try:
                        # Shared config/checkpoint inputs outlive individual tasks, until all hooks finish.
                        self.transports[name].run(f"rm -rf -- {shlex.quote(host.root + '/jobs/' + job.id)}\n")
                    except Exception as error:  # noqa: BLE001
                        self.log(f"remote job cleanup {job.id}: {error}")
            self.events.emit(final, job=job.id, kind=job.kind, reason=reason, out=str(job.out))
            if not self.slots_on():
                try:
                    # The job's trees are free now: prune one at once rather than at the next janitor tick.
                    self.prune_trees(paced=False)
                except Exception as error:  # noqa: BLE001
                    self.log(f"tree prune after {job.id}: {error}")

    # ------------------------------------------------------------------ janitor
    # Snapshot trees live under <cache>/trees/<commit16>; each tree's target/ is a btrfs subvolume (a snapshot of
    # the seed's target, snaprun.py). A tree beyond the newest `keep_trees` is pruned: renamed aside to .trash-*,
    # its target deleted by `btrfs subvolume delete` (returns at once; the btrfs cleaner frees the space in the
    # background) and the small source checkout by a detached rm at the lowest best-effort IO priority. snaprun's `worktree prune` drops
    # its git entry when the next tree is made. Without user_subvol_rm_allowed the whole tree goes by that rm
    # (logged). Deleting a ~12 GB tree by rm took minutes under write load and stalled every job (2026-10-21).
    #
    # Build slots (`[build] slots`, default 4; kinds/build.py) replace per-commit trees: new jobs never make
    # one, so with slots on every tree left under trees/ is excess (keep_trees counts only with slots = 0)
    # and drains through the paced janitor alone, one delete per tick, never in a burst at job end. Slots
    # themselves are never deleted here; the nightly sweep prunes stale units inside their targets.
    #
    # With slots = 0, when a job finishes, one tree is pruned at once (prune_trees(paced=False)). The janitor (every 600 s) is
    # the backstop for anything older and leftover .trash-* folders (a labd restart killed their rm), paced like
    # scripts/host/sweep-build-cache.sh because the cleaner does about an rm's disk work: one delete per tick,
    # none while the previous rm runs or within [build] janitor_gap_s (default 180) of the last delete, none
    # while /proc/pressure/io "full" avg60 exceeds janitor_io_full_max (default 20 %), and none while a
    # cargo/rustc process runs when janitor_defer_on_builds (default true).
    def _remove_tree(self, path):
        from .snaprun import delete_tree
        _, argv = delete_tree(path, log=self.log)
        self._tree_removers[path] = subprocess.Popen(argv, stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL,
                                                     stderr=subprocess.DEVNULL, start_new_session=True)
        self._last_tree_delete = self.clock()

    def _janitor_busy(self):
        """Why the paced janitor should wait, or None."""
        from .snaprun import io_full_avg60
        build = self.inv.build
        if any(rm.poll() is None for rm in self._tree_removers.values()):
            return "a tree rm is still running"
        gap = float(build.get("janitor_gap_s", 180))
        if self.clock() - getattr(self, "_last_tree_delete", -1e18) < gap:
            return f"last delete under {gap:.0f}s ago"
        full, limit = io_full_avg60(), float(build.get("janitor_io_full_max", 20))
        if full > limit:
            return f"IO pressure full avg60 {full:.0f}% > {limit:.0f}%"
        if build.get("janitor_defer_on_builds", True):
            for comm in glob.glob("/proc/[0-9]*/comm"):
                try:
                    name = Path(comm).read_text().strip()
                except OSError:
                    continue
                if name in ("cargo", "rustc") or name.startswith(("build-script-", "build_script_")):
                    return "a cargo/rustc process is running"
        return None

    def slots_on(self):
        from .kinds.build import DEFAULT_SLOTS
        return int(self.inv.build.get("slots", DEFAULT_SLOTS)) > 0

    def prune_trees(self, paced):
        """Delete at most one tree: leftover trash first, then the oldest tree beyond keep_trees (every
        tree, with build slots on)."""
        trees = self.paths.cache / "trees"
        keep = 0 if self.slots_on() else int(self.inv.build.get("keep_trees", 3))
        if not trees.is_dir():
            return
        self._tree_removers = removers = getattr(self, "_tree_removers", {})
        for trash in [t for t, rm in removers.items() if rm.poll() is not None and not t.exists()]:
            del removers[trash]
        leftovers = [t for t in trees.glob(".trash-*")
                     if t.is_dir() and (t not in removers or removers[t].poll() is not None)]
        busy = {json.loads(r["spec"]).get("meta", {}).get("tree")
                for r in self.store.q("SELECT spec FROM tasks WHERE state IN ('running', 'pending')")}
        candidates = sorted((t for t in trees.iterdir()
                             if t.is_dir() and not t.name.endswith(".partial") and not t.name.startswith(".")),
                            key=lambda t: t.stat().st_mtime, reverse=True)
        excess = [t for t in reversed(candidates[keep:]) if str(t) not in busy]   # oldest first
        if not leftovers and not excess:
            return
        if paced:
            why = self._janitor_busy()
            if why:
                self.log(f"janitor: deferred tree delete ({why}); {len(leftovers)} trash, {len(excess)} excess tree(s)")
                return
        if leftovers:
            self._remove_tree(leftovers[0])
            return
        from contextlib import ExitStack
        from .snaprun import tree_lock
        for tree in excess:
            with ExitStack() as guards:
                lease = tree_lock(trees, tree.name + ".lease", fcntl.LOCK_EX | fcntl.LOCK_NB)
                if lease is None:
                    continue
                guards.enter_context(lease)
                stream = guards.enter_context(open(trees / f"{tree.name}.lock", "a"))
                try:
                    fcntl.flock(stream, fcntl.LOCK_EX | fcntl.LOCK_NB)
                except BlockingIOError:
                    continue
                trash = trees / f".trash-{tree.name}-{int(time.time())}"
                tree.rename(trash)
                self._remove_tree(trash)
                # Keep lock inodes stable: a waiting builder must share the same lock
                # with callers arriving after this delete.
            self.events.emit("tree-pruned", path=str(tree))
            return

    # Saved programs and sources (artifacts) are caches: a key with a recipe that has lost its file is rebuilt by
    # ensure_input. Above [build] artifact_cache_gb (default 25) of files, newest first by `created`, the older
    # ones go oldest first, at most artifact_prune_per_tick (default 50) a tick: the file, its folder when empty,
    # and its artifacts and providers rows (a provider row left for an ended job would abort the next job that
    # needs the key). The recipe stays. Never deleted: a key without a recipe (study outputs nothing can
    # rebuild), one made in the last artifact_min_age_h (default 24), or one an active job or its tasks names.
    # No deletes while IO pressure "full" avg60 exceeds janitor_io_full_max. Before 2026-10-31 nothing pruned
    # them: 170 GB of old commits' builds (Wrysk: "seems unnecessary still").
    def prune_artifacts(self):
        from .snaprun import io_full_avg60
        build = self.inv.build
        if io_full_avg60() > float(build.get("janitor_io_full_max", 20)):
            return 0
        cap = float(build.get("artifact_cache_gb", 25)) * 1e9
        min_age = float(build.get("artifact_min_age_h", 24)) * 3600
        per_tick = int(build.get("artifact_prune_per_tick", 50))
        marks = ", ".join("?" * len(ACTIVE))
        active = [row["id"] for row in self.store.q(f"SELECT id FROM jobs WHERE state IN ({marks})", *ACTIVE)]
        named = "\n".join([row["spec"] + "\n" + (row["kstate"] or "")
                           for row in self.store.q(f"SELECT spec, kstate FROM jobs WHERE state IN ({marks})", *ACTIVE)]
                          + [row["spec"] for job in active
                             for row in self.store.q("SELECT spec FROM tasks WHERE job=?", job)])
        recipes = {row["key"] for row in self.store.q("SELECT key FROM recipes")}
        now, total, doomed = self.clock(), 0, []
        for row in self.store.q("SELECT key, path, created FROM artifacts ORDER BY created DESC"):
            path = Path(row["path"])
            try:
                total += path.stat().st_size
            except OSError:
                pass
            key = row["key"]
            if (total > cap and key in recipes and now - (row["created"] or now) >= min_age
                    and key not in named):
                doomed.append((key, path))
        for key, path in reversed(doomed[-per_tick:] if per_tick > 0 else []):   # oldest first
            path.unlink(missing_ok=True)
            if path.parent.name == safe_key(key):
                try:
                    path.parent.rmdir()
                except OSError:
                    pass
            self.store.x("DELETE FROM artifacts WHERE key=?", key)
            self.store.x("DELETE FROM providers WHERE key=?", key)
            self.events.emit("artifact-pruned", key=key, path=str(path))
        return min(len(doomed), max(per_tick, 0))

    def janitor(self):
        self.collect_remote_prunes()
        self.collect_mirror_sweeps()
        if self._due("janitor", 600):
            self.prune_trees(paced=True)
            self.prune_artifacts()
            self.prune_remotes()
            self.sweep_mirrors()

    # ------------------------------------------------------------------ cargo-slot mirrors
    # cargo-slot.sh keeps a mirror of each desktop worktree, with its own btrfs target, on eidolon, vesper and
    # wardian (/build/cubarium-tools/slot-mirror.sh: /build/cubarium-worktrees/<label>,
    # /build/targets/cubarium/<label>), outside labd's root. Before 2026-12-14 only slot-mirror's own sync
    # swept mirrors of removed trees, under cargo-slot's 60 s timeout, so they piled up: eidolon held 336 dead
    # mirrors, /build 97 % full, and labd refused every tree-building job there. Each janitor tick runs
    # `slot-mirror.sh sweep --max [build] mirror_sweep_max (40) HOST` once per up host of
    # [build] mirror_hosts, detached at the lowest priority (the tool removes at idle IO priority, skips a
    # mirror a slot call holds or a process there works in). Never on a host that runs a timing task, and no
    # timing task starts on a host while its sweep runs (disk_refusal). A sweep still running after
    # mirror_sweep_timeout_s (900) is killed. [build] mirror_sweep names the tool; a missing file = off.
    def sweep_mirrors(self):
        build = self.inv.build
        tool = Path(str(build.get("mirror_sweep", MIRROR_SWEEP))).expanduser()
        if not tool.is_file():
            return
        self._mirror_sweeps = sweeps = getattr(self, "_mirror_sweeps", {})
        running = {}
        for row in self.store.q("SELECT host, spec FROM tasks WHERE state='running' AND host IS NOT NULL"):
            running.setdefault(row["host"], []).append(Task.from_dict(json.loads(row["spec"] or "{}")))
        names = build.get("mirror_hosts", MIRROR_HOSTS)
        for name in names.split() if isinstance(names, str) else names:
            host = self.inv.hosts.get(name)
            if host is None or host.kind in ("local", "ec2") or not host.enabled or not host.up:
                continue
            if name in sweeps or self.backing_off(name):
                continue
            if any(quiet_task(task) for task in running.get(name, ())):
                self.log(f"mirror sweep {name}: deferred (a timing task runs there)")
                continue
            log = tempfile.TemporaryFile(mode="w+")
            argv = ["nice", "-n", "19", str(tool), "sweep", "--max", str(int(build.get("mirror_sweep_max", 40))), name]
            try:
                proc = subprocess.Popen(argv, stdin=subprocess.DEVNULL, stdout=log, stderr=subprocess.STDOUT,
                                        start_new_session=True)
            except OSError as error:
                log.close()
                self.log(f"mirror sweep {name}: {error}")
                continue
            sweeps[name] = (proc, log, self.clock())

    def mirror_sweep_running(self, name):
        entry = getattr(self, "_mirror_sweeps", {}).get(name)
        return entry is not None and entry[0].poll() is None

    def collect_mirror_sweeps(self):
        sweeps = getattr(self, "_mirror_sweeps", {})
        limit = float(self.inv.build.get("mirror_sweep_timeout_s", 900))
        for name, (proc, log, started) in list(sweeps.items()):
            if proc.poll() is None:
                if self.clock() - started < limit:
                    continue
                try:
                    os.killpg(proc.pid, signal.SIGTERM)
                except OSError:
                    pass
                try:
                    proc.wait(timeout=5)
                except subprocess.TimeoutExpired:
                    continue   # gone at the next check
                self.log(f"mirror sweep {name}: killed after {limit:.0f}s")
            del sweeps[name]
            log.seek(0)
            lines = [line.strip() for line in log.read().splitlines() if line.strip()]
            log.close()
            summary = next((line for line in reversed(lines) if line.startswith(f"sweep: {name}: removed ")), None)
            if summary is None:
                self.log(f"mirror sweep {name}: rc {proc.returncode}: {(lines or ['no output'])[-1][-300:]}")
                continue
            match = re.search(r"removed (\d+), (\d+) dead left, (\d+) in use", summary)
            if match and int(match.group(1)):
                self.log(summary)
                self.events.emit("mirrors-swept", host=name, removed=int(match.group(1)),
                                 left=int(match.group(2)), in_use=int(match.group(3)))

    # ------------------------------------------------------------------ remote disk
    # Remote hosts keep per-commit trees (<root>/trees/<commit16>: a cargo-test or tree command's source
    # snapshot), one shared cargo target (<root>/target) and staged artifacts (<root>/artifacts). Before
    # 2026-12-07 nothing pruned them (vesper: 68 trees; eidolon: 260 trees, a 251 GB target, 65 GB of
    # artifacts). Each janitor tick runs labkit/remote_prune.py once per up remote host, in the pool:
    #   - trees: the newest [build] remote_keep_trees (default 2) stay; of the rest, the oldest that no
    #     running or pending task names goes, at most one a tick, under snaprun's tree locks;
    #   - over the host's disk_budget_gb (hosts.toml; none = no budget pruning): artifacts no running or
    #     pending task stages and older than remote_artifact_min_age_h (6) go oldest first, then, only
    #     while no labd task runs on the host, whole cargo units of the shared target, oldest first; at
    #     most remote_prune_max_gb (50) a tick. A deleted artifact's upload mark is cleared (re-staged).
    # Nothing is pruned on a host while it runs a timing task or an upload is staging there. While a
    # prune that may touch the shared target runs, no task starts on that host. Placement keeps a task
    # off a remote host whose free space at its root is under the task's need (disk_refusal).
    def prune_remotes(self):
        build = self.inv.build
        self._remote_prunes = futures = getattr(self, "_remote_prunes", {})
        protect, protect_art, running = set(), set(), {}
        for row in self.store.q("SELECT host, state, spec FROM tasks WHERE state IN ('running', 'pending')"):
            spec = json.loads(row["spec"] or "{}")
            protect |= task_trees(spec)
            protect_art |= {safe_key(key) for key in spec.get("inputs") or ()}
            if row["state"] == "running" and row["host"]:
                running.setdefault(row["host"], []).append(Task.from_dict(spec))
        for host in self.inv.hosts.values():
            if host.kind in ("local", "ec2") or not host.enabled or not host.up or not host.root:
                continue
            if host.root.startswith("~") or host.name in futures or self.backing_off(host.name):
                continue
            if any(quiet_task(task) for task in running.get(host.name, ())):
                self.log(f"remote prune {host.name}: deferred (a timing task runs there)")
                continue
            if self.stage_busy(host.name):
                continue
            request = dict(root=host.root, keep=int(build.get("remote_keep_trees", 2)), protect=sorted(protect),
                           protect_art=sorted(protect_art), budget_gb=host.disk_budget_gb,
                           allow_target=not running.get(host.name),
                           max_gb=float(build.get("remote_prune_max_gb", 50)),
                           art_min_age_s=float(build.get("remote_artifact_min_age_h", 6)) * 3600)
            futures[host.name] = (self.pool.submit(self.run_remote_prune, host, request), request)

    def run_remote_prune(self, host, request):
        """Seconds to minutes (it walks the root to size it): run remote_prune.py on the host."""
        source = (Path(__file__).parent / "remote_prune.py").read_text()
        python = self.launchers[host.name].python
        low = ("" if hostos.is_darwin(host) else "command -v ionice >/dev/null && labd_low='ionice -c3'; ")
        script = (f"{low}$labd_low nice -n 19 {python} - {shlex.quote(json.dumps(request))} <<'LABD_PRUNE_EOF'\n"
                  f"{source}\nLABD_PRUNE_EOF\n")
        done = self.transports[host.name].run(script, timeout=float(self.inv.build.get("remote_prune_timeout_s", 240)))
        for line in done.stdout.splitlines():
            if line.startswith("LABPRUNE "):
                return json.loads(line[len("LABPRUNE "):])
        raise RuntimeError(f"rc {done.returncode}: {done.stderr.strip()[-300:]}")

    def collect_remote_prunes(self):
        futures = getattr(self, "_remote_prunes", {})
        for name, (future, request) in list(futures.items()):
            if not future.done():
                continue
            del futures[name]
            try:
                report = future.result()
            except Exception as error:  # noqa: BLE001 - a prune never crashes the daemon
                self.log(f"remote prune {name}: {error}")
                continue
            self.apply_remote_prune(self.host(name), report)

    def apply_remote_prune(self, host, report):
        if report.get("free") is not None:
            host.disk_free_gb = report["free"] / 1e9
            self.disk_at[host.name] = self.clock()
        gone = set(report.get("deleted_artifacts") or ())
        if gone:
            for row in self.store.q("SELECT key FROM kv WHERE key LIKE ?", f"uploaded:{host.name}:%"):
                if safe_key(row["key"][len(f"uploaded:{host.name}:"):]) in gone:
                    self.store.x("DELETE FROM kv WHERE key=?", row["key"])
        if report.get("deleted_tree") or gone or report.get("target_units"):
            self.events.emit("remote-pruned", host=host.name, tree=report.get("deleted_tree"),
                             artifacts=len(gone), target_units=report.get("target_units", 0),
                             freed_gb=round(report.get("freed", 0) / 1e9, 2),
                             free_gb=round(host.disk_free_gb or 0, 1),
                             over_gb=round(report.get("over", 0) / 1e9, 1), trees_left=report.get("trees_left"))

    def disk_claims_now(self):
        """GB that tasks started on each remote host since its free space was read may still write."""
        claims = {}
        for row in self.store.q("SELECT host, started, spec FROM tasks WHERE state='running' AND host IS NOT NULL"):
            host = self.host(row["host"])
            if host is None or host.kind in ("local", "ec2"):
                continue
            if (row["started"] or 0) >= self.disk_at.get(host.name, float("inf")):
                claims[host.name] = claims.get(host.name, 0.0) + self.disk_need_gb(
                    Task.from_dict(json.loads(row["spec"])), host)
        return claims

    def disk_need_gb(self, task, host):
        return host.tree_disk_gb if builds_in_tree(task) else host.min_free_gb

    def disk_refusal(self, task, host, claimed=0.0):
        """Why `task` may not start on remote `host` for disk, or None."""
        if host.kind in ("local", "ec2"):
            return None
        pending = getattr(self, "_remote_prunes", {}).get(host.name)
        if pending and not pending[0].done() and pending[1].get("allow_target"):
            return f"{host.name}: labd is pruning its cargo target there"
        if quiet_task(task) and self.mirror_sweep_running(host.name):
            return f"{host.name}: labd is sweeping dead cargo-slot mirrors there (a timing waits for a quiet disk)"
        if host.disk_free_gb is None:
            return None
        free, need = host.disk_free_gb - claimed, self.disk_need_gb(task, host)
        if free < need:
            what = "a job that builds in a tree" if builds_in_tree(task) else "a job"
            key = "tree_disk_gb" if builds_in_tree(task) else "min_free_gb"
            return (f"{host.name}: {max(free, 0):.0f} GB free at its labd root, {what} needs {need:g} GB "
                    f"(hosts.toml {key})")
        return None

    # ------------------------------------------------------------------ loop
    def step(self):
        self.drain_transfers()
        self.ingest()
        self.controls()
        self.plan_jobs()
        self.resolve_inputs()
        self.collect_preflights()
        self.probe_hosts()
        self.poll_tasks()
        self.track_releases()
        self.gpu.tick()
        self.watch_freezer()
        self.quick_timeouts()
        self.collect_stop_hooks()
        self.cadence()
        self.schedule()
        self.ec2.tick()
        self.finish_jobs()
        self.history.sweep()   # any execution its task left by a path that did not close it
        self.janitor()

    def start(self):
        running = self.store.one("SELECT COUNT(*) AS n FROM tasks WHERE state='running'")["n"]
        self.events.emit("daemon-start", pid=os.getpid(), running_tasks=running)
        self.history.adopt_running()                 # tasks started by a labd that kept no history
        self.history.mark_preexisting(self.clock())  # their waits began at an unknown time
        # Jobs left mid-preflight by a previous daemon preflight again (seconds-long).
        self.store.x("UPDATE jobs SET state='inputs' WHERE state='preflight'")
        self.probe_hosts(force=True)
        for future in list(self.probes.values()):
            try:
                future.result(timeout=30)
            except Exception:  # noqa: BLE001
                pass
        self.probe_hosts()
        self.ec2.reconcile()
        self.poll_tasks(force=True)
        self.watch_freezer(force=True)  # adopt units frozen from outside as paused, before
        self.preempt.reconcile()        # re-asserting recorded freezes and thawing anything else

    def run(self, until=None, tick=None):
        tick = tick if tick is not None else float(self.inv.get("tick_s", 2))
        lock = open(self.paths.state / "labd.lock", "w")
        try:
            fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError:
            raise SystemExit("labd: another daemon owns this state dir")
        signal.signal(signal.SIGTERM, lambda *_: setattr(self, "stopping", True))
        signal.signal(signal.SIGINT, lambda *_: setattr(self, "stopping", True))
        self.start()
        try:
            while not self.stopping and (until is None or not until()):
                try:
                    self.step()
                except Exception:  # noqa: BLE001 - log, keep owning the jobs
                    self.log(traceback.format_exc())
                time.sleep(tick)
        finally:
            self.events.emit("daemon-stop", pid=os.getpid())
            self.gpu.close()
            self.pool.shutdown(wait=False, cancel_futures=True)
            self.xfer.shutdown(wait=False, cancel_futures=True)
            lock.close()

    def eta(self):
        pending = [Task.from_dict(json.loads(r["spec"])) for r in self.store.q(
            "SELECT t.spec FROM tasks t JOIN jobs j ON t.job=j.id WHERE t.state='pending' AND j.state IN "
            "('running','inputs','preflight')")]
        running = [(Task.from_dict(json.loads(r["spec"])),
                    self.clock() - (r["started"] or self.clock()) - frozen_seconds(r, self.clock()))
                   for r in self.store.q("SELECT spec, started, live FROM tasks WHERE state='running'")]
        local = [h for h in self.inv.hosts.values() if h.up and h.kind != "ec2"]
        return estimate(pending, running, local)
