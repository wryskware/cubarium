"""Execution history (labkit/history.py): one row per execution on every path out of running,
wait seconds across a restart, and the event-log replay. Fake clock, fake launcher, isolated
sqlite state; never the live daemon. Times and sizes are this file's own."""

import json
from pathlib import Path
import tempfile
import unittest
from unittest.mock import Mock, patch

from labkit.core import Kind, Task, load_kinds, register
from labkit.daemon import Daemon
from labkit.history import idle_hours, import_events
from labkit.hosts import Inventory
from labkit.preempt import Victim
from labkit.store import Paths, Store

REPO = Path(__file__).resolve().parents[3]


@register
class HistoryKind(Kind):
    """Never aborts its job when a task ends, so each path is seen alone."""
    name = "test-history"

    def progress(self, job, task, ctx):
        return None


class FakeLauncher:
    name = "setsid"

    def __init__(self):
        self.started = []

    def start(self, unit, *args, **kwargs):
        self.started.append(unit)

    def stop(self, unit, lab_dir):
        pass

    def freeze(self, entries):
        return {unit: True for unit, _ in entries}

    def thaw(self, entries):
        return {unit: True for unit, _ in entries}

    def poll(self, entries):
        return {unit: (None, True) for unit, _ in entries}


class HistoryCase(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(prefix=".history-test-", dir=REPO)
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)
        self.paths = Paths(self.root / "state", self.root / "cache", self.root / "runs", self.root / "hosts.toml")
        self.now = [10_000.0]
        memory = patch("labkit.daemon.mem_available_gb", return_value=100)
        memory.start()
        self.addCleanup(memory.stop)
        self.d = self.make_daemon()

    def make_daemon(self):
        inventory = Inventory(dict(
            lab=dict(progress_s=0, quick_timeout_min=10),
            hosts=dict(home=dict(cpus=8, groups=[list(range(8))], max_cpu_fraction=1, reserve_cpus=0,
                                 max_mem_gb=16, launcher="setsid", external_load=False),
                       far=dict(kind="ssh", address="far.invalid", root=str(self.root / "far"), cpus=8,
                                groups=[list(range(8))], max_cpu_fraction=1, reserve_cpus=0, max_mem_gb=16,
                                launcher="setsid", external_load=False))))
        d = Daemon(self.paths, inventory, kinds=load_kinds(), clock=lambda: self.now[0], log=lambda m: None)
        self.addCleanup(d.store.db.close)
        self.addCleanup(d.pool.shutdown)
        d.local_load = lambda: None
        d.host("far").up = True
        self.launcher = FakeLauncher()
        d.launchers["home"] = d.launchers["far"] = self.launcher
        d.fetch_task = Mock()
        d.cleanup_task = Mock()
        d.prepare = lambda job, view, task, host, group, transport: (
            dict(cwd=str(self.root)), dict(lab=str(self.root / "lab" / task.name), taskwrap="taskwrap.py"), [])
        return d

    def job(self, job_id="j1", name="glow-r2", spec=None):
        spec = dict(kind="test-history", **(spec or {}))
        self.d.store.x("INSERT INTO jobs(id, kind, name, state, spec, out, submitted, priority, kstate) "
                       "VALUES(?, 'test-history', ?, 'running', ?, ?, ?, 0, '{}')", job_id, name,
                       json.dumps(spec), str(self.paths.runs / job_id), self.now[0])
        return job_id

    def task(self, job_id, name="run", **fields):
        fields.setdefault("argv", ["prog", "hours=2", "config=missing.toml"])
        task = Task(name=name, **fields)
        self.d.store.x("INSERT INTO tasks(job, name, seq, state, spec) VALUES(?, ?, 0, 'pending', ?)",
                       job_id, name, json.dumps(task.to_dict()))
        return task

    def row(self, job_id, name="run"):
        return self.d.store.one("SELECT * FROM tasks WHERE job=? AND name=?", job_id, name)

    def start(self, job_id, name="run", host="home"):
        row = self.row(job_id, name)
        task = Task.from_dict(json.loads(row["spec"]))
        self.assertTrue(self.d.start_unit(row["attempts"], job_id, task, self.d.host(host), 0,
                                          dict(cwd=str(self.root)), dict(lab=str(self.root / "lab"), taskwrap="t")))
        return self.row(job_id, name)

    def executions(self, job_id, name="run"):
        return [dict(r) for r in self.d.store.q("SELECT * FROM executions WHERE job=? AND task=? ORDER BY id",
                                                 job_id, name)]

    def one(self, job_id, name="run"):
        rows = self.executions(job_id, name)
        self.assertEqual(len(rows), 1, rows)
        return rows[0]


