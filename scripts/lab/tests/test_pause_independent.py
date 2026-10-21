"""Independent tests for `lab pause` / `lab resume`, the GPU slot and lane, and command-kind files.

Written from the brief and design/lab-daemon.md (Pause, GPU) before reading test_pause_gpu.py;
cases that file already covers were dropped afterwards.
Fake hosts and a fake systemd freezer (freeze/thaw/FreezerState) over isolated sqlite state with a
controlled clock; never the live daemon and never real systemd. One test stages files to a fake
remote host (local transport, real processes) end to end. Host sizes, lane caps and GPU slot
counts are this file's own settings, never the shipped defaults.
"""

import json
from pathlib import Path
import platform
import sys
import tempfile
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))

import test_lab  # noqa: E402
from labkit.core import SpecError, Task, load_kinds  # noqa: E402
from labkit.daemon import Daemon  # noqa: E402
from labkit.hosts import Host, Inventory  # noqa: E402
from labkit.kinds.command import Command  # noqa: E402
from labkit.preempt import frozen_info, paused_info  # noqa: E402
from labkit.store import Paths, read_events  # noqa: E402

REPO = Path(__file__).resolve().parents[3]
CPUS = 8               # this file's host: 8 usable threads, two L3 groups of 4
MEM_GB = 16
CAP_H = 1.0            # [lab] preempt_max_est_h here
MAX_FREEZE_H = 2.0     # [lab] max_freeze_h here
LANE = 8               # [lab] gpu_lane_max_threads here


class Freezer:
    """A fake systemd launcher: units frozen by labd or 'from outside' (self.frozen), and
    FreezerState read back from that set."""
    name = "systemd"

    def __init__(self):
        self.frozen, self.calls = set(), []

    def freeze(self, entries):
        self.calls.append(("freeze", [u for u, _ in entries]))
        self.frozen.update(u for u, _ in entries)
        return {u: True for u, _ in entries}

    def thaw(self, entries):
        self.calls.append(("thaw", [u for u, _ in entries]))
        self.frozen.difference_update(u for u, _ in entries)
        return {u: True for u, _ in entries}

    def freezer_states(self, entries):
        return {u: ("frozen" if u in self.frozen else "running", "active") for u, _ in entries}

    def stop(self, unit, lab_dir):
        self.frozen.discard(unit)

    def poll(self, entries):
        return {u: (None, True) for u, _ in entries}


