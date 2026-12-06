"""Desktop GPU reserve (LABD-PLACE, 2026-12-05): CPU-only tasks go to idle machines so the desktop
stays free for GPU jobs. Placement time only; nothing running moves.

Expectations come from the brief, not the code's output: a CPU-only task goes to an idle remote host
while the desktop is busy; the reserve is kept while a desktop-GPU task waits, and that task starts;
a CPU task still uses the desktop when no other host can take it and no GPU task waits; a task tied
to the desktop for a real reason is never sent away; a timing job keeps its host; a host that is
down is skipped. Fake launches, fake hosts, isolated sqlite state; never the live daemon.
"""

import contextlib
from dataclasses import replace
import io
import json
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

from labkit import cli
from labkit.core import Task
from labkit.daemon import Daemon
from labkit.hosts import Host, Inventory
from labkit.store import Paths, read_events

# The fake desktop: 16 usable threads, 64 GB, a 5090 lane, a reserve of 6 threads and 16 GB.
DESKTOP = dict(cpus=16, groups=[16], max_cpu_fraction=1, reserve_cpus=0, max_mem_gb=64,
               launcher="setsid", gpu_reserve_threads=6, gpu_reserve_mem_gb=16)


class ReserveCase(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(prefix=".reserve-test-", dir=Path(__file__).resolve().parents[3])
        self.addCleanup(self.temp.cleanup)
        root = Path(self.temp.name)
        self.paths = Paths(root / "state", root / "cache", root / "runs", root / "hosts.toml")
        self.paths.hosts.write_text("[hosts.desktop]\ncpus=16\ngpu_reserve_threads=6\ngpu_reserve_mem_gb=16\n"
                                    '[hosts.far]\nkind="ssh"\ncpus=8\n')
        self.d = Daemon(self.paths, Inventory(dict(hosts=dict(desktop=dict(DESKTOP)))), kinds={}, clock=lambda: 1000)
        self.addCleanup(self.d.store.db.close)
        self.addCleanup(self.d.pool.shutdown)
        self.d.local_load = lambda: None
        self.launched = []
        self.d.launch = self.launch
        memory = patch("labkit.daemon.mem_available_gb", return_value=100)
        memory.start()
        self.addCleanup(memory.stop)

    def remote(self, name="far", cpus=8, up=True, **kw):
        host = Host(name, kind="ssh", cpus=cpus, groups=[list(range(cpus))], max_cpu_fraction=1, reserve_cpus=0,
                    max_mem_gb=32, launcher="setsid", root=str(Path(self.temp.name) / name), **kw)
        host.up = up
        self.d.inv.hosts[name] = host
        return host

    def launch(self, row, task, host, group):
        self.launched.append((row["job"], task.name, host.name))
        self.d.store.update("tasks", dict(job=row["job"], name=task.name), state="running",
                            host=host.name, grp=group, started=1000, spec=json.dumps(task.to_dict()))
        return True

    def task(self, job, name="run", submitted=1, jp=0, state="pending", host=None, job_spec=None, **kw):
        self.d.store.x("INSERT OR IGNORE INTO jobs(id,kind,state,spec,out,priority,submitted) VALUES(?,?,?,?,?,?,?)",
                       job, "command", "running", json.dumps(job_spec or {}), str(self.paths.runs / job), jp, submitted)
        seq = len(self.d.store.q("SELECT name FROM tasks WHERE job=?", job))
        task = Task(name=name, argv=["true"], **kw)
        self.d.store.x("INSERT INTO tasks(job,name,seq,state,spec,host,grp,started) VALUES(?,?,?,?,?,?,?,?)",
                       job, name, seq, state, json.dumps(task.to_dict()),
                       host or ("desktop" if state == "running" else None), -1, 1000 if state == "running" else None)
        return task

    def busy(self, threads, job="busy", host="desktop", **kw):
        return self.task(job, state="running", host=host, threads=threads, est_h=5, **kw)

    def row(self, job, name="run"):
        return self.d.store.one("SELECT state, host, reason, spec FROM tasks WHERE job=? AND name=?", job, name)

    def status(self):
        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            cli.main(["--state", str(self.paths.state), "--cache", str(self.paths.cache),
                      "--runs", str(self.paths.runs), "--hosts", str(self.paths.hosts), "status"])
        return out.getvalue()


class SendAwayTests(ReserveCase):
    def test_cpu_task_goes_to_an_idle_remote_while_the_desktop_is_busy(self):
        # Desktop: 8 of 16 threads free, more than far's 6, so most-free order alone picks the desktop.
        # But 4 more threads there would leave 4 < the 6-thread reserve: the desktop is busy.
        self.remote(cpus=6)
        self.busy(8)
        self.task("cpu", threads=4, mem_gb=4)
        self.d.schedule()
        self.assertEqual(self.launched, [("cpu", "run", "far")])
        self.assertIn("sent to far", self.status())
        self.assertIn("reserve", self.status())
        events = [e for e in read_events(self.paths.state / "events.jsonl")[0] if e.get("event") == "sent-away"]
        self.assertEqual([(e["job"], e["host"], e["instead_of"]) for e in events], [("cpu", "far", "desktop")])

    def test_cpu_task_goes_remote_while_a_desktop_gpu_task_runs(self):
        # Plenty of desktop room, but a GPU job runs there: CPU work tries the other host first.
        self.remote(cpus=6)
        self.busy(2, job="render", gpu=True)
        self.task("cpu", threads=2, mem_gb=2)
        self.d.schedule()
        self.assertEqual(self.launched, [("cpu", "run", "far")])

    # An idle desktop no longer keeps most-free order for CPU work that can leave (LABD-SPREAD,
    # 2026-12-05): tests/test_reserve_spread.py SpreadTests.

    def test_a_host_that_is_down_is_skipped(self):
        self.remote("gone", cpus=8, up=False)
        self.remote("near", cpus=4)
        self.busy(8)
        self.task("cpu", threads=4, mem_gb=4)
        self.d.schedule()
        self.assertEqual(self.launched, [("cpu", "run", "near")])

    def test_only_a_down_remote_leaves_the_task_on_the_desktop(self):
        self.remote("gone", cpus=8, up=False)
        self.busy(8)
        self.task("cpu", threads=4, mem_gb=4)
        self.d.schedule()
        self.assertEqual(self.launched, [("cpu", "run", "desktop")])


class ReserveKeptTests(ReserveCase):
    def test_reserve_is_kept_for_a_waiting_gpu_task_and_that_task_starts(self):
        # The CPU task could run on far, which is busy now (a desktop-only task is never held:
        # LABD-SPREAD, tests/test_reserve_spread.py DesktopOnlyTests).
        self.remote(cpus=8)
        self.busy(8, job="farbusy", host="far")
        self.busy(10, local_only=True)
        self.busy(4, job="short", local_only=True)
        # The CPU task ranks first and fits the 2 free threads; the GPU task (4 threads) does not fit yet.
        self.task("cpu", jp=10, threads=2, mem_gb=2)
        self.task("gpu", submitted=2, threads=4, mem_gb=8, gpu=True)
        self.d.schedule()
        self.assertEqual(self.launched, [])
        reason = self.row("cpu")["reason"]
        # It waits for far rather than reserve the desktop, and says the desktop is kept for GPU work.
        self.assertIn("on far (reserved)", reason)
        self.assertIn("not on desktop: desktop kept for 1 waiting GPU task", reason)
        # 4 threads free up: room for the GPU task, which the higher-ranked CPU task may not take.
        self.d.store.update("tasks", dict(job="short", name="run"), state="done")
        self.d.schedule()
        self.assertEqual(self.launched, [("gpu", "run", "desktop")])
        # No GPU task waits any more and no other host may take it: the CPU task uses the reserve.
        self.d.schedule()
        self.assertEqual(self.launched, [("gpu", "run", "desktop"), ("cpu", "run", "desktop")])

    def test_a_prebuild_for_a_desktop_gpu_task_counts_as_gpu_work(self):
        self.remote(cpus=8)
        self.busy(8, job="farbusy", host="far")
        self.busy(12, local_only=True)
        self.task("cpu", jp=10, threads=2, mem_gb=2)
        # The Godot check's shape: a CPU prebuild, then a GPU run on the prebuild's host.
        self.task("godot", "run-prebuild", submitted=2, threads=4, mem_gb=8, local_only=True,
                  meta=dict(prebuild_for="run"))
        self.task("godot", "run", submitted=2, threads=4, mem_gb=8, local_only=True, gpu=True,
                  deps=["run-prebuild"], meta=dict(prebuild="run-prebuild"))
        self.d.schedule()
        self.assertEqual(self.launched, [("godot", "run-prebuild", "desktop")])
        self.assertEqual(self.row("cpu")["state"], "pending")

    def test_cpu_task_uses_the_desktop_when_no_other_host_can_and_no_gpu_task_waits(self):
        # far is too small ever to take 6 threads; the desktop has 8 free, so it dips into the reserve.
        self.remote(cpus=4)
        self.busy(8)
        self.task("cpu", threads=6, mem_gb=4)
        self.d.schedule()
        self.assertEqual(self.launched, [("cpu", "run", "desktop")])

    def test_mobile_cpu_task_waits_for_the_remote_rather_than_reserve_the_desktop_while_gpu_waits(self):
        far = self.remote(cpus=4)
        self.busy(4, job="farbusy", host="far")
        self.busy(14, local_only=True)
        self.task("cpu", jp=10, threads=2, mem_gb=2)
        self.task("gpu", submitted=2, threads=4, mem_gb=8, gpu=True)
        self.d.schedule()
        self.assertEqual(self.launched, [])
        reason = self.row("cpu")["reason"]
        self.assertIn(f"on {far.name}", reason)
        self.assertIn("(reserved)", reason)


class TiedTests(ReserveCase):
    def test_a_task_tied_to_the_desktop_is_never_sent_away(self):
        self.remote(cpus=8)
        self.busy(2, job="render", gpu=True)
        self.task("local", threads=2, mem_gb=2, local_only=True)
        self.task("files", threads=2, mem_gb=2, meta=dict(local_inputs=True))
        self.task("pinned", threads=2, mem_gb=2, hosts=["desktop"])
        self.d.schedule()
        self.assertEqual(sorted(self.launched), [("files", "run", "desktop"), ("local", "run", "desktop"),
                                                 ("pinned", "run", "desktop")])

    def test_a_timing_job_keeps_its_host(self):
        self.remote(cpus=8)
        self.busy(2, job="render", gpu=True)
        spec = {"timing": ["bench"], "same_host": True}
        # Its first task ran on the desktop; the next must stay there though the desktop is busy.
        self.task("bench", "first", state="done", host="desktop", job_spec=spec, threads=2)
        self.task("bench", "second", job_spec=spec, threads=2, mem_gb=2)
        self.d.schedule()
        self.assertEqual(self.launched, [("bench", "second", "desktop")])

    def test_a_named_remote_timing_host_is_kept(self):
        self.remote("eid", cpus=8)
        self.task("bench", hosts=["eid"], job_spec={"timing": ["bench"]}, threads=8, mem_gb=4)
        self.d.schedule()
        self.assertEqual(self.launched, [("bench", "run", "eid")])


if __name__ == "__main__":
    unittest.main()