class TerminalPathTests(HistoryCase):
    def test_done_records_rc_json_facts_once(self):
        job = self.job()
        self.task(job, threads=3, est_h=1.0)
        row = self.start(job)
        self.now[0] += 600
        self.d.task_ended(row, dict(rc=0, ended=self.now[0] - 5, mem_peak_gb=1.5, cpu_s=1700.0))
        self.d.history.sweep()
        self.assertIsNone(self.d.history.close(job, "run", "failed"))   # a second close changes nothing
        execution = self.one(job)
        self.assertEqual((execution["outcome"], execution["rc"], execution["state"]), ("done", 0, "done"))
        self.assertEqual((execution["started"], execution["ended"]), (10_000.0, 10_595.0))
        self.assertEqual((execution["mem_peak_gb"], execution["cpu_s"], execution["threads"]), (1.5, 1700.0, 3))
        self.assertEqual((execution["source"], execution["job_name"], execution["config"]), ("live", "glow-r2", "missing.toml"))
        self.assertIsNone(execution["config_sha"])   # unreadable config: unknown, not guessed
        self.assertEqual(json.loads(execution["args"]), {"hours": 2.0})

    def test_failed_and_cancelled(self):
        failed, cancelled = self.job("jf"), self.job("jc")
        self.task(failed)
        self.task(cancelled)
        self.d.task_ended(self.start(failed), dict(rc=3, ended=self.now[0]))
        self.start(cancelled)
        self.d.cancel(cancelled)
        self.assertEqual((self.one(failed)["outcome"], self.one(failed)["rc"]), ("failed", 3))
        self.assertEqual(self.one(cancelled)["outcome"], "cancelled")

    def test_quick_limit(self):
        job = self.job()
        self.task(job, quick=True, timeout_h=0.5)
        self.start(job)
        self.now[0] += 0.5 * 3600 + 1
        self.d.quick_timeouts()
        self.assertEqual(self.one(job)["outcome"], "limit")

    def test_stop_rule_records_stopped_early(self):
        job = self.job()
        self.task(job)
        self.start(job)
        self.d.fire_stop(self.d.job(job), dict(rule=0, action="abort", reason="enough"))
        execution = self.one(job)
        self.assertEqual((execution["outcome"], execution["state"]), ("stopped-early", "cancelled"))

    def test_spot_loss_then_tail_move_two_rows_distinct_ids(self):
        job = self.job()
        task = self.task(job, retries=0, hosts=["far"], resume_argv=["prog", "resume"])
        self.d.task_lost(self.start(job, host="far"), "spot loss", blameless=True)
        self.assertEqual(self.row(job)["state"], "pending")
        second = self.start(job, host="far")
        self.d.task_lost(second, "EC2 tail move", replacement=task)
        rows = self.executions(job)
        self.assertEqual([r["outcome"] for r in rows], ["spot-loss", "tail-move"])
        self.assertLess(rows[0]["id"], rows[1]["id"])
        self.assertEqual(rows[0]["attempt"], rows[1]["attempt"])   # the attempt was given back: not unique

    def test_failed_fetch_that_requeues(self):
        job = self.job()
        self.task(job, retries=1)
        row = self.start(job, host="far")
        self.d.fetch_task = Mock(side_effect=RuntimeError("rsync died"))
        self.d.task_lost(row, "unit/process gone without rc.json")
        execution = self.one(job)
        self.assertEqual(self.row(job)["state"], "pending")
        self.assertEqual(execution["outcome"], "lost")
        self.assertIn("fetch failed: rsync died", execution["reason"])

    def test_frozen_then_thawed_with_a_pause_inside_counts_each_second_once(self):
        job = self.job()
        self.task(job)
        row = self.start(job)
        host = self.d.host("home")
        self.now[0] += 100
        self.d.preempt.freeze(host, [Victim(row, Task.from_dict(json.loads(row["spec"])), 0, None)],
                              ("other", "run"), "preempted")
        self.now[0] += 10
        self.d.preempt.pause(self.row(job), by="external")   # paused inside the freeze
        self.now[0] += 20
        self.d.preempt.thaw(host, [(self.row(job), "capacity returned")])
        self.now[0] += 70
        self.d.task_ended(self.row(job), dict(rc=0, ended=self.now[0]))
        execution = self.one(job)
        self.assertEqual((execution["frozen_s"], execution["paused_s"]), (10.0, 20.0))
        self.assertEqual(json.loads(execution["spans"]), [["freeze", 10_100.0, 10_130.0], ["pause", 10_110.0, 10_130.0]])

    def test_cancelled_while_paused_closes_its_open_pause(self):
        job = self.job()
        self.task(job)
        self.start(job)
        self.now[0] += 50
        self.d.preempt.pause(self.row(job))
        self.now[0] += 40
        self.d.cancel(job)
        execution = self.one(job)
        self.assertEqual((execution["outcome"], execution["paused_s"], execution["frozen_s"]), ("cancelled", 40.0, 0.0))
        self.assertEqual(json.loads(execution["spans"]), [["pause", 10_050.0, 10_090.0]])

    def test_a_path_that_does_not_close_is_swept(self):
        job = self.job()
        self.task(job)
        self.start(job)
        self.d.store.update("tasks", dict(job=job, name="run"), state="failed", reason="some new path")
        self.d.history.sweep()   # Daemon.step runs this after every pass
        self.assertEqual((self.one(job)["outcome"], self.one(job)["reason"]), ("failed", "some new path"))

    def test_running_task_without_an_execution_is_adopted_at_start(self):
        job = self.job()
        self.task(job)
        self.d.store.update("tasks", dict(job=job, name="run"), state="running", host="home", unit="u",
                            launcher="setsid", started=self.now[0] - 50, attempts=1)
        self.d.history.adopt_running()
        self.d.task_ended(self.row(job), dict(rc=0, ended=self.now[0]))
        execution = self.one(job)
        self.assertEqual((execution["opened"], execution["outcome"], execution["started"]), ("adopted", "done", 9_950.0))
        self.assertIsNone(execution["wait"])