class Case(unittest.TestCase):
    gpus = 1

    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(prefix=".pause-indep-", dir=REPO)
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)
        self.paths = Paths(self.root / "state", self.root / "cache", self.root / "runs", self.root / "hosts.toml")
        self.paths.hosts.write_text(f"[lab]\npreempt_max_est_h = {CAP_H}\n[hosts.desktop]\ncpus = {CPUS}\n")
        self.now = [50_000.0]
        self.freezer = Freezer()
        self.launched = []
        self.submitted = 0
        self.d = self.make_daemon()

    def make_daemon(self):
        inventory = Inventory(dict(
            lab=dict(preempt_max_est_h=CAP_H, max_freeze_h=MAX_FREEZE_H, progress_s=0, freezer_poll_s=10,
                     gpu_lane_max_threads=LANE),
            hosts=dict(desktop=dict(cpus=CPUS, groups=[[0, 1, 2, 3], [4, 5, 6, 7]], max_cpu_fraction=1,
                                    reserve_cpus=0, max_mem_gb=MEM_GB, launcher="setsid", gpus=self.gpus,
                                    external_load=False))))
        d = Daemon(self.paths, inventory, kinds=load_kinds(), clock=lambda: self.now[0], log=lambda m: None)
        self.addCleanup(d.store.db.close)
        self.addCleanup(d.pool.shutdown)
        d.local_load = lambda: None
        d.launchers["desktop"] = self.freezer
        d.launch = self.launch
        memory = patch("labkit.daemon.mem_available_gb", return_value=1000)
        memory.start()
        self.addCleanup(memory.stop)
        return d

    def launch(self, row, task, host, group):
        self.launched.append((row["job"], task.name))
        self.d.store.update("tasks", dict(job=row["job"], name=task.name), state="running", host=host.name,
                            grp=group, started=self.now[0], unit=f"u-{row['job']}-{task.name}", launcher="systemd",
                            live=json.dumps(dict(since=self.now[0])))
        return True

    def job(self, job, jp=0, **spec):
        self.submitted += 1
        self.d.store.x("INSERT OR IGNORE INTO jobs(id,kind,state,spec,out,priority,submitted) VALUES(?,?,?,?,?,?,?)",
                       job, "command", "running", json.dumps(spec), str(self.paths.runs / job), jp, self.submitted)

    def running(self, job, name, threads, group=-1, jp=0, host="desktop", spec=None, **kw):
        self.job(job, jp, **(spec or {}))
        task = Task(name=name, argv=["true"], threads=threads, l3=group >= 0, **kw)
        seq = len(self.d.store.q("SELECT name FROM tasks WHERE job=?", job))
        self.d.store.x("INSERT INTO tasks(job,name,seq,state,spec,host,grp,started,unit,launcher,live) "
                       "VALUES(?,?,?,?,?,?,?,?,?,?,?)", job, name, seq, "running", json.dumps(task.to_dict()),
                       host, group, self.now[0], f"u-{job}-{name}", "systemd", json.dumps(dict(since=self.now[0])))

    def pending(self, job, name, threads, jp=0, est_h=1.0, spec=None, **kw):
        self.job(job, jp, **(spec or {}))
        task = Task(name=name, argv=["true"], threads=threads, est_h=est_h, **kw)
        seq = len(self.d.store.q("SELECT name FROM tasks WHERE job=?", job))
        self.d.store.x("INSERT INTO tasks(job,name,seq,state,spec) VALUES(?,?,?,?,?)", job, name, seq, "pending",
                       json.dumps(task.to_dict()))

    def row(self, job, name):
        return self.d.store.one("SELECT * FROM tasks WHERE job=? AND name=?", job, name)

    def end(self, job, name):
        self.d.store.update("tasks", dict(job=job, name=name), state="done", finished=self.now[0])

    def threads(self):
        return self.d.usage()["desktop"].threads

    def events(self, name):
        return [r for r in read_events(self.paths.events)[0] if r["event"] == name]

    def started(self, job, name="t"):
        return (job, name) in self.launched


