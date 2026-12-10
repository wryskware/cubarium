"""lab: submit, quick, status, top, hosts, cancel, priority, share, unpin, gpu, approve, budget, wait, events, kinds,
history, history-import, bootstrap, install, daemon."""

import argparse
import datetime
import json
import os
from pathlib import Path
import re
import shlex
import sqlite3
import statistics
import subprocess
import sys
import textwrap
import time
import tomllib
from types import SimpleNamespace

from . import budget, history, hostos, learn, toolchain
from .core import Context, SpecError, Task, load_kinds, gpu_lane, remote_lane, validate_gpu
from .top import cmd_top
from .ec2 import fill_label
from .gpuguard import FAULT_NOTE_H, FAULTS_KEY, HOLD_KEY, IN_USE_KEY, WATCH_KEY, apply_spec, idle_exclusive_reason, moved_note
from .hosts import RELEASE_FILE, Inventory, charges, group_label, lane, pin_note, read_released, released_indices
from .preempt import frozen_info, frozen_seconds, live_of, operator_end, paused_info
from .store import TERMINAL, Paths, Store, new_id, read_events, spool
from .stops import rule_labels, validate_rules

SAFE_NAME = re.compile(r"[^A-Za-z0-9_.-]+")
WAKE = set(TERMINAL) | {"approval-needed", "approval-refused", "ec2-auth-expired", "ec2-down-failed", "ec2-limit",
                        "preempt-expired"}   # a GPU fault is a note now, never a wake (labkit/gpuguard.py)


def read_spec(path):
    text = Path(path).read_text()
    return tomllib.loads(text) if str(path).endswith(".toml") else json.loads(text)


def cmd_submit(args, paths):
    """`lab submit SPEC`: the job id alone on the first line, then one line per task group saying where
    and when it starts (labkit/spread.py placement). `--dry-run`: the same answer, nothing submitted.
    A whole-machine timing whose every host is held past [lab] timing_wait_max_h is refused before anything
    is spooled (placement_answer)."""
    spec = read_spec(args.spec)
    if args.name:
        spec["name"] = args.name
    spec.setdefault("_cwd", os.getcwd())
    spec["_spec_file"] = str(Path(args.spec).resolve())
    checked = check_spec(spec, paths)
    lines = placement_answer(checked, paths)
    if args.dry_run:
        print("dry run: nothing submitted")
    else:
        print(spool_job(checked.spec, paths))
    for line in lines:
        print(line)


def quick_spec(argv, cwd, name=None, threads=1, mem_gb=2.0, out=None):
    """The `lab quick` job: one command task in the quick lane, run in cwd."""
    if argv and argv[0] == "--":
        argv = argv[1:]
    if not argv:
        raise SpecError("lab quick needs a command after --")
    spec = dict(kind="command", name=name or SAFE_NAME.sub("-", Path(argv[0]).name)[:40].strip("-.") or "quick",
                argv=list(argv), cwd=str(cwd), _cwd=str(cwd), quick=True, threads=threads, mem_gb=mem_gb)
    if out:
        spec["out"] = str(Path(cwd, out).resolve())
    return spec


def cmd_quick(args, paths):
    spec = quick_spec(args.argv, os.getcwd(), args.name, args.threads, args.mem_gb, args.out)
    job_id = submit_spec(spec, paths)
    print(job_id)
    print(f"out {spec.get('out') or paths.runs / job_id}")


def submit_spec(spec, paths):
    """Validate (pinning commits at submit time), gate (submit_gate), spool for labd; return the job id."""
    return spool_job(check_spec(spec, paths).spec, paths)


def spool_job(spec, paths):
    job_id = new_id(spec["kind"], spec.get("name"))
    spool(paths, "incoming", dict(id=job_id, spec=spec, submitted=time.time()), job_id)
    return job_id


def check_spec(spec, paths):
    """Validate a spec (commits pinned now) and gate it (submit_gate: SpecError when refused). Returns
    the checked spec with its kind, context, dry-planned tasks and the hosts as labd last saw them."""
    kinds = load_kinds()
    kind = kinds.get(spec.get("kind"))
    if kind is None:
        raise SpecError(f"unknown kind {spec.get('kind')!r}; known: {', '.join(sorted(kinds))}")
    try:
        inventory = Inventory.load(paths.hosts, paths.repo / "scripts/run-study.py")
    except OSError:
        inventory = None
    # Validate now: commits are pinned at submit time, so later commits never leak in.
    ctx = Context(paths, inventory=inventory)
    spec = validate_rules(kind.validate(spec, ctx), ctx, kind)
    note = apply_spec(spec, ctx)   # every GPU job flagged (labkit/gpuguard.py); stdout stays the job id
    if note:
        print(f"lab: {note}", file=sys.stderr)
    for note in spec.get("portable_notes") or ():   # a tree job (kinds/command.py): what keeps it home
        print(f"lab: note: {note}", file=sys.stderr)
    for key in ("same_host", "threads_hard"):
        if key in spec and not isinstance(spec[key], bool):
            raise SpecError(f"{key} must be true or false")
    planned = dry_plan(spec, kind, ctx)
    tasks = planned or stand_in(spec)
    hosts = seen_hosts(paths, inventory)
    if hosts:
        try:
            notes = submit_gate(spec, tasks, hosts, inventory.lab)
        except SpecError:
            raise
        except Exception as error:  # noqa: BLE001 - a fault in the check never blocks a valid job
            notes = [f"warning: the one-host check failed ({type(error).__name__}: {error}); submitted unjudged"]
        for note in notes:
            print(f"lab: {note}", file=sys.stderr)
        note = submit_pin_note(spec, kind, ctx)   # a pin the gate let through: is it needed?
        if note:
            print(f"lab: note: {note}", file=sys.stderr)
    return SimpleNamespace(spec=spec, kind=kind, ctx=ctx, tasks=planned, hosts=hosts,
                           lab=inventory.lab if inventory is not None else {})


def seen_hosts(paths, inventory):
    """The inventory's hosts as labd last saw them (labkit/spread.py live_hosts), [] without one."""
    if inventory is None:
        return []
    from .spread import live_hosts
    hosts = list(inventory.hosts.values())
    try:
        store = Store(paths, readonly=True)
    except (OSError, sqlite3.Error):   # an unreadable store never blocks a submit: judge the inventory as written
        return live_hosts(hosts, lambda name: None)
    try:
        return live_hosts(hosts, lambda name: store.kv_get(f"host:{name}", None))
    finally:
        store.db.close()


def stand_in(spec):
    """For a kind labd plans only after submit (ab, batch, ...): one task with the spec's own
    placement fields (memory, card, hosts, local_only), so the gate still judges what the spec says."""
    try:
        return [Task(name=str(spec.get("task") or "job"), argv=["true"], threads=1,
                     mem_gb=float(spec.get("mem_gb", 1)), gpu=spec.get("gpu", False),
                     gpu_share=bool(spec.get("gpu_share", False)), vram_gb=spec.get("vram_gb"),
                     gpu_fallback=spec.get("gpu_fallback", True), hosts=spec.get("hosts"),
                     local_only=bool(spec.get("local_only")), hidden=bool(spec.get("hidden")),
                     quick=bool(spec.get("quick")), est_h=spec.get("est_h"))]
    except (TypeError, ValueError):
        return []


CONFINE = ("allow", "refuse")
WAIT = ("allow", "refuse")   # a whole-machine timing's long wait for its host (placement_answer)


def submit_gate(spec, tasks, hosts, cfg):
    """LAB-GATE: refuse (SpecError) a job labd could not place well, else return notes for stderr.

    - Sizing traps, every job: an l3 task wider than its hosts' groups leave for outside load, a quick
      task beyond the quick lane (labkit/spread.py sizing_refusals).
    - Quick jobs (a caller's own tree by design: `lab quick`, cargo-slot.sh) are otherwise accepted.
    - A check holding a card for hours (labkit/spread.py card_check_refusals): a whole workspace test suite
      asking for a card; a cargo-test asking for a card with est_h over [lab] gpu_check_max_h, unless
      confine = "allow" with a why, or a timing.
    - A task, not of a timing job (`timing`, `same_host`), that only one owned host can run because of
      its spec (`local_only`, a literal cwd or local paths, `hosts`, a named card, a memory or thread
      ask, a hidden window) is refused with the reason and the fix, unless the spec says
      confine = "allow" and why = "<reason>" (then it is accepted and noted).
    - Judged against the host table as labd last saw it, a task only a missing tool keeps on one host
      (`lab bootstrap HOST`) is accepted with a warning."""
    from .spread import card_check_refusals, confined, fixes, sizing_refusals
    confine = spec.get("confine")
    if confine is not None and confine not in CONFINE:
        raise SpecError('confine must be "allow" (with why) or "refuse" (the default)')
    why = spec.get("why")
    if why is not None and not isinstance(why, str):
        raise SpecError("why must be a string: the reason this job must run on one host")
    why = (why or "").strip()
    wait = spec.get("wait")
    if wait is not None and wait not in WAIT:
        raise SpecError('wait must be "allow" (accept a whole-machine timing\'s long wait for its host) or '
                        '"refuse" (the default)')
    if confine == "allow" and not why:
        raise SpecError('confine = "allow" needs why = "<the reason this job must run on one host>"')
    refusals = sizing_refusals(spec, tasks, hosts, cfg)
    if refusals:
        raise SpecError("refused: " + "; ".join(refusals))
    if spec.get("quick"):
        return []
    refusals = card_check_refusals(spec, tasks, cfg)   # a check holding a card for hours (LAB-OVERRUN)
    if refusals:
        raise SpecError("refused: " + "; ".join(refusals))
    hard = confined(spec, tasks, hosts, assume=True)   # what the spec itself confines
    if hard:
        text = "; ".join(note for _, _, note in hard)
        if confine == "allow":
            spec["_confined"] = f"{text} (allowed: {why})"
            return [f"note: confined, allowed by why = {why!r}: {text}"]
        changes = fixes([task for task, _, _ in hard], hosts)
        raise SpecError(f"refused: {text}. Fix: " + "; ".join(changes or ["lower the ask"]) +
                        ". If it truly needs one host: confine = \"allow\" and why = \"<reason>\" "
                        "(scripts/lab/README.md, One host only)")
    soft = confined(spec, tasks, hosts)   # the host table as labd last saw it: a tool a host lacks
    if soft:
        text = "; ".join(note for _, _, note in soft)
        spec["_confined"] = text
        return [f"warning: {text}"]
    return []