class WaitTests(HistoryCase):
    def test_wait_seconds_add_up_across_a_restart(self):
        job = self.job(spec=dict(paused=True))
        self.task(job, threads=2, hosts=["home"])
        for t in (10_000, 10_070, 10_100):   # the last pass is not written (30 s after 10_070's)
            self.now[0] = t
            self.d.schedule()
        self.now[0] = 10_120
        self.d = self.make_daemon()   # a restart: only the store survives
        self.d.history.adopt_running()
        self.d.history.mark_preexisting(self.now[0])   # what Daemon.start does for history
        self.d.schedule()
        spec = json.loads(self.d.store.one("SELECT spec FROM jobs WHERE id=?", job)["spec"])
        self.d.store.update("jobs", dict(id=job), spec=json.dumps(dict(spec, paused=False)))
        self.now[0] = 10_130
        self.d.schedule()
        self.assertEqual(self.row(job)["state"], "running")
        execution = self.one(job)
        self.assertEqual(execution["eligible_at"], 10_000.0)
        self.assertEqual(json.loads(execution["wait"]), {"paused": 130.0})
        self.assertEqual(execution["wait_partial"], 0)
        self.assertIsNone(self.row(job)["wait"])   # the next wait starts afresh


class ImportTests(unittest.TestCase):
    def test_replay_of_a_small_event_log(self):
        temp = tempfile.TemporaryDirectory(prefix=".history-import-", dir=REPO)
        self.addCleanup(temp.cleanup)
        root = Path(temp.name)
        paths = Paths(root / "state", root / "cache", root / "runs", root / "hosts.toml")
        store = Store(paths)
        self.addCleanup(store.db.close)
        store.kv_set("history_live_since", 1000.0)
        store.x("INSERT INTO tasks(job, name, seq, state, spec) VALUES('j', 'a', 0, 'done', ?)",
                json.dumps(Task(name="a", argv=["x"], threads=6, est_h=0.1).to_dict()))
        events = [
            dict(event="submitted", job="j", kind="ab", name="glow-r2", t=10),
            dict(event="started", job="j", task="a", host="home", group=1, t=100),
            dict(event="task-frozen", job="j", task="a", t=110),
            dict(event="task-thawed", job="j", task="a", t=130, frozen_s=20),
            dict(event="task-done", job="j", task="a", rc=0, mem_peak_gb=2.0, t=200),
            dict(event="started", job="j", task="b", host="far", t=100),
            dict(event="requeued", job="j", task="b", host="far", reason="spot loss", t=150),
            dict(event="started", job="j", task="b", host="far", t=160),
            dict(event="task-failed", job="j", task="b", rc=3, reason="exit 3", t=170),
            dict(event="started", job="j", task="c", host="home", t=180),
            dict(event="stopped", job="j", rule=0, action="abort", reason="enough", t=300),
            dict(event="aborting", job="j", reason="enough", t=300),
            dict(event="started", job="j", task="d", host="home", t=900),   # still running at 1000: live's
            dict(event="task-done", job="j", task="d", rc=0, t=1100),
        ]
        log = root / "events.jsonl"
        log.write_text("".join(json.dumps(e) + "\n" for e in events))
        self.assertEqual(import_events(store, log), 4)
        rows = [dict(r) for r in store.q("SELECT * FROM executions ORDER BY task, started")]
        got = [(r["task"], r["outcome"], r["started"], r["recorded"], r["source"]) for r in rows]
        self.assertEqual(got, [("a", "done", 100, 200, "replay"), ("b", "spot-loss", 100, 150, "replay"),
                               ("b", "failed", 160, 170, "replay"), ("c", "stopped-early", 180, 300, "replay")])
        a = rows[0]
        self.assertEqual((a["kind"], a["job_name"], a["frozen_s"], a["paused_s"], a["mem_peak_gb"]),
                         ("ab", "glow-r2", 20.0, 0.0, 2.0))
        self.assertEqual((a["threads"], a["spec_source"]), (6, "current"))
        self.assertTrue(all(r["eligible_at"] is None and r["wait"] is None and r["ended"] is None for r in rows))
        self.assertIsNone(rows[1]["threads"])   # no task row: what the events cannot say stays null
        with self.assertRaises(ValueError):
            import_events(store, log)            # one-off unless asked to replace
        self.assertEqual(import_events(store, log, replace=True), 4)