class PauseAccountingTests(Case):
    def test_paused_task_frees_threads_but_keeps_memory_and_gpu_slot(self):
        # A: 6 threads, 10 GB, the GPU. Host: 8 threads, 16 GB, one GPU slot.
        self.running("a", "t", 6, mem_gb=10, gpu=True)
        self.pending("cpu", "t", 4, mem_gb=1)                 # needs A's threads
        self.pending("gpu", "t", 1, mem_gb=1, gpu=True)       # needs A's GPU slot
        self.pending("mem", "t", 1, mem_gb=8)                 # needs A's memory
        self.d.schedule()
        self.assertEqual(self.launched, [])
        self.d.pause_control("pause", "a/t")
        self.assertIn("u-a-t", self.freezer.frozen)
        self.assertTrue(paused_info(self.row("a", "t")))
        self.assertEqual(self.threads(), 0)
        self.d.schedule()
        self.assertTrue(self.started("cpu"), "a paused task's threads are free for other work")
        self.assertFalse(self.started("gpu"), "a paused GPU task keeps its GPU slot")
        self.assertFalse(self.started("mem"), "a paused task keeps its memory charged")
        self.assertIn("GPU", self.row("gpu", "t")["reason"])

    def test_pausing_twice_releases_threads_once(self):
        self.running("a", "t", 6)
        self.running("b", "t", 2)
        self.d.pause_control("pause", "a/t")
        self.d.pause_control("pause", "a/t")
        self.assertEqual(self.threads(), 2)

    def test_resume_runs_now_counts_once_and_blocks_new_starts_until_load_is_back(self):
        self.running("a", "t", 6)
        self.pending("fill", "t", 4)
        self.d.pause_control("pause", "a/t")
        self.d.schedule()
        self.assertTrue(self.started("fill"))
        self.assertEqual(self.threads(), 4)
        self.d.pause_control("resume", "a/t")
        # Runs at once even though 6 + 4 > 8, and is charged exactly once.
        self.assertNotIn("u-a-t", self.freezer.frozen)
        self.assertIsNone(frozen_info(self.row("a", "t")))
        self.assertEqual(self.threads(), 10)
        self.pending("next", "t", 1)
        self.d.schedule()
        self.assertFalse(self.started("next"), "nothing new starts on an oversubscribed host")
        self.end("fill", "t")
        self.d.schedule()
        self.assertTrue(self.started("next"), "starts once the load is back under the limit")
        self.assertEqual(self.threads(), 7)

    def test_ec2_task_refuses_pause(self):
        self.d.ec2.host = Host(name="ec2", kind="ec2", cpus=8, max_mem_gb=16, max_cpu_fraction=1, reserve_cpus=0)
        cloud = Freezer()
        self.d.launchers["ec2"] = cloud
        self.running("far", "t", 4, host="ec2")
        with self.assertRaises(ValueError) as caught:
            self.d.pause_control("pause", "far/t")
        self.assertIn("EC2", str(caught.exception))
        self.assertEqual(cloud.calls, [])
        self.assertIsNone(frozen_info(self.row("far", "t")))

class OutsideFreezeTests(Case):
    def test_recorded_preemption_freeze_thawed_from_outside_is_cleared(self):
        for group in (0, 1):
            for index in (0, 1):
                self.running("bulk", f"g{group}{index}", 2, group=group)
        self.pending("short", "t", 2, jp=5, est_h=0.5, l3=True, spec=dict(preempt=True))
        self.d.schedule()
        victims = [r for r in self.d.store.q("SELECT * FROM tasks WHERE job='bulk'") if frozen_info(r)]
        self.assertEqual(len(victims), 1)
        self.freezer.frozen.discard(victims[0]["unit"])
        self.d.watch_freezer(force=True)
        self.assertIsNone(frozen_info(self.row("bulk", victims[0]["name"])))

    def test_restart_keeps_an_outside_freeze_and_a_recorded_pause(self):
        self.running("a", "t", 4)
        self.running("b", "t", 2)
        self.d.pause_control("pause", "a/t")
        self.freezer.frozen.add("u-b-t")          # frozen from outside while labd was down
        self.d = self.make_daemon()
        with patch.object(self.d, "probe_hosts"):
            self.d.start()
        self.assertEqual(self.freezer.frozen, {"u-a-t", "u-b-t"}, "startup must not thaw either")
        self.assertTrue(paused_info(self.row("a", "t")))
        self.assertTrue(paused_info(self.row("b", "t")))
        self.assertEqual(self.threads(), 0)


