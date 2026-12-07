"""Independent LAB-HISTORY requirements, using fake time/launchers and disposable SQLite.

Expected outcomes and arithmetic come from the brief, not test_history.py. No
processes, probes, GPU work, network transfers, or live labd state are needed.
"""

import json
from pathlib import Path
import sqlite3
import subprocess
import sys
import tempfile
from types import SimpleNamespace as NS
from unittest.mock import Mock

import pytest

REPO = Path(__file__).resolve().parents[3]
sys.path.insert(0, str(REPO / "scripts/lab"))

from labkit import cli, history
from labkit.core import Kind, Task
from labkit.daemon import Daemon
from labkit.hosts import Inventory
from labkit.preempt import Victim
from labkit.store import Paths, read_events


# The actual pre-history jobs/tasks schema, not the new SCHEMA with columns removed.
OLD_SCHEMA = """
CREATE TABLE jobs(id TEXT PRIMARY KEY, kind TEXT, name TEXT, state TEXT, spec TEXT,
  kstate TEXT DEFAULT '{}', out TEXT, priority INTEGER DEFAULT 0, submitted REAL, started REAL,
  finished REAL, reason TEXT, parent TEXT, last_progress REAL DEFAULT 0, summary TEXT);
CREATE TABLE tasks(job TEXT, name TEXT, seq INTEGER, state TEXT, spec TEXT, host TEXT,
  grp INTEGER, unit TEXT, launcher TEXT, started REAL, finished REAL, rc INTEGER, reason TEXT,
  attempts INTEGER DEFAULT 0, live TEXT DEFAULT '{}', PRIMARY KEY(job, name));
CREATE TABLE kv(key TEXT PRIMARY KEY, value TEXT);
"""


class Launcher:
    name = "systemd"

    def __init__(self):
        self.error = None
        self.states = {}
        self.stopped = []

    def start(self, unit, *args, **kwargs):
        if self.error:
            raise self.error
        self.states[unit] = (None, True)

    def poll(self, entries):
        return {unit: self.states.get(unit, (None, True)) for unit, _ in entries}

    def stop(self, unit, lab_dir):
        self.stopped.append(unit)
        self.states[unit] = (None, False)

    def freeze(self, entries):
        return {unit: True for unit, _ in entries}

    thaw = freeze

    def kill(self, entries, grace):
        for unit, lab_dir in entries:
            self.stop(unit, lab_dir)