def placement_answer(checked, paths):
    """The `lab submit` answer: one line per task group (labkit/spread.py placement), from the running
    tasks labd's store shows and their expected ends. The same running tasks feed the timing wait gate
    (labkit/spread.py timing_wait_answer, LAB-TIMING-GATE): a whole-machine timing whose every host is held
    past [lab] timing_wait_max_h raises SpecError (refused), unless the spec says wait = "allow". Otherwise
    advice only: an unreadable store or a fault in the answer never fails a submit."""
    from .spread import TIMING_WAIT_MAX_H, placement, timing_wait_answer
    if not checked.hosts:
        return ["start time unknown: no host inventory to read"]
    if not checked.tasks:
        return [f"start time unknown: labd plans a {checked.spec.get('kind')} job's tasks after submit "
                "(`lab status` shows where they wait)"]
    now = time.time()
    try:
        store = Store(paths, readonly=True)
    except (OSError, sqlite3.Error) as error:
        return [f"start time unknown: cannot read labd's store ({error})"]
    try:
        running = running_ends(store, paths, checked.hosts, now)
        try:
            limit_h = float((getattr(checked, "lab", None) or {}).get("timing_wait_max_h", TIMING_WAIT_MAX_H))
            refusal, notes = timing_wait_answer(checked.spec, checked.tasks, checked.hosts, running, now, limit_h)
        except Exception as error:  # noqa: BLE001 - a fault in the check never blocks a valid job
            refusal, notes = None, [f"warning: the timing wait check failed ({type(error).__name__}: {error}); "
                                    "submitted unjudged"]
        if refusal:
            raise SpecError(refusal)
        for note in notes:
            print(f"lab: {note}", file=sys.stderr)
        return placement(checked.spec, checked.tasks, checked.hosts, running, now)
    except SpecError:
        raise
    except Exception as error:  # noqa: BLE001 - advice only; the job is valid
        return [f"start time unknown: {type(error).__name__}: {error}"]
    finally:
        store.db.close()


def running_ends(store, paths, hosts, now):
    """labd's running tasks as {job, name, task, host, group, end} (name: the job's name): end from `lab estimate`, the learned
    eta, else est_h (an overdue end slides to now + overdue_grace_min, as labd plans), or None. Sets
    each host's external_threads from its last load sample less labd's threads there."""
    from .spread import end_of
    by_name = {h.name: h for h in hosts}
    local = {h.name for h in hosts if h.kind == "local"}
    rows = store.q("SELECT job, name, state, host, grp, started, spec, live, exec_id FROM tasks WHERE state='running'")
    try:
        grace_h = float(Inventory.load(paths.hosts).get("overdue_grace_min", 30)) / 60
    except (OSError, ValueError):
        grace_h = 0.5
    try:
        learner, jobs = status_learner(store, paths), {}
    except Exception:  # noqa: BLE001 - no learned etas then
        learner = None
    out, mine, names = [], {}, {}
    for row in rows:
        if row["job"] not in names:
            job = store.one("SELECT name FROM jobs WHERE id=?", row["job"])
            names[row["job"]] = (job["name"] if job else None) or row["job"]
        task = running_task(store, row, local)
        end = operator_end(row, now)
        if end is None and learner is not None:
            estimate = learn.for_task_row(learner, store, row, task, jobs)
            if estimate.usable:
                elapsed = (now - (row["started"] or now) - frozen_seconds(row, now)) / 3600
                left = estimate.eta_h if estimate.from_now else estimate.eta_h - elapsed
                end = now + max(0.0, left) * 3600
        if end is None:
            end = end_of(row["started"], task.est_h, now, grace_h)
        elif end <= now:
            end = now + grace_h * 3600
        paused = bool(paused_info(row))   # its threads are free for others; its memory and card are not
        out.append(dict(job=row["job"], name=names[row["job"]], task=task, host=row["host"], group=row["grp"],
                        end=end, paused=paused))
        if not paused:
            mine[row["host"]] = mine.get(row["host"], 0) + task.threads
    for name, host in by_name.items():
        if not host.external_load:
            continue
        if host.kind == "local":
            load = os.getloadavg()[0]
        else:
            probe = store.kv_get(f"host:{name}", {}) or {}
            load = probe.get("busy", probe.get("load"))
        host.external_threads = max(0.0, float(load or 0) - mine.get(name, 0))
    return out


PLANNED_AT_SUBMIT = ("command", "cargo-test")   # kinds whose plan is pure (no preflight, no files)


def dry_plan(spec, kind, ctx):
    """The job's tasks from a dry plan, where the kind's plan is pure (PLANNED_AT_SUBMIT), else []."""
    if spec.get("kind") not in PLANNED_AT_SUBMIT:
        return []
    job = SimpleNamespace(id="pin-note", spec=json.loads(json.dumps(spec)), state={}, tasks={}, inputs={},
                          out=Path(ctx.paths.runs) / "pin-note")
    try:
        return kind.plan(job, ctx) or []
    except Exception:  # noqa: BLE001 - advice only; labd plans for real
        return []


def submit_pin_note(spec, kind, ctx):
    """hosts.pin_note for a spec at submit: its tasks from a dry plan where the kind's plan is pure,
    else one task standing for the spec's resources. None when it names no hosts or can't tell."""
    if not spec.get("hosts") or ctx.inventory is None:
        return None
    tasks = []
    if spec.get("kind") in PLANNED_AT_SUBMIT:
        job = SimpleNamespace(id="pin-note", spec=json.loads(json.dumps(spec)), state={}, tasks={}, inputs={},
                              out=Path(ctx.paths.runs) / "pin-note")
        try:
            tasks = kind.plan(job, ctx) or []
        except Exception:  # noqa: BLE001 - the note is advice; labd plans for real
            tasks = []
    if not tasks:
        try:
            tasks = [Task(name="probe", argv=[str(a) for a in spec.get("argv") or spec.get("command") or ["true"]],
                          threads=int(spec.get("threads", 1)), mem_gb=float(spec.get("mem_gb", 1)),
                          gpu=spec.get("gpu", False), gpu_share=spec.get("gpu_share", False),
                          vram_gb=spec.get("vram_gb"), hosts=spec["hosts"], needs=list(spec.get("needs", [])),
                          local_only=bool(spec.get("local_only")), hidden=bool(spec.get("hidden")))]
        except (TypeError, ValueError):
            return None
    return pin_note(spec, tasks, list(ctx.inventory.hosts.values()))


def fmt_h(hours):
    if hours is None:
        return "?"
    return f"{hours * 60:.0f}m" if hours < 1 else f"{hours:.1f}h"


def local_hosts(paths):
    """Names of local hosts (whose lab dirs this CLI can read); empty if the inventory is unreadable."""
    try:
        inventory = Inventory.load(paths.hosts, paths.repo / "scripts/run-study.py")
    except (OSError, ValueError):
        return set()
    return {name for name, host in inventory.hosts.items() if host.kind == "local"}


def running_task(store, row, local):
    """A running task row's Task with its released instances (as labd reads them; hosts.py header)."""
    task = Task.from_dict(json.loads(row["spec"]))
    if task.instances > 1 and row["host"] in local:
        job = store.one("SELECT out FROM jobs WHERE id=?", row["job"])
        if job and job["out"]:
            task.released = read_released(Path(job["out"], ".lab", row["name"], RELEASE_FILE), task.instances)
    elif task.instances > 1:   # remote: the set labd keeps from its status polls (Daemon.note_released)
        try:
            live = json.loads(row["live"] or "{}")
        except (ValueError, IndexError, KeyError):
            live = {}
        task.released = released_indices(live.get("released") if isinstance(live, dict) else None, task.instances)
    return task


def released_note(task):
    """'  3/8 instances released (9 threads freed)', or '' when none are."""
    released = getattr(task, "released", None)
    if not released:
        return ""
    freed = task.threads * len(released) / task.instances
    return f"  {len(released)}/{task.instances} instances released ({freed:g} threads freed)"