class IdleTests(unittest.TestCase):
    def test_clipped_pool_by_hand(self):
        h = 3600.0
        rows = [dict(host="home", quick=0, threads=6, instances=1, started=0, ended=10 * h, recorded=None,
                     outcome="done", source="live", spans="[]", released="[]"),
                dict(host="home", quick=0, threads=2, instances=2, started=10 * h, ended=20 * h, recorded=None,
                     outcome="done", source="live", spans=json.dumps([["freeze", 12 * h, 14 * h]]),
                     released=json.dumps([[0, 16 * h]])),
                dict(host="home", quick=1, threads=4, instances=1, started=0, ended=20 * h, recorded=None,
                     outcome="done", source="live", spans="[]", released="[]")]
        result = idle_hours(rows, dict(home=4), 0, 20 * h)["home"]
        # 0-10 h: 6 threads clipped to 4 -> 40; 10-12 h: 2 -> 4; 12-14 h frozen; 14-16 h: 2 -> 4;
        # 16-20 h: one of two instances released -> 1 x 4 = 4. Quick work is not charged.
        self.assertAlmostEqual(result["charged_h"], 52.0)
        self.assertAlmostEqual(result["raw_h"], 72.0)
        self.assertAlmostEqual(result["idle_h"], 80.0 - 52.0)


if __name__ == "__main__":
    unittest.main()