class Harness:
    def __init__(self, root, legacy=False, daemon_type=Daemon):
        root.mkdir()
        self.root, self.now, self.daemon_type = root, 10_000.0, daemon_type
        self.paths = Paths(root / "state", root / "cache", root / "runs", root / "hosts.toml")
        self.paths.ensure()
        self.launcher = Launcher()
        self.d = None
        if legacy:
            with sqlite3.connect(self.paths.db) as db:
                db.executescript(OLD_SCHEMA)
                db.execute("INSERT INTO kv VALUES('sentinel', '42')")
                db.execute("INSERT INTO jobs(id,kind,name,state,spec,out,submitted) VALUES(?,?,?,?,?,?,?)",
                           ("old", "independent", "old job", "running", "{}", str(root / "runs/old"), 100))
                db.execute("INSERT INTO tasks(job,name,seq,state,spec,host,grp,unit,launcher,started,attempts) "
                           "VALUES(?,?,?,?,?,?,?,?,?,?,?)",
                           ("old", "run", 0, "running", json.dumps(Task("run", ["fake"]).to_dict()),
                            "home", -1, "old-unit", "systemd", 200, 1))
                assert "exec_id" not in {r[1] for r in db.execute("PRAGMA table_info(tasks)")}
        self.restart(boot=False)

    def close(self):
        if self.d is not None:
            self.d.gpu.close()
            self.d.pool.shutdown(wait=False, cancel_futures=True)
            self.d.xfer.shutdown(wait=False, cancel_futures=True)
            self.d.store.db.close()
            self.d = None

    def restart(self, boot=True):
        self.close()
        inventory = Inventory(dict(
            lab=dict(progress_s=0, quick_timeout_min=1, gpu_lane_max_threads=2),
            hosts=dict(
                home=dict(cpus=8, groups=[list(range(8))], max_cpu_fraction=1, reserve_cpus=0,
                          max_mem_gb=32, launcher="systemd", gpu_lanes=["5090"]),
                far=dict(kind="ssh", address="never-contact.invalid", root=str(self.root / "far"),
                         cpus=8, groups=[list(range(8))], max_cpu_fraction=1, reserve_cpus=0,
                         max_mem_gb=32, launcher="systemd", gpu_lanes=[]))))
        kind = Kind()
        kind.progress = Mock(return_value=None)
        self.d = self.daemon_type(self.paths, inventory, kinds={"independent": kind},
                                  clock=lambda: self.now, log=lambda _: None)
        self.d.host("far").up = True
        self.d.launchers = {name: self.launcher for name in ("home", "far")}
        self.d.local_load = Mock()
        self.d.probe_hosts = Mock()
        self.d.ec2.reconcile = Mock()
        self.d.fetch_task = Mock()
        self.d.fetch_async = Mock()
        self.d.fetch_result = Mock(return_value=(True, None))
        self.d.cleanup_task = Mock()
        # A fixture must fail immediately if a code path tries to start background work.
        self.d.pool.submit = self.d.xfer.submit = Mock(side_effect=AssertionError("unexpected worker"))
        if boot:
            self.d.start()

    def add(self, job="job", name="run", job_spec=None, job_priority=0, **fields):
        self.d.store.x("INSERT OR IGNORE INTO jobs(id,kind,name,state,spec,out,submitted,priority) "
                       "VALUES(?, 'independent', ?, 'running', ?, ?, ?, ?)", job, job,
                       json.dumps(job_spec or {}), str(self.paths.runs / job),
                       self.now + len(self.d.store.q("SELECT id FROM jobs")), job_priority)
        task = Task(name=name, argv=fields.pop("argv", ["fake"]), **fields)
        self.d.store.x("INSERT INTO tasks(job,name,seq,state,spec) VALUES(?,?,0,'pending',?)",
                       job, name, json.dumps(task.to_dict()))
        return task

    def row(self, job="job", name="run"):
        return self.d.store.one("SELECT * FROM tasks WHERE job=? AND name=?", job, name)

    def start(self, job="job", name="run", host="home", group=-1, ok=True):
        row = self.row(job, name)
        task = Task.from_dict(json.loads(row["spec"]))
        result = self.d.start_unit(row["attempts"], job, task, self.d.host(host), group,
                                   {"cwd": str(self.root)},
                                   {"lab": str(self.root / "launch" / job / name), "taskwrap": "unused"})
        assert result is ok
        return self.row(job, name)

    def end(self, job="job", name="run", code=0):
        self.d.task_ended(self.row(job, name), {"rc": code, "ended": self.now})

    def rows(self, job=None):
        return [dict(row) for row in self.d.store.q(
            "SELECT * FROM executions" + (" WHERE job=?" if job else "") + " ORDER BY id",
            *((job,) if job else ()))]

    def wait(self, reason, job="job", job_state="running", dependency=False):
        self.d.store.update("tasks", dict(job=job, name="run"), reason=reason)
        self.d.store.update("jobs", dict(id=job), state=job_state)
        self.d.history.dep_wait = {(job, "run")} if dependency else set()
        self.d.history.waits(self.now)


@pytest.fixture
def make_lab(monkeypatch):
    monkeypatch.setenv("LABD_TEST_SQLITE_SYNC", "OFF")
    monkeypatch.setattr("labkit.daemon.mem_available_gb", lambda: 100)
    labs = []
    with tempfile.TemporaryDirectory(prefix=".history-independent-", dir=REPO) as directory:
        def make(**kwargs):
            lab = Harness(Path(directory) / str(len(labs)), **kwargs)
            labs.append(lab)
            return lab
        try:
            yield make
        finally:
            for lab in labs:
                lab.close()


@pytest.fixture
def lab(make_lab):
    return make_lab()


STOP = dict(when="minute >= 1", after_minute=0, scope="all", action="finish", reason="fixture stop")


def fire_rule(lab):
    out = lab.paths.runs / "job/run"
    out.mkdir(parents=True, exist_ok=True)
    (out / "census.csv").write_text("minute\n2\n")
    assert lab.d.check_stops(lab.d.job("job"))