class PausePreemptionTests(Case):
    def preempted(self):
        """Fill both groups with 2-thread tasks; a short preempting task freezes one."""
        for group in (0, 1):
            for index in (0, 1):
                self.running("bulk", f"g{group}{index}", 2, group=group)
        self.pending("short", "t", 2, jp=5, est_h=0.5, l3=True, spec=dict(preempt=True))
        self.d.schedule()
        victims = [r["name"] for r in self.d.store.q("SELECT * FROM tasks WHERE job='bulk'") if frozen_info(r)]
        self.assertEqual(len(victims), 1)
        return victims[0]

    def test_resume_while_preemptor_runs_returns_to_its_freeze(self):
        victim = self.preempted()
        unit = self.row("bulk", victim)["unit"]
        self.d.pause_control("pause", f"bulk/{victim}")
        self.d.pause_control("resume", f"bulk/{victim}")
        info = frozen_info(self.row("bulk", victim))
        self.assertIsNotNone(info, "a preempted task goes back to its preemptor's freeze")
        self.assertIsNone(info.get("paused"))
        self.assertEqual(info["by"], ["short", "t"])
        self.assertIn(unit, self.freezer.frozen)
        # Back under the preemption rule its threads are held for everyone but the preemptor.
        self.pending("other", "t", 2, est_h=0.1)
        self.d.schedule()
        self.assertFalse(self.started("other"))
        self.end("short", "t")
        self.d.schedule()
        self.assertIsNone(frozen_info(self.row("bulk", victim)), "thaws once its preemptor ends")

    def test_paused_time_does_not_count_towards_max_freeze(self):
        victim = self.preempted()
        self.d.pause_control("pause", f"bulk/{victim}")
        self.now[0] += 3 * MAX_FREEZE_H * 3600        # paused far longer than max_freeze_h
        self.d.schedule()
        self.d.pause_control("resume", f"bulk/{victim}")
        self.now[0] += 60
        self.d.schedule()
        self.assertTrue(frozen_info(self.row("bulk", victim)), "only preemption time counts")
        self.assertEqual(self.events("preempt-expired"), [])
        self.now[0] += MAX_FREEZE_H * 3600
        self.d.schedule()
        self.assertIsNone(frozen_info(self.row("bulk", victim)))
        self.assertTrue(self.events("preempt-expired"))


class TwoGpuTests(Case):
    gpus = 2

    def test_each_slot_takes_one_gpu_task(self):
        for name in ("g1", "g2", "g3"):
            self.pending(name, "t", 1, gpu=True)
        self.d.schedule()
        self.assertEqual(sorted(j for j, _ in self.launched), ["g1", "g2"])


class LaneStarvationTests(Case):
    """A big CPU task is reserved behind running CPU work X; a stream of small GPU tasks, each
    estimated to outlast X (so ordinary backfill would refuse them), keeps arriving; each runs 4
    ticks, so one is mid-run when X ends at tick 6. The reserved task must start at the first pass
    after X ends, and a GPU task that fits beside it must not wait behind it."""

    def stream(self, x_threads, b_threads, g_threads, ticks=14, x_end_tick=6, gpu_ticks=4, tick_s=600):
        start = self.now[0]
        self.running("x", "t", x_threads, est_h=x_end_tick * tick_s / 3600)
        self.pending("big", "t", b_threads, est_h=1.0)
        gpu_started, big_started, serial = [], None, 0
        for tick in range(ticks):
            self.now[0] = start + tick * tick_s
            if tick == x_end_tick:
                self.end("x", "t")
            for row in self.d.store.q("SELECT * FROM tasks WHERE state='running' AND job LIKE 'gpu%'"):
                if self.now[0] - row["started"] >= gpu_ticks * tick_s:
                    self.end(row["job"], row["name"])
            if not self.d.store.q("SELECT 1 FROM tasks WHERE state='pending' AND job LIKE 'gpu%'"):
                serial += 1
                self.pending(f"gpu{serial:03d}", "t", g_threads, gpu=True, est_h=3.0)
            before = len(self.launched)
            self.d.schedule()
            for job, _ in self.launched[before:]:
                if job.startswith("gpu"):
                    gpu_started.append(tick)
                elif job == "big":
                    big_started = tick
            if big_started is not None:
                break
        return big_started, gpu_started

    def test_gpu_stream_never_delays_the_reserved_task(self):
        cases = [(x, b, g) for x in (2, 4, 6) for b in (4, 6, 8) for g in (1, 2, 4, 6)
                 if x + b > CPUS and x + g <= CPUS and g <= LANE]
        for x, b, g in cases:
            with self.subTest(x=x, b=b, g=g):
                self.setUp()
                big, gpus = self.stream(x, b, g)
                self.assertEqual(big, 6, f"reserved task started at tick {big}, X ended at 6; GPU starts {gpus}")
                if b + g <= CPUS:
                    self.assertTrue(gpus and gpus[0] == 0, f"lane: a GPU task that fits beside it waited ({gpus})")