def cmd_status(args, paths):
    store = Store(paths, readonly=True)
    rows = store.q("SELECT * FROM jobs ORDER BY submitted DESC LIMIT ?", args.limit)
    if not args.all:
        rows = [r for r in rows if r["state"] not in TERMINAL] + \
               [r for r in rows if r["state"] in TERMINAL][:args.recent]
    now = time.time()
    if args.json:
        print(json.dumps([dict(r, tasks=task_rows(store, r, now)) for r in rows], default=str, indent=1))
        return
    spooled = sorted(p.stem for p in (paths.state / "incoming").glob("*.json")) if (paths.state / "incoming").exists() else []
    width = max([34] + [len(r["id"]) for r in rows] + [len(s) for s in spooled])   # full ids, never cut
    print(f"{'JOB':{width}} {'KIND':10} {'STATE':10} {'RUN/PEND/DONE/BAD':17} {'AGE':>6}  REASON")
    for row in rows:
        counts = {s: 0 for s in ("running", "pending", "done", "bad")}
        for task in store.q("SELECT state FROM tasks WHERE job=?", row["id"]):
            key = task["state"] if task["state"] in counts else "bad" if task["state"] not in ("skipped",) else None
            if key:
                counts[key] += 1
        age = fmt_h((time.time() - (row["submitted"] or time.time())) / 3600)
        tasks = f"{counts['running']}/{counts['pending']}/{counts['done']}/{counts['bad']}"
        reason = row['reason'] or ''
        if not reason and row['state'] not in TERMINAL:
            confined = json.loads(row['spec'] or '{}').get('_confined')
            reason = f"ONE HOST: {confined}" if confined else ''   # labkit/spread.py
        print(f"{row['id']:{width}} {row['kind'][:10]:10} {row['state'][:10]:10} {tasks:17} {age:>6}  {reason[:110]}")
        for label in rule_labels(json.loads(row['spec'])):
            print(f"  {label}")
    for stem in spooled:
        print(f"{stem:{width}} {'?':10} {'spooled':10} {'-':17} {'':>6}  waiting for labd")
    running = store.q("SELECT job, name, state, host, grp, started, spec, live, exec_id FROM tasks WHERE state='running' "
                      "ORDER BY started")
    if running:
        print("\nrunning tasks:")
        now = time.time()
        local = local_hosts(paths)
        learner, jobs = status_learner(store, paths), {}
        for row in running:
            spec = json.loads(row["spec"])
            est = spec.get("est_h")
            elapsed = (now - (row["started"] or now) - frozen_seconds(row, now)) / 3600
            # `~` learned eta, `?` a kind-level hint, plain from est_h (labkit/learn.py).
            learned = learn.for_task_row(learner, store, row, Task.from_dict(spec), jobs)
            set_end = operator_end(row, now)
            eta, note = learn.left_label(learned, est, elapsed, fmt_h,
                                         None if set_end is None else (set_end - now) / 3600)
            frozen = frozen_info(row)
            if frozen and frozen.get("paused"):
                paused = frozen["paused"]
                note += f"  PAUSED {fmt_h((now - paused['at']) / 3600)} ({paused.get('by')}; threads freed)"
            elif frozen:
                by = frozen.get("by") or ["?", "?"]
                note += f"  FROZEN {fmt_h((now - frozen['at']) / 3600)} by {by[0]}/{by[1]}"
            note += released_note(running_task(store, row, local))
            marks = live_of(row)
            note += run_note(run_marks(row, marks if isinstance(marks, dict) else {}, now))
            if spec.get("meta", {}).get("idle_overcommit"):
                note += "  " + spec["meta"]["idle_overcommit"]
            if spec.get("meta", {}).get("toolchain_note"):
                note += "  " + spec["meta"]["toolchain_note"]
            if spec.get("meta", {}).get("placement_note"):
                note += "  " + spec["meta"]["placement_note"]
            if spec.get("meta", {}).get("threads_learned"):
                note += "  " + spec["meta"]["threads_learned"]
            print(f"  {row['job']}/{row['name']} {row['host']}:{group_label(row['grp'])}"
                  f"  up {fmt_h(elapsed)}  left {eta}{note}")
    waiting = [(row["id"], item) for row in store.q(f"SELECT * FROM jobs WHERE state NOT IN "
                                                    f"({','.join('?' * len(TERMINAL))}) ORDER BY submitted", *TERMINAL)
               for item in task_rows(store, row, now) if item["state"] == "pending"]
    if waiting:
        print("\nwaiting tasks:")
        for job_id, item in waiting:
            waited = f" (waited {fmt_h(item['waited_s'] / 3600)}" + (
                f", stuck level {item['stuck_level']})" if item["stuck_level"] else ")") \
                if item["waited_s"] is not None else ""
            print(f"  {job_id}/{item['name']}{waited}: {item['reason']}")
    print_hosts(store, paths, brief=True)
    ec2 = store.kv_get("ec2", dict(state="idle"))
    left = budget_summary(store, paths)
    line = f"ec2: {ec2.get('state')}"
    if ec2.get("approval"):
        line += f" (request {ec2['approval']})"
    if ec2.get("type_note") and ec2.get("state") in ("approved", "launching", "up"):
        line += f"; {ec2.get('type')}: {ec2['type_note']}"
    open_requests = store.q("SELECT id, request FROM approvals WHERE state='open'")
    for request in open_requests:
        details = json.loads(request["request"])
        line += (f"\n  approval needed {request['id']}: {details.get('eligible_tasks')} tasks, local ETA "
                 f"{fmt_h(details.get('local_eta_h'))}, {details.get('instance_type')} ETA {fmt_h(details.get('ec2_eta_h'))}"
                 f" ~${details.get('est_usd')}  {fill_label(details)}"
                 + (f"  (transfer now ${details['transfer_usd_gb_now']:g}/GB, {details.get('transfer_month_gb', 0):g} GB"
                    " out this month)" if details.get("transfer_usd_gb_now") is not None else "")
                 + (f"  sizing {details['sizing']}" if details.get("sizing") else "")
                 + (f"\n    type: {details['type_note']} (second choice {details.get('fallback')})"
                    if details.get("type_note") else "")
                 + f"  ->  lab approve ec2 {request['id']} --max-hours H --max-usd D"
                 f" (ec2 budget left ${left['remaining']:.2f})")
    print(line)
    print_gpu_lanes(store, paths)
    print(budget.status_line(left))
    tail = store.kv_get("ec2-tail", {})
    if tail:
        print(f"  EC2 tail: {tail['moved']} tasks moved home; ~{tail['est_h_saved']:.2f} task h saved, "
              f"~${tail['usd_saved']:.2f} instance cost saved")
    plan = store.kv_get("ec2-tail-plan", {})
    if plan and ec2.get("state") == "up":
        when = time.strftime("%H:%M", time.localtime(plan.get("t", 0)))
        if plan.get("moves"):
            print(f"  EC2 tail plan {when}: moved {', '.join(plan['moves'])}; saves {plan['saved_h']:.2f} h, "
                  f"costs ${plan['cost_usd']:.2f}, benefit ${plan['benefit_usd']:.2f}")
        else:
            print(f"  EC2 tail plan {when}: no move ({plan.get('why')})")


def task_rows(store, job, now):
    """A job's tasks for `lab status` (the common interface): {name, state, host, reason, waiting_since,
    waited_s, stuck_level, confined, ran_s, overrun_level, idle_s, idle_what, test_failed}, full ids. `waiting_since` and `stuck_level` come from the task row's
    `live` JSON (labd writes them; None until it has). A pending task never has a blank reason: its
    unfinished dependencies, else "no reason recorded"."""
    rows = store.q("SELECT name, state, host, reason, spec, live, started FROM tasks WHERE job=? ORDER BY seq", job["id"])
    states = {r["name"]: r["state"] for r in rows}
    try:
        note = json.loads(job["spec"] or "{}").get("_confined") or ""
    except ValueError:
        note = ""
    out = []
    for row in rows:
        try:
            live = json.loads(row["live"] or "{}")
        except ValueError:
            live = {}
        live = live if isinstance(live, dict) else {}
        reason = row["reason"]
        if row["state"] == "pending" and not reason:
            try:
                deps = [d for d in json.loads(row["spec"] or "{}").get("deps") or () if states.get(d) != "done"]
            except ValueError:
                deps = []
            reason = f"after {', '.join(deps)} (dependency)" if deps else "no reason recorded"
        # A task labd requeued by itself after a VRAM watchdog stop says so while it waits (its row's
        # `live` keeps the requeue's reason until the next launch; Daemon.watchdog_requeue).
        requeued = live.get("requeued")
        if row["state"] == "pending" and requeued and not (reason or "").startswith("requeued:"):
            reason = f"{reason}; requeued: {requeued}" if reason else f"requeued: {requeued}"
        since = live.get("waiting_since")
        since = since if isinstance(since, (int, float)) and not isinstance(since, bool) else None
        confined = live.get("confined") or next((part for part in note.split("; ")
                                                 if part.startswith(f"{row['name']} can run")), None)
        out.append(dict(name=row["name"], state=row["state"], host=row["host"], reason=reason,
                        waiting_since=since,
                        waited_s=round(now - since, 1) if since is not None and row["state"] == "pending" else None,
                        stuck_level=live.get("stuck_level") if isinstance(live.get("stuck_level"), int) else None,
                        confined=confined, **run_marks(row, live, now)))
    return out


def run_marks(row, live, now):
    """A running task's run watch (labkit/runwatch.py): ran_s (frozen time left out), overrun_level,
    idle_s and idle_what (the longest idle streak past a threshold), test_failed, and wrapper_wait: what its
    wrapper waits for, {what, holder, since} (Daemon.note_wait); None when not set."""
    running = row["state"] == "running"
    started = row["started"] if "started" in row.keys() else None
    ran = None
    if running and isinstance(started, (int, float)):
        ran = round(max(0.0, now - started - frozen_seconds(row, now)), 1)
    level = live.get("overrun_level")
    idle, what = None, None
    for name, entry in sorted((live.get("idle") or {}).items()) if running and isinstance(live.get("idle"), dict) else ():
        if isinstance(entry, dict) and isinstance(entry.get("since"), (int, float)) and entry.get("level"):
            if idle is None or now - entry["since"] > idle:
                idle, what = round(now - entry["since"], 1), name
    wrapper_wait = live.get("wrapper_wait") if running and isinstance(live.get("wrapper_wait"), dict) else None
    return dict(ran_s=ran, overrun_level=level if running and isinstance(level, int) and level else None,
                idle_s=idle, idle_what=what, test_failed=live.get("test_failed") or None,
                wrapper_wait=wrapper_wait)


def run_note(item):
    """The `lab status` note for a running task's run watch marks (run_marks), or ''."""
    note = ""
    wait = item.get("wrapper_wait")
    if wait:
        since = wait.get("since")
        for_how_long = f" {fmt_h((time.time() - since) / 3600)}" if isinstance(since, (int, float)) else ""
        note += f"  WAITING{for_how_long} for {wait.get('what')}" + (
            f", held by {wait['holder']}" if wait.get("holder") else "") + " (not started its command)"
    if item["overrun_level"]:
        note += f"  overrun level {item['overrun_level']}"
    if item["idle_s"] is not None:
        note += f"  idle {item['idle_s'] / 60:.0f} min ({item['idle_what']})"
    if item["test_failed"]:
        note += f"  test failed: {item['test_failed'][:80]}"
    return note


def status_learner(store, paths):
    """A Learner over the store's executions with hosts.toml's [lab] learn_* settings."""
    try:
        get = Inventory.load(paths.hosts).get
    except (OSError, ValueError, tomllib.TOMLDecodeError):
        get = None
    learner = learn.Learner(store, get, clock=time.time)
    learner.refresh()
    return learner