@pytest.mark.parametrize("path,outcome,state", [
    ("done", "done", "done"), ("nonzero", "failed", "failed"),
    ("missing-marker", "failed", "failed"), ("abort", "cancelled", "cancelled"),
    ("stop-rule", "stopped-early", "cancelled"), ("quick", "limit", "failed"),
    ("timing", "limit", "failed"), ("spot", "spot-loss", "pending"),
    ("tail", "tail-move", "pending"), ("lost", "lost", "lost"),
    ("fetch-failure", "lost", "pending"), ("launch-failure", "failed", "failed"),
    ("startup-dead", "lost", "lost"), ("gpu-fault", "failed", "failed"),
    ("uncertain-abort", "cancelled", "cancelled"), ("uncertain-absent", "lost", "pending"),
])
def test_exit_paths(lab, path, outcome, state):
    """R1/R6: exercise actual transitions, before a sweep could hide a missing close."""
    fields = {}
    if path == "missing-marker":
        fields["done_marker"] = "DONE"
    if path in ("quick", "timing"):
        fields.update(timeout_h=1 / 60, quick=path == "quick")
        if path == "timing":
            fields["meta"] = {"timing_for": "build"}
    if path == "gpu-fault":
        fields["gpu"] = True
    if path == "fetch-failure":
        fields["retries"] = 1
    task = lab.add(job_spec={"stop": [STOP]} if path == "stop-rule" else {}, **fields)
    remote = path in ("spot", "tail", "fetch-failure", "uncertain-abort", "uncertain-absent")
    uncertain = path.startswith("uncertain-")
    if uncertain:
        lab.launcher.error = subprocess.CalledProcessError(255, "fake ssh")
    elif path == "launch-failure":
        lab.launcher.error = RuntimeError("fixture launch failed")
    lab.start(host="far" if remote else "home", ok=not (uncertain or path == "launch-failure"))
    lab.now += 90
    if path in ("done", "nonzero", "missing-marker"):
        lab.end(code=7 if path == "nonzero" else 0)
    elif path in ("abort", "uncertain-abort"):
        if uncertain:
            assert lab.row()["state"] == "pending"
            assert lab.row()["reason"].startswith("start uncertain:")
        lab.d.abort("job", "fixture abort")
        assert lab.launcher.stopped
    elif path == "stop-rule":
        fire_rule(lab)
    elif path in ("quick", "timing"):
        lab.d.quick_timeouts()
    elif path in ("spot", "tail", "lost", "fetch-failure"):
        if path == "fetch-failure":
            lab.d.fetch_task.side_effect = OSError("fixture fetch failed")
        lab.d.task_lost(lab.row(), "spot loss" if path == "spot" else "EC2 tail move" if path == "tail"
                        else "process gone", blameless=path == "spot", replacement=task if path == "tail" else None)
    elif path == "startup-dead":
        lab.launcher.states[lab.row()["unit"]] = (None, False)
        lab.restart()
    elif path == "gpu-fault":
        lab.d.gpu.stop_gpu_tasks("home", dict(source="fixture", line="Xid"))
    elif path == "uncertain-absent":
        lab.d.reconcile_start(lab.row(), None, False)
    rows = lab.rows()
    assert len(rows) == 1
    row = rows[0]
    assert (row["outcome"], row["state"], row["source"]) == (outcome, state, "live")
    assert lab.row()["state"] == state
    assert row["cpu_s"] is None  # An rc without CPU data must not turn wall time into CPU time.
    assert row["world_size"] is None
    assert row["ended"] == (lab.now if path in ("done", "nonzero", "missing-marker") else None)
    if path == "fetch-failure":
        assert "fetch failed" in row["reason"]
    lab.d.history.sweep()
    assert lab.rows() == rows


def test_first_close_survives_late_end_and_sweep(lab):
    """R3: the first outcome and all its facts survive a conflicting late completion."""
    lab.add(job_spec={"stop": [STOP]})
    stale = lab.start()
    lab.now += 10
    fire_rule(lab)
    first = lab.rows()
    assert len(first) == 1 and first[0]["outcome"] == "stopped-early"
    lab.now += 20
    lab.d.task_ended(stale, {"rc": 0, "ended": lab.now, "cpu_s": 5})
    lab.d.history.sweep()
    after = lab.rows()
    assert len(after) == 1
    assert after == first
    assert len([e for e in read_events(lab.paths.events)[0] if e["event"] == "post-mortem"]) == 1