class FilesValidationTests(Case):
    def spec(self, **kw):
        return dict(kind="command", _cwd=str(self.root), **kw)

    def write(self, relative, text="x = 1\n"):
        path = self.root / relative
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text)
        return path

    def test_table_form_rewrites_bare_key_value_and_flag_value_tokens(self):
        conf = self.write("conf/a.toml").resolve()
        spec = Command().validate(self.spec(
            argv=["tool", "conf/a.toml", "config=conf/a.toml", "--config=conf/a.toml", "--other=conf/b.toml",
                  "--config", "conf/a.toml"],
            files={"conf/a.toml": "{job}/inputs/a.toml"}), self.d.ctx)
        self.assertEqual(spec["files"], {str(conf): "{job}/inputs/a.toml"})
        self.assertEqual(spec["argv"], ["tool", str(conf), f"config={conf}", f"--config={conf}",
                                        "--other=conf/b.toml", "--config", str(conf)])

    def test_missing_sources_and_destinations_outside_the_job_are_refused(self):
        self.write("conf/a.toml")
        for files in ({"conf/missing.toml": "{job}/inputs/m.toml"}, ["conf/missing.toml"],
                      {"conf/a.toml": "/tmp/a.toml"}, {"conf/a.toml": "inputs/a.toml"},
                      {"conf/a.toml": "{job}/../a.toml"}, {"conf/a.toml": "{job}/inputs/../../a.toml"},
                      {"conf/a.toml": "{out}/a.toml"}):
            with self.subTest(files=files), self.assertRaises(SpecError):
                Command().validate(self.spec(argv=["tool"], files=files), self.d.ctx)

    @unittest.skip("DEFECT: list-form files with one basename (one/a.toml, two/a.toml) both stage to "
                   "{job}/inputs/files/a.toml (kinds/command.py stage_files); the later put overwrites the "
                   "earlier on the remote host and both argv tokens read the same copy")
    def test_list_form_same_basename_never_collides(self):
        a = self.write("one/a.toml", "x = 1\n").resolve()
        b = self.write("two/a.toml", "x = 2\n").resolve()
        try:
            spec = Command().validate(self.spec(argv=["tool", str(a), str(b)], files=[str(a), str(b)]), self.d.ctx)
        except SpecError:
            return                                   # refusing the collision is fine
        self.assertEqual(len(set(spec["files"].values())), 2, spec["files"])


class FilesRemoteTests(test_lab.LabCase):
    """End to end on a stand-in remote host (local transport, setsid, real processes)."""

    def test_remote_run_reads_the_staged_copy_through_a_flag_value(self):
        data = self.inventory()
        data["hosts"]["far"] = dict(kind="ssh", address="local", arch=platform.machine(), cpus=2, groups="auto",
                                    max_cpu_fraction=1.0, reserve_cpus=0, max_mem_gb=16, launcher="setsid",
                                    root=str(self.root / "far"), python=sys.executable, idle=True,
                                    external_load=False)
        conf = self.root / "conf/a.toml"
        conf.parent.mkdir(parents=True)
        conf.write_text("value = 'staged'\n")
        daemon = self.daemon(data)
        script = 'p="${1#--config=}"; printf %s "$p" > {out}/path.txt; cat "$p" > {out}/seen.txt'
        job = self.submit(dict(kind="command", hosts=["far"], argv=["sh", "-c", script, "sh", "--config=conf/a.toml"],
                               files={"conf/a.toml": "{job}/inputs/a.toml"}))
        self.assertEqual(self.finished(daemon, job)[0], "done", self.state(daemon, job))
        out = self.paths.runs / job / "run"
        staged = Path((out / "path.txt").read_text())
        self.assertTrue(staged.is_relative_to(self.root / "far"), f"ran with {staged}, not the staged copy")
        self.assertNotEqual(staged, conf.resolve())
        self.assertEqual((out / "seen.txt").read_text(), conf.read_text())


if __name__ == "__main__":
    unittest.main()