def budget_summary(store, paths):
    """The EC2 budget as labd counts it (read-only; spend comes from the store or the event log)."""
    try:
        inventory = Inventory.load(paths.hosts, paths.repo / "scripts/run-study.py")
        price_of = lambda name: inventory.instance_type(name).get("spot_usd_h") if name else None  # noqa: E731
        egress = inventory.ec2
    except (OSError, ValueError, KeyError):
        price_of = lambda name: None  # noqa: E731
        egress = None
    return budget.summary(store, store.kv_get("ec2", dict(state="idle")), price_of, time.time(), paths.events,
                          egress=egress)


def cmd_budget(args, paths):
    if args.action is None:
        if args.usd is not None or args.note:
            raise SpecError("use `lab budget grant USD --note TEXT`")
        print(budget.report(budget_summary(Store(paths, readonly=True), paths)))
        return
    if args.action == "transfer":
        if args.usd is None:
            raise SpecError("lab budget transfer needs GB")
        budget.check_transfer(args.usd, args.note)
        at = budget.parse_at(args.at, time.time())
        spool(paths, "control", dict(op="transfer", gb=args.usd, note=args.note.strip(), at=at),
              f"{time.time():.6f}-transfer")
        print(f"transfer entry queued: {args.usd:g} GB out \"{args.note.strip()}\" (labd records it on its next tick)")
        return
    if args.usd is None:
        raise SpecError("lab budget grant needs USD")
    budget.check_grant(args.usd, args.note)
    at = budget.parse_at(args.at, time.time())
    spool(paths, "control", dict(op="grant", usd=args.usd, note=args.note.strip(), at=at),
          f"{time.time():.6f}-grant")
    print(f"budget grant queued: ${args.usd:.2f} \"{args.note.strip()}\" (labd records it on its next tick)")


def print_hosts(store, paths, brief=False):
    try:
        inventory = Inventory.load(paths.hosts, paths.repo / "scripts/run-study.py")
    except OSError as error:
        print(f"hosts: cannot read {paths.hosts}: {error}")
        return
    every = store.q("SELECT job, name, host, grp, spec, live FROM tasks WHERE state='running'")
    running = [r for r in every if not frozen_info(r)]   # a frozen task's threads are idle; its memory is not
    local = {name for name, host in inventory.hosts.items() if host.kind == "local"}
    tasks = {(r["job"], r["name"]): running_task(store, r, local) for r in running}
    print("\nhosts:" if brief else f"{'HOST':10} {'KIND':6} {'ARCH':8} {'STATE':6} {'THREADS':>12} {'MEM GB':>10}  GROUPS / NOTES")
    for name, host in inventory.hosts.items():
        probe = store.kv_get(f"host:{name}", {})
        up = host.kind == "local" or probe.get("up")
        mine = [r for r in running if r["host"] == name]
        threads = sum(json.loads(r["spec"])["threads"] for r in mine)
        freed = sum(sum(charges(Task.from_dict(json.loads(r["spec"])), r["grp"]).values())
                    - sum(charges(tasks[r["job"], r["name"]], r["grp"]).values()) for r in mine)
        threads -= freed
        build, quick = (sum(json.loads(r["spec"])["threads"] for r in mine if lane(json.loads(r["spec"])) == which)
                        for which in ("build", "quick"))
        frozen = [r for r in every if r["host"] == name and frozen_info(r)]
        mem = sum(json.loads(r["spec"])["mem_gb"] for r in mine + frozen)
        groups = probe.get("groups") or host.groups or []
        per = []
        for index, group in enumerate(groups):
            used = sum(charges(tasks[r["job"], r["name"]], r["grp"]).get(index, 0) for r in mine)
            cap = int(len(group) * host.usable / max(1, sum(map(len, groups))))
            per.append(f"g{index} {used:g}/{cap}")
        notes = " ".join(per) or "groups unknown (probe)"
        held = [r for r in frozen if not paused_info(r)]
        paused = [r for r in frozen if paused_info(r)]
        if held:
            notes += f"; {len(held)} frozen ({sum(json.loads(r['spec'])['threads'] for r in held)} threads)"
        if paused:
            notes += f"; {len(paused)} paused ({sum(json.loads(r['spec'])['threads'] for r in paused)} threads freed)"
        if freed:
            notes += f"; {freed:g} threads freed by released instances"
        if probe.get("launcher"):
            notes += f"; launcher {probe['launcher']}"
        if hostos.is_darwin(host):
            notes += f"; {hostos.NO_PIN}; launcher darwin" + ("; caffeinate -i while tasks run" if host.caffeinate else "")
        if not host.auto_place:
            notes += "; takes only jobs that name it"
        if host.timing_named_only:
            notes += "; timing jobs only when they name it"
        if probe.get("load") is not None:
            notes += f"; load {probe['load']}"
        if host.kind == "local":
            notes += f"; load {os.getloadavg()[0]:.1f}"
        if host.idle_overcommit:
            sample = store.kv_get(f"idle-cpu:{name}", {}) if host.kind == "local" else probe
            busy = sample.get("busy", sample.get("load"))
            at = sample.get("sampled_at", sample.get("checked"))
            fresh = at is not None and 0 <= time.time() - at <= float(inventory.get("probe_s", 300))
            idle = f"{max(0, host.cpus - busy):.1f} idle threads measured" if busy is not None and fresh else "awaiting fresh CPU sample"
            borrowed = sum(json.loads(r["spec"])["threads"] for r in mine
                           if json.loads(r["spec"]).get("meta", {}).get("idle_overcommit"))
            notes += f"; idle overcommit: {idle}, {borrowed:g} borrowed threads"
        if host.kind == "ssh" and host.root and probe.get("up"):
            have = toolchain.probe_summary(probe)
            want = toolchain.local_toolchain()
            if toolchain.rust_tool(want) not in toolchain.probe_tools(probe):
                notes += f"; labd rust {want} missing{f' (has {have})' if have else ''}: cargo jobs stay home (lab bootstrap {name})"
            else:
                notes += f"; labd {have}"
        if host.kind == "local" and (host.gpu_reserve_threads or host.gpu_reserve_mem_gb):
            notes += (f"; GPU reserve {host.gpu_reserve_threads} threads {host.gpu_reserve_mem_gb:g} GB"
                      " (CPU work tries other hosts first)")
        if not host.enabled:
            notes += "; disabled"
        state = "up" if up else "down"
        thread_label = host.thread_label(threads, build, quick)
        if brief:
            print(f"  {name:9} {state:5} {thread_label} threads  {mem:.0f}/{host.max_mem_gb:.0f} GB  {notes}")
        else:
            print(f"{name:10} {host.kind:6} {host.arch:8} {state:6} {thread_label:>12} "
                  f"{f'{mem:.0f}/{host.max_mem_gb:.0f}':>10}  {notes}")
    if not brief:
        for name in inventory.ec2.get("types", []):
            info = inventory.instance_type(name)
            fallback = f"; fallback {info['fallback']}" if info.get("fallback") else ""
            print(f"{'ec2':10} {'ec2':6} {info.get('arch', '?'):8} {'-':6} {info.get('cpus', '?'):>12} "
                  f"{info.get('mem_gb', '?'):>10}  {name}: ~${info.get('spot_usd_h')}/h spot (assumed), approval per launch{fallback}")


def fmt_clock(at):
    return time.strftime("%Y-%m-%d %H:%M:%S", time.localtime(at)) if at else "?"


def cmd_gpu(args, paths):
    """`lab gpu status`: the GPU fault watch, the lanes and recent fault notes. `lab gpu resume [HOST]`:
    a no-op kept for old habits (GPU faults hold nothing since 2026-12-06); it drops a hold an older labd
    left, if any."""
    store = Store(paths, readonly=True)
    holds = store.kv_get(HOLD_KEY, {})
    if args.action == "resume":
        if args.host and args.host.endswith("-5090"):
            args.host = args.host.removesuffix("-5090")
        if holds:
            spool(paths, "control", dict(op="gpu-resume", host=args.host), f"{time.time():.6f}-gpu-resume")
        print("gpu resume: nothing to do; GPU faults no longer hold a lane (they are notes in `lab status`)"
              + (f"; an old hold on {', '.join(holds)} is dropped on labd's next tick" if holds else ""))
        return
    watch = store.kv_get(WATCH_KEY)
    if watch is None:
        print("gpu watch: not reported yet (labd has not run the GPU guard)")
    elif watch.get("state") == "watching":
        print(f"gpu watch: watching the kernel log ({watch.get('source')}) for NVRM Xid since "
              f"{fmt_clock(watch.get('at'))}; GPU task logs for device loss")
    else:
        print(f"gpu watch: kernel log {watch.get('state')}" + (f" ({watch['error']})" if watch.get("error") else "")
              + "; GPU task logs are still watched for device loss")
    print("gpu faults are recorded as notes only: none stops, delays or refuses a task")
    print_gpu_lanes(store, paths)


def fault_notes(store, now):
    """One line per GPU fault of the last FAULT_NOTE_H hours: a note, it holds nothing."""
    notes = []
    for fault in store.kv_get(FAULTS_KEY, []):
        if now - fault.get("last_at", fault["at"]) > FAULT_NOTE_H * 3600:
            continue
        label = fault["lane"] if "-" in fault["lane"] else f"{fault['lane']}-5090"
        more = f" (+{fault['repeats']} more until {fmt_clock(fault['last_at'])})" if fault.get("repeats") else ""
        notes.append(f"note: GPU fault {fmt_clock(fault['at'])} on {label} ({fault['source']}){more}, "
                     f"nothing held: {fault['line'][:200]}")
    return notes