@pytest.mark.parametrize("loss", ["spot", "tail", "fetch"])
def test_requeue_ids_and_waits(lab, loss):
    """R2/R5: recycled attempt counts cannot recycle executions or their wait totals."""
    task = lab.add(retries=1)
    lab.wait("waiting for 8 threads on home (reserved)")
    lab.now += 15
    first_start = lab.start(host="far")
    lab.now += 40
    if loss == "fetch":
        lab.d.fetch_task.side_effect = OSError("fixture fetch failed")
    lab.d.task_lost(lab.row(), "spot loss" if loss == "spot" else "EC2 tail move" if loss == "tail" else "gone",
                    blameless=loss == "spot", replacement=task if loss == "tail" else None)
    first = lab.rows()[0]
    assert json.loads(first["wait"]) == {"reserved": 15}
    lab.wait("waiting for the GPU on home")
    lab.now += 7
    second_start = lab.start()
    assert second_start["exec_id"] > first_start["exec_id"]
    assert second_start["attempts"] == (2 if loss == "fetch" else 1)
    lab.now += 10
    lab.end()
    rows = lab.rows()
    assert len(rows) == 2 and rows[0] == first
    assert [r["outcome"] for r in rows] == [dict(spot="spot-loss", tail="tail-move", fetch="lost")[loss], "done"]
    assert json.loads(rows[1]["wait"]) == {"gpu": 7}
    assert rows[1]["eligible_at"] == second_start["started"] - 7


def test_wait_partitions_survive_restart(lab):
    """R5: twelve disjoint 10-second intervals remain 120 seconds across a fresh daemon."""
    lab.add()
    # LAB-SCHED: time held by the task's own dependencies comes first and is not waiting: it is
    # in no class, and the wait (eligible_at) starts when they are done.
    lab.wait(None, dependency=True)
    lab.now += 10
    intervals = [
        ("reserved", "waiting for 8 threads on home (reserved)", "running", False),
        ("outside load", "waiting for outside load to drop on home", "running", False),
        ("build slot", "waiting for a build slot (1/1)", "running", False),
        ("gpu", "waiting for the GPU on home", "running", False),
        ("upload slot", "waiting for the upload slot on far", "running", False),
        ("memory", "waiting for 40 GB live memory on home", "running", False),
        ("paused", "paused (lab resume job)", "running", False),
        ("phase", "GPU phase: waiting for admission on home", "running", False),
        ("input", None, "inputs", False),
        ("preempt", "preempt: waiting for victims", "running", False),
        ("host barred", "far is down", "running", False),
        ("other", "unclassified fixture reason", "running", False),
    ]
    for index, (_, reason, state, dep) in enumerate(intervals):
        lab.wait(reason, job_state=state, dependency=dep)
        if index == 6:
            assert sum(json.loads(lab.row()["wait"])["s"].values()) == 60
            lab.restart()
        lab.now += 10
    lab.start()
    row = lab.rows()[0]
    waits = json.loads(row["wait"])
    assert waits == {name: 10 for name, _, _, _ in intervals}
    assert sum(waits.values()) == row["started"] - row["eligible_at"] == 120


@pytest.mark.parametrize("finish_frozen", [False, True])
def test_overlapping_pause_and_freeze(lab, finish_frozen):
    """R4: freeze [10,70], nested pause [20,30], separate pause [80,90] -> active 30/100."""
    task = lab.add()
    lab.start()
    lab.add("urgent")
    lab.start("urgent")
    origin = lab.now
    lab.now = origin + 10
    victim = Victim(lab.row(), task, 0, None)
    assert lab.d.preempt.freeze(lab.d.host("home"), [victim], ("urgent", "run"), "fixture")
    lab.now = origin + 20
    lab.d.pause_control("pause", "job/run")
    lab.now = origin + 30
    if finish_frozen:
        lab.d.abort("job", "stopped within overlap")
        expected_active, expected_pause = 10, 10
    else:
        lab.d.pause_control("resume", "job/run")
        lab.now = origin + 70
        lab.d.preempt.thaw(lab.d.host("home"), [(lab.row(), "fixture finished")])
        lab.now = origin + 80
        lab.d.pause_control("pause", "job/run")
        lab.now = origin + 90
        lab.d.pause_control("resume", "job/run")
        lab.now = origin + 100
        lab.end()
        expected_active, expected_pause = 30, 20
    row = lab.rows("job")[0]
    assert history.wall_s(row) == expected_active
    assert row["paused_s"] == expected_pause
    # Idle accounting uses spans, whereas wall_s uses totals: check both representations.
    idle = history.idle_hours([row], {"home": 1}, origin, lab.now)["home"]
    assert idle["charged_h"] * 3600 == pytest.approx(expected_active)