def print_gpu_lanes(store, paths):
    holds = store.kv_get(HOLD_KEY, {})
    names = {}
    share_caps = {}
    try:
        inventory = Inventory.load(paths.hosts, paths.repo / "scripts/run-study.py")
        for host in inventory.hosts.values():
            share_caps[host.name] = host.gpu_share_max
            for lane_name in host.gpu_names:
                key = host.name if lane_name == "5090" else f"{host.name}-{lane_name}"
                names[key] = (host.name, lane_name, f"{host.name}-{lane_name}")
    except OSError:
        pass
    running = [r for r in store.q("SELECT job, name, host, spec FROM tasks WHERE state='running'")
               if json.loads(r["spec"]).get("gpu")]
    for note in fault_notes(store, time.time()):
        print(note)
    in_use = store.kv_get(IN_USE_KEY, {})   # the owner's own use of each card (GpuGuard.in_use)
    for key in dict.fromkeys(list(names) + list(holds)):
        host_name, lane_name, label = names.get(key, (key, "5090", key))
        hold = holds.get(key)
        if hold:
            print(f"{label}: HELD since {fmt_clock(hold['at'])}: {hold['source']}")
            print(f"  line: {hold['line']}")
            if hold.get("stopped"):
                print(f"  stopped: {', '.join(hold['stopped'])}")
            if hold.get("repeats"):
                print(f"  {hold['repeats']} more fault lines since, last {fmt_clock(hold.get('last_at'))}: "
                      f"{hold.get('last_line', '')[:160]}")
            print(f"  no GPU task starts on {label} until `lab gpu resume {label}`; CPU tasks run on")
        else:
            rows = [r for r in running
                    if r["host"] == host_name and gpu_lane(json.loads(r["spec"])["gpu"]) == lane_name]
            mine = []
            shared_budget = 0
            shared_count = 0
            for row in rows:
                spec = json.loads(row["spec"])
                detail = f"{row['job']}/{row['name']}"
                if spec.get("gpu_share", False):
                    shared_count += 1
                    shared_budget += spec["vram_gb"]
                    detail += f" (shared {spec['vram_gb']:g} GiB)"
                moved = spec.get("meta", {}).get("gpu_moved")
                if moved and moved.get("gpu") is not True:
                    detail += f" (moved from the 5090: {moved['why']})"
                elif moved or spec.get("meta", {}).get("gpu_given"):
                    detail += f" ({moved_note(Task.from_dict(spec))})"
                mine.append(detail)
            outside = in_use.get(label) or {}
            state = outside["reason"].removeprefix(f"{label} ") if outside.get("reason") else "open"
            line = f"{label}: {state}" + (f"; running {', '.join(mine)}" if mine else "")
            if shared_count:
                cap = share_caps.get(host_name, "?")
                line += f"; shared {shared_count}/{cap}, VRAM budget {shared_budget:g} GiB + 3 GiB reserve"
            print(line)
            idle = idle_exclusive_reason(store, host_name, lane_name, time.time())
            if idle:
                print(f"  {idle}")
            watch = store.kv_get(f"{WATCH_KEY}:{host_name}", {})
            if remote_lane(lane_name):
                print(f"  ssh kernel watch: {watch.get('state', 'starting')}" +
                      (f" ({watch['error']})" if watch.get("error") else ""))
    for row in store.q("SELECT job, name, host, state, spec, reason FROM tasks WHERE state IN ('pending','running')"):
        spec = json.loads(row["spec"])
        if spec.get("meta", {}).get("timing_for"):
            print(f"  {row['job']}/{row['name']}: timing phase {row['state']}; exclusive; "
                  f"{spec['timeout_h'] * 60:g} min cap" + (f"; {row['reason']}" if row['reason'] else ""))
            continue
        build_name = spec.get("meta", {}).get("prebuild")
        if not build_name:
            continue
        build = store.one("SELECT state, host, reason FROM tasks WHERE job=? AND name=?", row["job"], build_name)
        lane_name = gpu_lane(spec["gpu"])
        host = row["host"] or build["host"] or "unassigned"
        if build["state"] != "done":
            detail = f"prebuild {build['state']}; no GPU reservation"
            if build["reason"]:
                detail += f"; {build['reason']}"
        else:
            detail = f"GPU phase {row['state']}"
            if row["reason"]:
                detail += f"; {row['reason']}"
        print(f"  {row['job']}/{row['name']} ({host}-{lane_name}): {detail}")


def cmd_hosts(args, paths):
    print_hosts(Store(paths, readonly=True), paths)


def cmd_bootstrap(args, paths, transport=None):
    """`lab bootstrap HOST`: install labd's own rustup and the desktop's rustc under the host's root
    (labkit/toolchain.py bootstrap_script), so cargo jobs may run there; nextest is the host's own.
    Idempotent; owned ssh hosts only (local hosts use their own cargo, EC2 installs per launch)."""
    inventory = Inventory.load(paths.hosts)
    host = inventory.hosts.get(args.host)
    if host is None and args.host == "ec2":
        raise ValueError("lab bootstrap is for owned ssh hosts; EC2 installs its toolchain per launch")
    if host is None:
        raise ValueError(f"no host {args.host!r} in {paths.hosts}")
    if host.kind != "ssh" or host.address in (None, "local"):
        raise ValueError(f"lab bootstrap is for owned ssh hosts; {args.host} is {host.kind}"
                         + (" (EC2 installs its toolchain per launch)" if host.kind == "ec2" else
                            " (local cargo runs as is)" if host.kind == "local" else ""))
    if not host.root:
        raise ValueError(f"host {args.host} has no root: labd writes only under it")
    rust = args.toolchain or toolchain.local_toolchain(max_age_s=0)
    if not re.fullmatch(r"\d+\.\d+\.\d+", rust):
        raise ValueError(f"local rustc version unreadable ({rust!r}); give --toolchain X.Y.Z")
    script = toolchain.bootstrap_script(host.root, rust)
    if args.print:
        print(script, end="")
        return 0
    if transport is None:
        from .launch import SshTransport
        transport = SshTransport(host.address, host.ssh_options)
    print(f"lab bootstrap {args.host}: rust {rust} under {host.root} "
          f"(log {host.root}/logs/bootstrap.log)", flush=True)
    done = transport.run(script, timeout=args.timeout)
    sys.stdout.write(done.stdout)
    sys.stderr.write(done.stderr)
    if done.returncode:
        print(f"lab bootstrap {args.host}: FAILED (exit {done.returncode})", file=sys.stderr)
        return done.returncode
    print(f"lab bootstrap {args.host}: done; labd's next probe of {args.host} (probe_s) admits cargo jobs there")
    return 0


def cmd_cancel(args, paths):
    spool(paths, "control", dict(op="cancel", job=args.job), f"{time.time():.6f}-cancel")
    print(f"cancel queued for {args.job}")


def cmd_revive(args, paths):
    spool(paths, "control", dict(op="revive", job=args.job), f"{time.time():.6f}-revive")
    print(f"revive queued for {args.job}")


def cmd_pause(args, paths):
    """Freeze a job's running tasks (and hold its pending ones) or one task; their threads go back
    to other work, their memory and GPU stay held. `lab resume` runs them again at once."""
    pause_spool(args, paths, "pause")


def cmd_resume(args, paths):
    pause_spool(args, paths, "resume")


def pause_spool(args, paths, op):
    job_id, _, name = args.target.partition("/")
    store = Store(paths, readonly=True)
    row = store.one("SELECT state FROM jobs WHERE id=?", job_id)
    if row is None:
        raise SpecError(f"no job {job_id}")
    if row["state"] in TERMINAL:
        raise SpecError(f"job {job_id} already ended ({row['state']})")
    if name and store.one("SELECT name FROM tasks WHERE job=? AND name=?", job_id, name) is None:
        raise SpecError(f"no task {args.target}")
    spool(paths, "control", dict(op=op, target=args.target), f"{time.time():.6f}-{op}")
    print(f"{op} queued for {args.target} (`lab events --job {job_id}` shows the result)")


def cmd_share(args, paths):
    """Queue a sharing change; only labd updates persisted jobs/tasks."""
    validate_gpu(True, args.vram, gpu_share=True)
    store = Store(paths, readonly=True)
    try:
        row = store.one("SELECT state FROM jobs WHERE id=?", args.job)
        if row is None and not (paths.state / "incoming" / f"{args.job}.json").exists():
            raise SpecError(f"no job {args.job}")
        if row is not None and row["state"] in TERMINAL:
            raise SpecError(f"job {args.job} already ended ({row['state']})")
    finally:
        store.db.close()
    spool(paths, "control", dict(op="share", job=args.job, vram_gb=args.vram),
          f"{time.time():.6f}-share")
    print(f"sharing change queued for {args.job}: pending 5090 tasks, {args.vram:g} GiB each")


def cmd_unpin(args, paths):
    """Queue widening a job's host pin; labd changes its pending tasks only (Daemon.unpin_job)."""
    store = Store(paths, readonly=True)
    try:
        row = store.one("SELECT state FROM jobs WHERE id=?", args.job)
        if row is None:
            raise SpecError(f"no job {args.job}" + (" (still in incoming; try after labd takes it)"
                                                    if (paths.state / "incoming" / f"{args.job}.json").exists() else ""))
        if row["state"] in TERMINAL:
            raise SpecError(f"job {args.job} already ended ({row['state']})")
        counts = {r["state"]: r["n"] for r in store.q(
            "SELECT state, COUNT(*) AS n FROM tasks WHERE job=? GROUP BY state", args.job)}
    finally:
        store.db.close()
    if not counts.get("pending") and counts.get("running"):
        raise SpecError(f"job {args.job} has no pending tasks; its {counts['running']} running task(s) keep their host")
    if args.to:
        try:
            known = set(Inventory.load(paths.hosts).hosts) | {"ec2"}
        except OSError:
            known = None
        unknown = [h for h in args.to if known is not None and h not in known]
        if unknown:
            raise SpecError(f"unknown host(s) {', '.join(unknown)}; known: {', '.join(sorted(known))}")
    spool(paths, "control", dict(op="unpin", job=args.job, hosts=args.to or None), f"{time.time():.6f}-unpin")
    print(f"unpin queued for {args.job}: pending tasks may run on " + (", ".join(args.to) if args.to else
          "any host their needs allow") + "; running tasks keep their host (lab events: unpinned / control-error)")


def cmd_priority(args, paths):
    """Raise (or lower) a job's priority; --preempt lets its waiting tasks freeze lower-priority work."""
    store = Store(paths, readonly=True)
    row = store.one("SELECT state FROM jobs WHERE id=?", args.job)
    if row is None and not (paths.state / "incoming" / f"{args.job}.json").exists():
        raise SpecError(f"no job {args.job}")
    if row is not None and row["state"] in TERMINAL:
        raise SpecError(f"job {args.job} already ended ({row['state']})")
    preempt = True if args.preempt else False if args.no_preempt else None
    if preempt:
        try:
            cap = float(Inventory.load(paths.hosts).get("preempt_max_est_h", 2.0))
        except OSError:
            cap = 2.0
        for task in store.q("SELECT name, spec FROM tasks WHERE job=? AND state='pending'", args.job):
            est = json.loads(task["spec"]).get("est_h")
            if not isinstance(est, (int, float)) or est <= 0 or est > cap:
                print(f"warning: {task['name']} has est_h {est}; only tasks with 0 < est_h <= {cap:g} may preempt",
                      file=sys.stderr)
    spool(paths, "control", dict(op="priority", job=args.job, priority=args.priority, preempt=preempt),
          f"{time.time():.6f}-priority")
    flag = {True: " and may preempt", False: " and may not preempt", None: ""}[preempt]
    print(f"priority {args.priority}{flag} queued for {args.job}")


def cmd_estimate(args, paths):
    """Tell labd how many hours a running task (each running task of a job) has left, from now."""
    import math
    if not (math.isfinite(args.left) and args.left > 0):
        raise SpecError(f"--left must be a positive number of hours, not {args.left:g}")
    job_id, _, name = args.target.partition("/")
    store = Store(paths, readonly=True)
    row = store.one("SELECT state FROM jobs WHERE id=?", job_id)
    if row is None:
        raise SpecError(f"no job {job_id}")
    if row["state"] in TERMINAL:
        raise SpecError(f"job {job_id} already ended ({row['state']})")
    tasks = store.q("SELECT name, state FROM tasks WHERE job=?" + (" AND name=?" if name else ""),
                    *((job_id, name) if name else (job_id,)))
    if name and not tasks:
        raise SpecError(f"no task {args.target}")
    if name and tasks[0]["state"] != "running":
        raise SpecError(f"task {args.target} is {tasks[0]['state']}, not running; only a running task takes an estimate")
    running = [t["name"] for t in tasks if t["state"] == "running"]
    if not running:
        raise SpecError(f"job {job_id} has no running tasks; only a running task takes an estimate")
    spool(paths, "control", dict(op="estimate", target=args.target, left_h=args.left),
          f"{time.time():.6f}-estimate")
    print(f"estimate queued: {fmt_h(args.left)} left from now for {job_id}/" + ", ".join(running)
          + " (lab events: estimate-set / control-error)")


def cmd_approve(args, paths):
    if args.what != "ec2":
        raise SpecError("only `lab approve ec2 ID` exists")
    # The daemon checks again when it acts; this refuses early with the same message.
    budget.check(budget_summary(Store(paths, readonly=True), paths), args.max_usd)
    spool(paths, "control", dict(op="approve", what="ec2", id=args.id, max_hours=args.max_hours,
                                 max_usd=args.max_usd, type=args.type), f"{time.time():.6f}-approve")
    print(f"approval queued: {args.id} type={args.type or 'requested'} max {args.max_hours} h / ${args.max_usd}")


def job_final(paths, job_id):
    if not paths.db.exists():
        return None
    row = Store(paths, readonly=True).one("SELECT state, reason FROM jobs WHERE id=?", job_id)
    return dict(row) if row and row["state"] in TERMINAL else None


ALARMS = ("stuck", "overrun", "idle", "test-failed")   # `lab wait --job` returns on these (labkit/stuck.py, runwatch.py)
WAIT_STUCK = 3   # `lab wait --job` exit code for a `stuck` event (0 done, 2 failed/aborted/cancelled, 124 timeout)


def resolve_job(paths, given):
    """The full id of the job `given` names: itself, or the one job (in the store or still spooled)
    whose id starts with it. SpecError when none or several do (a cut-off id never waits forever)."""
    spooled = {p.stem for p in (paths.state / "incoming").glob("*.json")} if (paths.state / "incoming").exists() else set()
    if given in spooled:
        return given
    known = set()
    if paths.db.exists():
        store = Store(paths, readonly=True)
        try:
            if store.one("SELECT id FROM jobs WHERE id=?", given):
                return given
            known = {r["id"] for r in store.q("SELECT id FROM jobs WHERE id LIKE ? ESCAPE '\\'",
                                              given.replace("\\", "\\\\").replace("%", "\\%").replace("_", "\\_") + "%")}
        finally:
            store.db.close()
    known |= {stem for stem in spooled if stem.startswith(given)}
    if len(known) == 1:
        return known.pop()
    if not known:
        raise SpecError(f"no job {given} (lab status shows full ids; a job labd refused has none)")
    raise SpecError(f"{given} names {len(known)} jobs: " + ", ".join(sorted(known)[:5]) + (" ..." if len(known) > 5 else ""))


class QuickJobs:
    """Is an event's job a quick job (`quick = true`: `lab quick`, cargo-slot.sh)? Read from the store
    once per job; a job the store does not know yet is looked up again next time."""

    def __init__(self, paths):
        self.paths, self.seen = paths, {}

    def __call__(self, job):
        if not job:
            return False
        if job not in self.seen and self.paths.db.exists():
            store = Store(self.paths, readonly=True)
            try:
                row = store.one("SELECT spec FROM jobs WHERE id=?", job)
            finally:
                store.db.close()
            if row is not None:
                self.seen[job] = bool(json.loads(row["spec"] or "{}").get("quick"))
        return self.seen.get(job, False)


def cmd_wait(args, paths):
    """The one agent waiter: blocks (sleep loop, no busy CPU) until the job ends or gets an alarm (ALARMS:
    `stuck`, `overrun`, `idle`, `test-failed`; exit 3, unless --ignore-stuck), or until any job ends / needs
    approval (--any-new)."""
    if not args.job and not args.any_new:
        raise SpecError("wait needs --job ID or --any-new")
    job = None
    if args.job:
        job = resolve_job(paths, args.job)
        if job != args.job:
            print(f"lab wait: job {job}", file=sys.stderr)
    started = time.time()
    offset = paths.events.stat().st_size if paths.events.exists() and args.any_new and not job else 0
    deadline = time.monotonic() + args.timeout if args.timeout else None
    quick = QuickJobs(paths) if getattr(args, "no_quick", False) else None
    if job:
        final = job_final(paths, job)
        if final:
            print(json.dumps(dict(event=final["state"], job=job, reason=final["reason"])))
            return 0 if final["state"] == "done" else 2
    while True:
        records, offset = read_events(paths.events, offset)
        for record in records:
            if job and record.get("job") == job:
                if record["event"] in TERMINAL:
                    print(json.dumps(record))
                    return 0 if record["event"] == "done" else 2
                # Only an alarm written while this waiter runs: a re-run waiter waits for the next level.
                if record["event"] in ALARMS and not args.ignore_stuck and float(record.get("t") or 0) >= started:
                    print(json.dumps(record))
                    return WAIT_STUCK
            if args.any_new and not job and record["event"] in WAKE:
                if quick is not None and quick(record.get("job")):
                    continue
                print(json.dumps(record))
                return 0
        if deadline and time.monotonic() >= deadline:
            print("timeout", file=sys.stderr)
            return 124
        time.sleep(args.interval)


def cmd_events(args, paths):
    records, _ = read_events(paths.events)
    for record in records[-args.n:]:
        if args.job and record.get("job") != args.job:
            continue
        print(json.dumps(record))


def history_rows(store, source="all"):
    """Execution rows as dicts; an open live row carries its task's current spans and releases."""
    try:
        rows = [dict(r) for r in store.q("SELECT * FROM executions" + ("" if source == "all" else " WHERE source=?"),
                                         *(() if source == "all" else (source,)))]
    except sqlite3.OperationalError:
        return None
    for row in rows:
        if row["outcome"] is None and row["source"] == "live":
            task = store.one("SELECT live FROM tasks WHERE job=? AND name=?", row["job"], row["task"])
            live = json.loads((task and task["live"]) or "{}")
            spans = list(live.get("spans", []))
            info = live.get("frozen")
            if isinstance(info, dict):
                spans.append(["open", info.get("at"), time.time()])
            row["spans"] = json.dumps(spans)
    return rows


def cmd_history(args, paths):
    """`lab history [--idle [--hours N]]`: read-only summaries of the execution history."""
    store = Store(paths, readonly=True)
    rows = history_rows(store, args.source)
    if rows is None:
        print("no execution history in this store yet (labd records it from LAB-HISTORY on)")
        return 0
    if args.kind:
        rows = [r for r in rows if r["kind"] == args.kind]
    if getattr(args, "learned", False):
        return learned_report(store, paths, args)
    if getattr(args, "waits", False):
        return waits_report(store, rows, args)
    if not args.idle:
        closed = [r for r in rows if r["outcome"] is not None or r["source"] == "replay"]
        print(f"{len(closed)} executions ({args.source}); {len(rows) - len(closed)} still running\n")
        history.report(closed)
        return 0
    try:
        inventory = Inventory.load(paths.hosts, paths.repo / "scripts/run-study.py")
    except OSError as error:
        raise SpecError(f"cannot read {paths.hosts}: {error}")
    capacity = {name: host.usable for name, host in inventory.hosts.items() if host.kind != "ec2"}
    now = time.time()
    t0 = now - args.hours * 3600
    print(f"idle thread-hours, last {args.hours:g} h ({datetime.datetime.fromtimestamp(t0):%m-%d %H:%M} to now)")
    print(f"{'HOST':10} {'CAP':>4} {'CAP H':>9} {'CHARGED H':>10} {'RAW H':>9} {'IDLE H':>9} {'ROWS':>5} {'NO SPEC':>7}")
    for name, item in history.idle_hours(rows, capacity, t0, now, now).items():
        print(f"{name:10} {capacity[name]:4d} {item['capacity_h']:9.1f} {item['charged_h']:10.1f} {item['raw_h']:9.1f} "
              f"{item['idle_h']:9.1f} {item['rows']:5d} {item['skipped']:7d}")
    print()
    for caveat in history.IDLE_CAVEATS:
        print(textwrap.fill(caveat, 110, initial_indent="- ", subsequent_indent="  "))
    first = min((r["started"] for r in rows if r["started"] is not None), default=None)
    if first is None or first > t0:
        print(f"- History starts {'nowhere' if first is None else f'{datetime.datetime.fromtimestamp(first):%m-%d %H:%M}'}: "
              "time before it counts as idle. Run lab history-import once to replay the event log.")
    return 0