@pytest.mark.parametrize("alive", [True, False])
def test_old_database_adopts_running_tasks(make_lab, alive):
    """R7/R1: real old-format SQLite preserves existing rows and adopts before startup polling."""
    lab = make_lab(legacy=True)
    assert {"exec_id", "wait"} <= {r["name"] for r in lab.d.store.q("PRAGMA table_info(tasks)")}
    assert lab.d.store.kv_get("sentinel") == 42
    before = dict(lab.row("old"))
    lab.launcher.states["old-unit"] = (None, alive)
    lab.d.start()
    adopted = lab.rows()
    assert len(adopted) == 1 and adopted[0]["opened"] == "adopted"
    assert adopted[0]["started"] == 200
    assert lab.row("old")["spec"] == before["spec"]
    if alive:
        assert adopted[0]["outcome"] is None
        lab.now += 5
        lab.end("old")
    row = lab.rows()[0]
    assert row["outcome"] == ("done" if alive else "lost")
    assert row["ended"] == (lab.now if alive else None)
    assert row["wait"] is None and row["cpu_s"] is None
    lab.restart()
    assert lab.rows() == [row]


def test_import_is_explicit_isolated_and_idempotent(lab, capsys):
    """R8: old completions replay once; crossing-boundary/live rows never get relabelled or replaced."""
    lab.add("old")
    lab.d.store.update("tasks", dict(job="old", name="run"), state="done")
    lab.d.store.update("jobs", dict(id="old"), state="done")
    lab.add("live")
    lab.start("live")
    lab.d.store.kv_set("history_live_since", lab.now)
    records = []
    for start, end, event in [(100, 120, "task-done"), (140, 160, "requeued"), (170, 190, "task-done")]:
        records.extend([dict(t=start, event="started", job="old", task="run", host="home"),
                        dict(t=end, event=event, job="old", task="run", reason="spot loss", rc=0)])
    records.extend([dict(t=lab.now - 10, event="started", job="live", task="run", host="home"),
                    dict(t=lab.now + 10, event="task-done", job="live", task="run", rc=0)])
    lab.paths.events.write_text("".join(json.dumps(r) + "\n" for r in records))
    live = lab.rows()
    lab.restart()
    cli.cmd_history(NS(source="all", kind=None, idle=False), lab.paths)
    assert lab.rows() == live  # Neither startup nor reading history may trigger import.
    args = NS(events=str(lab.paths.events), replace=False)
    cli.cmd_history_import(args, lab.paths)
    imported = lab.rows()
    replay = [r for r in imported if r["source"] == "replay"]
    assert len(replay) == 3
    assert [r["outcome"] for r in replay] == ["done", "spot-loss", "done"]
    assert [r for r in imported if r["source"] == "live"] == live
    assert all(r["job"] == "old" and r["wait"] is None and r["cpu_s"] is None for r in replay)
    try:
        cli.cmd_history_import(args, lab.paths)
    except ValueError as error:
        assert "--replace" in str(error)  # A refusal or an idempotent no-op is acceptable.
    again = lab.rows()
    assert len([r for r in again if r["source"] == "replay"]) == 3
    assert again == imported
    with lab.paths.events.open("a") as stream:
        for t, event in [(210, "started"), (220, "task-done")]:
            stream.write(json.dumps(dict(t=t, event=event, job="old", task="run", host="home", rc=0)) + "\n")
    args.replace = True
    cli.cmd_history_import(args, lab.paths)
    replaced = lab.rows()
    assert len([r for r in replaced if r["source"] == "replay"]) == 4
    assert [r for r in replaced if r["source"] == "live"] == live