def waits_report(store, rows, args):
    """`lab history --waits [--hours N]`: wait thread-hours per host and wait class over the window."""
    now = time.time()
    t0 = now - args.hours * 3600
    pending = [(r["reason"], r["wait"], json.loads(r["spec"]).get("threads", 1)) for r in store.q(
        "SELECT t.reason, t.wait, t.spec FROM tasks t JOIN jobs j ON t.job=j.id WHERE t.state='pending' "
        "AND j.state IN ('running', 'inputs', 'preflight') AND t.wait IS NOT NULL")]
    table = history.wait_hours(rows, pending, t0, now)
    print(f"wait thread-hours by class, last {args.hours:g} h ({datetime.datetime.fromtimestamp(t0):%m-%d %H:%M} "
          "to now)")
    if not table:
        print("no waits recorded in this window")
    order = {name: index for index, name in enumerate(history.WAIT_CLASSES)}
    for host in sorted(table):
        classes = table[host]
        print(f"{host:10} total {sum(classes.values()):9.1f}")
        for cls, value in sorted(classes.items(), key=lambda item: (-item[1], order.get(item[0], 99))):
            print(f"  {cls:20} {value:9.1f}")
    print()
    for caveat in history.WAIT_CAVEATS:
        print(textwrap.fill(caveat, 110, initial_indent="- ", subsequent_indent="  "))
    return 0


def learned_report(store, paths, args):
    """`lab history --learned [--job ID]`: per key and host, closed executions (live, replay), the
    eta, the bound or why there is none, and learned host speed (shown, not acted on)."""
    learner = status_learner(store, paths)
    model = learner.model
    cfg = model.cfg

    def eta_text(estimate):
        if estimate.eta_h is None:
            return "-"
        return f"{estimate.mark() or ''}{fmt_h(estimate.eta_h)} [{estimate.level}{' speed' if estimate.model == 'speed' else ''}, n={estimate.n}]"

    def bound_text(estimate):
        return fmt_h(estimate.bound_h) if estimate.bound_h is not None else f"none: {estimate.bound_why}"

    print(f"learned run times from {model.rows} closed executions (eta: typical, for forecasts and running ends; "
          f"bound: max of >= {cfg['learn_bound_min_samples']:g} clean live samples x {cfg['learn_bound_margin']:g}, "
          "for admission)")
    if args.job:
        job = store.one("SELECT kind, name, spec, out FROM jobs WHERE id=?", args.job)
        if job is None:
            raise SpecError(f"no job {args.job}")
        spec = json.loads(job["spec"] or "{}")
        hosts = sorted({h for (_, h) in model.counts} | set(Inventory.load(paths.hosts).hosts) - {None})
        for row in store.q("SELECT * FROM tasks WHERE job=? ORDER BY seq", args.job):
            task = Task.from_dict(json.loads(row["spec"]))
            keys = learner.keys(task, spec, job["name"], job["kind"])
            print(f"\n{row['name']} ({row['state']}; est_h {task.est_h if task.est_h is not None else '-'}): "
                  f"{learn.label(keys)}")
            for host in hosts:
                estimate = learner.estimate(task, host, spec, job["name"], job["kind"],
                                            learn.task_out(task, job["out"]))
                live, replay = model.counts.get((keys.full, host), (0, 0))
                print(f"  {host:10} live {live:3d} replay {replay:4d}  eta {eta_text(estimate)}  "
                      f"bound {bound_text(estimate)}")
    else:
        items = sorted(model.counts.items(), key=lambda item: -sum(item[1]))
        print(f"\n{'LIVE':>4} {'REPL':>5} {'HOST':10} {'ETA':28} {'BOUND':34} KEY")
        for (full, host), (live, replay) in items[:args.limit]:
            keys = model.keys[full]
            estimate = model.estimate(keys, host)
            speed = model.speed_host.get((keys.speed, host))
            extra = ""
            if speed:
                extra = f"  speed {1 / statistics.median(speed):.0f} sim min/h (n={len(speed)})"
            early = model.early.get(full)
            if early:
                extra += f"  stopped-early n={len(early)} (learned apart)"
            state = model.bounds.get(("dur", full, host))
            if state is not None and state.raises:
                extra += f"  raised {state.raises}x (last: {state.last_raise})"
            print(f"{live:4d} {replay:5d} {str(host)[:10]:10} {eta_text(estimate)[:28]:28} {bound_text(estimate)[:34]:34} "
                  f"{learn.label(keys)}{extra}")
        if len(items) > args.limit:
            print(f"... {len(items) - args.limit} more keys (--limit N)")
    reference, speeds = model.host_speeds()
    if reference:
        print(f"\nhost speed vs {reference} (median over keys run on both; shown only, placement does not use it):")
        for host, (speed, n) in sorted(speeds.items(), key=lambda item: str(item[0])):
            print(f"  {host}: {speed:.2f}x" + (f" ({n} keys)" if n else " (reference)"))
    return 0


def cmd_history_import(args, paths):
    """`lab history-import [--events PATH] [--replace]`: one-off replay of events.jsonl."""
    if not paths.db.exists():
        raise SpecError(f"no store at {paths.db}")
    probe = Store(paths, readonly=True)
    try:
        since = probe.kv_get("history_live_since")
    finally:
        probe.db.close()
    if since is None:
        raise SpecError("this store has no execution history yet: restart labd with LAB-HISTORY first")
    try:
        inventory = Inventory.load(paths.hosts, paths.repo / "scripts/run-study.py")
        arches = {name: host.arch for name, host in inventory.hosts.items() if host.kind != "ec2"}
    except OSError:
        arches = {}
    store = Store(paths)
    count = history.import_events(store, Path(args.events).expanduser() if args.events else paths.events,
                                  replace=args.replace, arch_of=arches.get)
    print(f"imported {count} replay executions (before {datetime.datetime.fromtimestamp(since):%Y-%m-%d %H:%M})")
    return 0


def cmd_library(args, paths):
    """lab library: list the saved-start libraries (read-only); `import` publishes an ab job's saves."""
    from . import library
    root = Path(args.root).expanduser() if args.root else library.default_root(paths.repo)
    if args.action == "list":
        sys.stdout.write(library.listing(root))
        return 0
    if not (args.from_ab and args.arm and args.ages):
        raise SpecError("lab library import needs --from-ab, --arm and --ages")
    source = Path(args.from_ab).expanduser().resolve(strict=True)
    record = json.loads((source / "ab.json").read_text())
    arm = record["arms"][args.arm]
    seeds = sorted({int(p.name[1:]) for p in (source / "continuation" / args.arm).glob("s*") if p.name[1:].isdigit()})
    sources = [dict(seed=seed, runs=[source / stage / args.arm / f"s{seed}" / "run"
                                    for stage in ("early", "continuation")
                                    if (source / stage / args.arm / f"s{seed}" / "run").is_dir()],
                    census=source / "continuation" / args.arm / f"s{seed}" / "census.csv") for seed in seeds]
    config_path = Path(arm["config_path"]).relative_to(arm["tree"]).as_posix()
    name = args.name or library.default_name(config_path)
    generation = args.generation or f"{source.name}-{args.arm}-{arm['commit'][:8]}"
    ages = [int(a) for a in args.ages.split(",")]
    target, manifest = library.publish(root, name, generation, sources, ages, arm["commit"], config_path,
                                       arm.get("config_sha256"), source / args.arm / "expanded.toml",
                                       f"imported from {source} arm {args.arm}", args.tolerance_min,
                                       make_current=not args.no_current)
    print(f"published {len(manifest['saves'])} saves to {target}; refused {len(manifest['refused'])}")
    for refusal in manifest["refused"]:
        print(f"  refused s{refusal['seed']} age {refusal['age']}: {refusal['reason'][:200]}")
    return 0


def cmd_kinds(args, paths):
    for name, kind in sorted(load_kinds().items()):
        print(f"{name:12} {kind.description}")


UNIT = """[Unit]
Description=Cubarium lab daemon: owns sim, test and build jobs (scripts/lab)
After=default.target

[Service]
Type=simple
ExecStart={python} {labd}
Environment={env}
Restart=on-failure
RestartSec=10
# Tasks are their own transient units; stopping labd never stops them.
KillMode=mixed
TimeoutStopSec=20

[Install]
WantedBy=default.target
"""


def cmd_install(args, paths):
    unit = Path("~/.config/systemd/user/labd.service").expanduser()
    env = " ".join(shlex.quote(f"{k}={v}") for k, v in (("PATH", os.environ.get("PATH", "/usr/bin")),
                                                       *(("LABD_" + k.upper(), str(getattr(paths, k)))
                                                         for k in ("state", "cache", "runs", "hosts"))))
    text = UNIT.format(python=sys.executable, labd=paths.repo / "scripts/lab/labd", env=env)
    if args.print:
        print(text)
        return
    unit.parent.mkdir(parents=True, exist_ok=True)
    unit.write_text(text)
    print(f"wrote {unit}")
    if not args.no_start:
        subprocess.run(["systemctl", "--user", "daemon-reload"], check=True)
        subprocess.run(["systemctl", "--user", "enable", "--now", "labd.service"], check=True)
        print("labd.service enabled and started")


def cmd_daemon(args, paths):
    from .daemon import Daemon
    daemon = Daemon(paths)
    daemon.run(tick=args.tick)


def cmd_install_cli(args, paths):
    """Link the live checkout's launcher without touching the daemon or shell config."""
    target = paths.repo / "scripts/lab/lab"
    link = Path(args.bin_dir).expanduser() / "lab"
    if link.is_symlink() and link.resolve() == target.resolve():
        print(f"already installed: {link}")
        return
    if link.exists() or link.is_symlink():
        raise SpecError(f"{link} already exists; choose another --bin-dir")
    link.parent.mkdir(parents=True, exist_ok=True)
    link.symlink_to(target)
    print(f"installed {link} -> {target}")
    if str(link.parent) not in os.environ.get("PATH", "").split(os.pathsep):
        print(f"add {link.parent} to PATH to run lab from any directory")
    print("Run lab to open the dashboard, or lab --help for commands.")


def main(argv=None):
    parser = argparse.ArgumentParser(prog="lab", description=__doc__)
    parser.add_argument("--state", help="state dir (default ~/.local/state/labd or $LABD_STATE)")
    parser.add_argument("--cache")
    parser.add_argument("--runs")
    parser.add_argument("--hosts")
    parser.set_defaults(command="top", once=False)
    sub = parser.add_subparsers(dest="command")
    p = sub.add_parser("submit", help="validate SPEC (toml/json), pin commits, spool it; prints the job id, then "
                       "where and when each task group starts; refuses a job only one host could run")
    p.add_argument("spec")
    p.add_argument("--name")
    p.add_argument("--dry-run", action="store_true", help="check and print where it would start; submit nothing")
    p = sub.add_parser("quick", help="lab quick [--name N] [--mem-gb G] [--threads T] [--out DIR] -- CMD...: "
                       "one command task in the quick lane, run here; prints the job id and output dir")
    p.add_argument("--name")
    p.add_argument("--threads", type=int, default=1)
    p.add_argument("--mem-gb", type=float, default=2.0)
    p.add_argument("--out", help="output dir (default: the runs dir / job id)")
    p.add_argument("argv", nargs=argparse.REMAINDER)
    p = sub.add_parser("status")
    p.add_argument("--all", action="store_true")
    p.add_argument("--json", action="store_true")
    p.add_argument("--limit", type=int, default=200)
    p.add_argument("--recent", type=int, default=8)
    p = sub.add_parser("top", help="interactive jobs, tasks, logs and events (default command)")
    p.add_argument("--once", action="store_true", help="print one plain-text frame and exit")
    sub.add_parser("hosts")
    p = sub.add_parser("bootstrap", help="lab bootstrap HOST: install labd's rustup and the local rustc under an ssh "
                       "host's root (idempotent; never local or EC2; nextest is the host's own)")
    p.add_argument("host")
    p.add_argument("--toolchain", help="rust version (default: this machine's rustc)")
    p.add_argument("--timeout", type=float, default=1800, help="seconds for the remote script (default 1800)")
    p.add_argument("--print", action="store_true", help="print the script, run nothing")
    p = sub.add_parser("cancel")
    p.add_argument("job")
    p = sub.add_parser("revive", help="lab revive JOB: run an aborted job's lost and skipped tasks, and an aborted "
                       "or done job's runs its host's shutdown killed, again, each from its newest checkpoint (home or S3); "
                       "an aborted job's tasks a VRAM watchdog stopped run again on whichever lane is open, a nextest "
                       "suite only with the tests that had not passed")
    p.add_argument("job")
    p = sub.add_parser("share", help="mark pending 5090 tasks shared; running tasks keep their settings")
    p.add_argument("job")
    p.add_argument("--vram", type=float, required=True, help="peak GiB per task (required)")
    p = sub.add_parser("unpin", help="lab unpin JOB [--to HOST ...]: widen a queued job's host pin to whatever "
                       "its needs allow (or to the named hosts); pending tasks only, running ones are refused")
    p.add_argument("job")
    p.add_argument("--to", nargs="+", metavar="HOST", help="the hosts to allow instead (default: by needs)")
    p = sub.add_parser("priority", help="lab priority JOB N [--preempt|--no-preempt]: set a job's priority; "
                       "--preempt lets its waiting tasks (est_h within [lab] preempt_max_est_h) freeze running "
                       "tasks of strictly lower priority until they finish")
    p.add_argument("job")
    p.add_argument("priority", type=int)
    group = p.add_mutually_exclusive_group()
    group.add_argument("--preempt", action="store_true")
    group.add_argument("--no-preempt", action="store_true")
    p = sub.add_parser("estimate", help="lab estimate JOB[/TASK] --left H: a running task (each running task of "
                       "a job) has H hours left from now; reservations and backfill plan with it, never learned from")
    p.add_argument("target")
    p.add_argument("--left", type=float, required=True, metavar="H", help="hours left, from now (positive)")
    p = sub.add_parser("pause", help="lab pause JOB|JOB/TASK: freeze running tasks (systemd freezer / SIGSTOP) "
                       "and free their threads for other work; a job pause also holds its pending tasks")
    p.add_argument("target")
    p = sub.add_parser("resume", help="lab resume JOB|JOB/TASK: run paused tasks again now (their threads are "
                       "charged again even if that oversubscribes the host)")
    p.add_argument("target")
    p = sub.add_parser("gpu", help="lab gpu status: the GPU fault watch and any held GPU lane; "
                       "lab gpu resume [HOST]: a no-op (GPU faults are notes and hold nothing since 2026-12-06)")
    p.add_argument("action", nargs="?", choices=["status", "resume"], default="status")
    p.add_argument("host", nargs="?")
    p = sub.add_parser("approve", help="lab approve ec2 ID --max-hours H --max-usd D [--type T]")
    p.add_argument("what")
    p.add_argument("id")
    p.add_argument("--max-hours", type=float, required=True)
    p.add_argument("--max-usd", type=float, required=True)
    p.add_argument("--type")
    p = sub.add_parser("budget", help="lab budget: EC2 granted/spent/committed/remaining; "
                       "lab budget grant USD --note TEXT [--at ISO]: record Wrysk's authorization; "
                       "lab budget transfer GB --note TEXT [--at ISO]: record EC2 egress labd did not measure "
                       "(e.g. from the AWS bill)")
    p.add_argument("action", nargs="?", choices=["grant", "transfer"])
    p.add_argument("usd", nargs="?", type=float, help="USD for a grant, GB for a transfer entry")
    p.add_argument("--note", help="his words authorizing it (required for a grant)")
    p.add_argument("--at", help="when he authorized it, ISO date/time (default now)")
    p = sub.add_parser("wait", help="block until --job ends (exit 0 done, 2 failed) or gets a stuck event (exit 3), "
                       "or until any job ends / needs approval (--any-new)")
    p.add_argument("--job", help="a job id or a unique prefix of one (an unknown id fails at once)")
    p.add_argument("--any-new", action="store_true")
    p.add_argument("--no-quick", action="store_true", help="--any-new: skip quick jobs' events (lab quick, cargo-slot.sh)")
    p.add_argument("--ignore-stuck", action="store_true", help="--job: wait on through alarms (stuck, overrun, idle, test-failed)")
    p.add_argument("--interval", type=float, default=20)
    p.add_argument("--timeout", type=float)
    p = sub.add_parser("events")
    p.add_argument("-n", type=int, default=30)
    p.add_argument("--job")
    sub.add_parser("kinds")
    p = sub.add_parser("library", help="lab library [list]: the saved-start libraries ab forks load "
                       "(start_library); lab library import --from-ab JOBDIR --arm NAME --ages 240,720: publish "
                       "an ab job's saves that passed liveness as a generation")
    p.add_argument("action", nargs="?", choices=["list", "import"], default="list")
    p.add_argument("--root", help="library root (default <main checkout>/runs/checkpoints/library)")
    p.add_argument("--from-ab", help="import: an ab job's out dir (ab.json, early/, continuation/)")
    p.add_argument("--arm", help="import: the arm that ran main as shipped")
    p.add_argument("--ages", help="import: comma-separated sim minutes")
    p.add_argument("--name", help="import: library name (default the config's stem)")
    p.add_argument("--generation", help="import: generation name")
    p.add_argument("--tolerance-min", type=int, default=10)
    p.add_argument("--no-current", action="store_true", help="import: do not point current at it")
    p = sub.add_parser("history", help="lab history [--source live|replay|all] [--kind K]: executions per kind and "
                       "job-name stem (n, median wall, actual/est_h, overruns); --idle [--hours N]: idle "
                       "thread-hours per host; --waits [--hours N]: wait thread-hours per host and class; --learned [--job ID]: learned eta and bound per key and host")
    p.add_argument("--source", choices=["live", "replay", "all"], default="all")
    p.add_argument("--kind")
    p.add_argument("--idle", action="store_true")
    p.add_argument("--waits", action="store_true", help="wait thread-hours per host and wait class (host full, "
                   "group room, behind reservation, ...) over --hours")
    p.add_argument("--hours", type=float, default=168)
    p.add_argument("--learned", action="store_true", help="per key and host: n live/replay, eta, bound (or why "
                   "none), learned host speed (labkit/learn.py)")
    p.add_argument("--job", help="--learned: the estimates for this job's tasks on each host")
    p.add_argument("--limit", type=int, default=40, help="--learned: keys shown")
    p = sub.add_parser("history-import", help="one-off: replay events.jsonl into the execution history "
                       "(source=replay; only what ended before live recording began)")
    p.set_defaults(command="history_import")
    p.add_argument("--events", help="events file (default: the state dir's events.jsonl)")
    p.add_argument("--replace", action="store_true", help="drop earlier replay rows first")
    p = sub.add_parser("install", help="write ~/.config/systemd/user/labd.service and start it")
    p.add_argument("--no-start", action="store_true")
    p.add_argument("--print", action="store_true")
    p = sub.add_parser("install-cli", help="install the lab command without changing the daemon")
    p.set_defaults(command="install_cli")
    p.add_argument("--bin-dir", default="~/.local/bin", help="command directory (default ~/.local/bin)")
    p = sub.add_parser("daemon", help="run labd in the foreground")
    p.add_argument("--tick", type=float)
    args = parser.parse_args(argv)
    args.command = args.command or "top"
    paths = Paths.from_env(args.state, args.cache, args.runs, args.hosts)
    handler = globals()[f"cmd_{args.command}"]
    try:
        return handler(args, paths) or 0
    except (SpecError, ValueError, OSError, subprocess.CalledProcessError) as error:
        print(f"lab: {error}", file=sys.stderr)
        return 1