def test_idle_report_clips_and_charges_builds_and_tests(lab, monkeypatch, capsys):
    """R9: review finding 7 includes nonquick build/cargo-test allocations, even above the pool."""
    hour = 3600
    def row(kind, threads, start, end, **extra):
        return dict(host="home", kind=kind, job=kind, task="run", source="live", quick=0,
                    threads=threads, instances=1, started=start * hour, ended=end * hour,
                    outcome="done", recorded=end * hour, spans="[]", released="[]", **extra)
    sim = row("sim", 4, 1, 5)
    sim.update(instances=2, spans=json.dumps([["freeze", 3 * hour, 4 * hour],
                                            ["pause", 3.25 * hour, 3.75 * hour]]),
               released=json.dumps([[0, 4.5 * hour]]))
    quick = row("quick", 20, 0, 8)
    quick["quick"] = 1
    rows = [sim, row("build", 3, 2.5, 4.5), row("cargo-test", 2, 4, 6), quick,
            row("outside-window", 4, 0, 1)]
    # [2,2.5):4; [2.5,3):7->4; [3,4):3; [4,4.5):9->4; [4.5,5):4; [5,6):2.
    # Clipped = 2+2+3+2+2+2=13, raw=17, capacity=4*4=16, idle=3 thread-hours.
    result = history.idle_hours(rows, {"home": 4}, 2 * hour, 6 * hour)["home"]
    assert (result["capacity_h"], result["charged_h"], result["raw_h"], result["idle_h"]) == (16, 13, 17, 3)
    for item in rows:
        columns = ",".join(item)
        lab.d.store.x(f"INSERT INTO executions({columns}) VALUES({','.join('?' for _ in item)})", *item.values())
    lab.paths.hosts.write_text("[hosts.home]\ncpus=4\nmax_cpu_fraction=1.0\nreserve_cpus=0\ngroups=[[0,1,2,3]]\n")
    monkeypatch.setattr(cli.time, "time", lambda: 6 * hour)
    cli.cmd_history(NS(source="live", kind=None, idle=True, hours=4), lab.paths)
    line = next(line for line in capsys.readouterr().out.splitlines() if line.startswith("home "))
    assert line.split()[1:6] == ["4", "16.0", "13.0", "17.0", "3.0"]


def scheduler_trace(lab):
    """A full-host reservation, legal short backfill, blocked long backfill, remote work and GPU work.
    The stuck alarm is off: its widening (LAB-SCHED) would drop `long`'s pin once `far` has room."""
    lab.d.inv.lab["stuck_after_min"] = []
    lab.add("blocker", threads=6, est_h=1, hosts=["home"])
    lab.start("blocker")
    lab.add("reserve", threads=7, est_h=2, hosts=["home"], job_priority=10)
    lab.add("long", threads=2, est_h=2, hosts=["home"])
    lab.add("flex", threads=3, est_h=2)
    lab.add("short", threads=1, est_h=0.25, hosts=["home"])
    lab.add("gpu", threads=1, est_h=2, gpu=True)
    trace = []
    def launch(row, task, host, group):
        lab.start(row["job"], task.name, host.name, group)
        trace.append((row["job"], host.name, group))
        return True
    lab.d.launch = launch
    lab.d.schedule()
    assert "reserved" in lab.row("reserve")["reason"]
    assert lab.row("long")["state"] == "pending"
    origin = lab.now
    for offset, finished in [(900, ["short"]), (3600, ["blocker"]),
                             (7200, ["gpu", "flex"]), (10800, ["reserve"])]:
        lab.now = origin + offset
        for job in finished:
            assert lab.row(job)["state"] == "running", (job, trace)
            lab.end(job)
        lab.d.schedule()
    return trace


def test_schedule_matches_main(lab):
    """R10: trace verified against main 369ef388's labkit in an isolated temporary package."""
    assert scheduler_trace(lab) == [("flex", "far", -1), ("short", "home", -1), ("gpu", "home", -1),
                                    ("reserve", "home", -1), ("long", "home", -1)]
