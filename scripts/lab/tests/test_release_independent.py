"""Independent checks of released instances (LAB-RELEASE), written from the requirement:

  - a multi-instance task's released instance stops charging threads/instances to its group, so a
    queued task that did not fit before the release fits after it (scheduler, local and remote);
  - releases never exceed the freed share (a task needing more than was freed still waits);
  - a new attempt starts with nothing released (remote: the relaunch resets the polled set; local:
    taskwrap clears the previous attempt's file before the batch starts);
  - a paused task with released instances frees its threads exactly once;
  - batch.py releases nothing while any world is queued, then releases exactly each group's idle
    labd slots, by slot index, and never takes a release back.

Expectations are hand-worked: an 8-thread, 4-instance batch on two 4-CPU groups charges 2 threads
per instance, so groups [0, 0, 1, 1] charge {0: 4, 1: 4}; releasing slot 3 frees 2 threads of g1.
"""

import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

import test_fair
from labkit.core import Task
from labkit.hosts import Host
from labkit.launch import PollResult

import batch

LAB = Path(__file__).resolve().parents[1]   # scripts/lab


class Launcher:
    """A remote launcher double: every unit alive; `released` is what the status poll reports."""
    name = "fake"

    def __init__(self):
        self.released = {}
        self.started = []

    def poll(self, entries):
        result = PollResult({unit: (None, True) for unit, _ in entries})
        result.released.update(self.released)
        return result

    def start(self, unit, *args, **kwargs):
        self.started.append(unit)


class AdmissionTests(unittest.TestCase):
    """The scheduler admits work onto a running batch's released share."""
    setUp = test_fair.FairTests.setUp
    task = test_fair.FairTests.task
    launch = test_fair.FairTests.launch

    def host(self, name, kind):
        self.d.inv.hosts[name] = Host(name=name, kind=kind, cpus=8, groups=[[0, 1, 2, 3], [4, 5, 6, 7]],
                                      max_cpu_fraction=1, reserve_cpus=0, max_mem_gb=16, launcher="setsid")

    def running_batch(self, host):
        self.task("b", "batch", state="running", host=host, group=json.dumps([0, 0, 1, 1]),
                  threads=8, instances=4, l3=True, mem_gb=4)
        self.d.store.update("tasks", dict(job="b", name="batch"), unit="lab-b-batch")

    def queue(self, job, threads, host):
        self.task(job, "t", submitted=2, threads=threads, l3=True, mem_gb=1, hosts=[host])

    def local_release(self, released):
        lab = Path(self.d.lab_dir(dict(host="local2", job="b", name="batch")))
        lab.mkdir(parents=True, exist_ok=True)
        (lab / "released.json").write_text(json.dumps(dict(released=released, instances=4)))

    def launched_group(self, job):
        return self.d.store.one("SELECT grp FROM tasks WHERE job=? AND name='t'", job)["grp"]

    def test_local_queued_task_fits_only_after_a_release_in_the_group_it_needs(self):
        self.host("local2", "local")
        self.running_batch("local2")
        self.queue("q", 2, "local2")
        self.d.schedule()
        self.assertEqual(self.launched, [], "the host is full before any release")
        self.local_release([3])                          # one g1 world gone: 2 threads of g1 free
        self.d.schedule()
        self.assertEqual(self.launched, [("q", "t", "local2")])
        self.assertEqual(json.loads(str(self.launched_group("q"))), 1, "placed where the share was freed")

    def test_local_release_frees_only_the_released_share(self):
        self.host("local2", "local")
        self.running_batch("local2")
        self.local_release([1, 3])                       # 2 threads free in each group, none has 4
        self.queue("big", 4, "local2")
        self.d.schedule()
        self.assertEqual(self.launched, [], "an L3 task of 4 threads must not fit in 2 free per group")
        self.local_release([1, 2, 3])                    # now g1 is fully free
        self.d.schedule()
        self.assertEqual(self.launched, [("big", "t", "local2")])
        self.assertEqual(json.loads(str(self.launched_group("big"))), 1)

    def test_remote_release_through_the_status_poll_admits_a_queued_task(self):
        self.host("far2", "ssh")
        self.running_batch("far2")
        launcher = Launcher()
        self.d.launchers["far2"] = launcher
        self.d.fetch_async = lambda *args, **kwargs: None
        self.queue("q", 2, "far2")
        self.d.poll_tasks(force=True)
        self.d.schedule()
        self.assertEqual(self.launched, [], "nothing polled yet: full charge")
        launcher.released["lab-b-batch"] = json.dumps(dict(released=[3], instances=4))
        self.d.poll_tasks(force=True)
        self.d.schedule()
        self.assertEqual(self.launched, [("q", "t", "far2")])
        self.assertEqual(self.d.store.one("SELECT state FROM tasks WHERE job='b'")["state"], "running")

    def test_paused_batch_with_released_instances_frees_its_threads_once(self):
        self.host("local2", "local")
        self.running_batch("local2")
        self.local_release([2, 3])
        self.d.store.update("tasks", dict(job="b", name="batch"),
                            live=json.dumps(dict(frozen=dict(at=900, paused=dict(at=900)))))
        usage = self.d.usage()["local2"]
        self.assertEqual(usage.threads, 0)
        self.assertEqual({g: v for g, v in usage.l3.items() if v}, {}, f"no group charged or negative: {usage.l3}")
        self.assertEqual(usage.mem, 4, "memory stays charged while paused")


class RelaunchTests(unittest.TestCase):
    """A new attempt starts with nothing released."""
    setUp = test_fair.FairTests.setUp
    task = test_fair.FairTests.task
    launch = test_fair.FairTests.launch

    def test_remote_relaunch_forgets_the_previous_attempts_release(self):
        self.d.inv.hosts["far2"] = Host(name="far2", kind="ssh", cpus=8, groups=[[0, 1, 2, 3], [4, 5, 6, 7]],
                                        max_cpu_fraction=1, reserve_cpus=0, max_mem_gb=16, launcher="setsid")
        task = self.task("b", "batch", state="running", host="far2", group=json.dumps([0, 0, 1, 1]),
                         threads=8, instances=4, l3=True, mem_gb=4)
        self.d.store.update("tasks", dict(job="b", name="batch"), unit="lab-b-batch", attempts=1)
        launcher = Launcher()
        self.d.launchers["far2"] = launcher
        self.d.fetch_async = lambda *args, **kwargs: None
        launcher.released["lab-b-batch"] = json.dumps(dict(released=[0, 1], instances=4))
        self.d.poll_tasks(force=True)
        noted = self.d.usage()["far2"].l3
        self.assertEqual((noted.get(0, 0), noted.get(1, 0)), (0, 4), "precondition: the release was noted")
        # The host was lost; the task is requeued and labd starts a second attempt there.
        self.d.store.update("tasks", dict(job="b", name="batch"), state="pending")
        launcher.released.clear()                       # the new attempt's taskwrap removed the file
        started = self.d.start_unit(1, "b", task, self.d.host("far2"), json.dumps([0, 0, 1, 1]),
                                    dict(cwd="/"), dict(lab="/remote/lab", taskwrap="taskwrap.py"))
        self.assertTrue(started)
        self.assertEqual(launcher.started, ["lab-b-batch"])
        usage = self.d.usage()["far2"]
        self.assertEqual((usage.threads, usage.l3), (8, {0: 4, 1: 4}))
        self.d.poll_tasks(force=True)                   # a poll without a release keeps the full charge
        self.assertEqual(self.d.usage()["far2"].l3, {0: 4, 1: 4})

    def test_taskwrap_clears_the_previous_attempts_file_and_exports_its_path(self):
        with tempfile.TemporaryDirectory(prefix=".release-wrap-", dir=LAB.parents[1]) as temp:
            lab = Path(temp) / ".lab" / "batch"
            lab.mkdir(parents=True)
            stale = lab / "released.json"
            stale.write_text(json.dumps(dict(released=[0, 1], instances=2)))
            cpu = min(os.sched_getaffinity(0))
            script = ('if [ -e "$LABD_RELEASE_FILE" ]; then echo stale; else echo fresh; fi; '
                      'echo "$LABD_RELEASE_FILE"')
            spec = dict(lab_dir=str(lab), argv=["sh", "-c", script], stdout=str(Path(temp) / "out.log"),
                        stderr=str(Path(temp) / "err.log"), instance_cpus=[[cpu], [cpu]])
            (lab / "launch.json").write_text(json.dumps(spec))
            done = subprocess.run([sys.executable, "-m", "labkit.taskwrap", str(lab / "launch.json")],
                                  cwd=LAB, capture_output=True, text=True, timeout=60)
            self.assertEqual(done.returncode, 0, done.stderr)
            lines = (Path(temp) / "out.log").read_text().split()
            self.assertEqual(lines, ["fresh", str(stale)], "the batch starts with no release and is told the path")


class BatchReleaseRuleTests(unittest.TestCase):
    """batch.execute with six worlds over two L3 groups, labd slots interleaved [0, 1, 0, 1]."""

    def test_releases_wait_for_an_empty_queue_then_free_each_groups_idle_slots(self):
        instances = [0, 1, 0, 1]                        # slots 0, 2 in g0; slots 1, 3 in g1
        groups = [(0, 1), (2, 3)]
        writes = []
        with tempfile.TemporaryDirectory(prefix=".release-rule-", dir=LAB.parents[1]) as temp:
            out = Path(temp)
            path = out / "lab" / "released.json"
            path.parent.mkdir()
            jobs = []
            for seed in range(6):
                root = out / "arm" / f"s{seed}"
                command = ["sh", "-c", f'mkdir -p "{root}/run"; grep Cpus_allowed_list /proc/self/status '
                                       f'> "{root}/cpus"; touch "{root}/run/DONE"']
                jobs.append(dict(arm="arm", seed=seed, slot=seed, command=command, state="queued"))
            real = batch.write_released

            def record(where, released, count):
                writes.append((sorted(released), {job["seed"]: job["state"] for job in jobs}))
                real(where, released, count)

            # Three worlds at a time on four labd slots: a slot is idle the whole time worlds queue.
            with patch.dict(os.environ, {"LABD_RELEASE_FILE": str(path)}), patch.object(batch, "write_released", record):
                batch.execute(out, jobs, 3, groups, 1, quota={0: 2, 1: 2}, instances=instances)
            group_of = {}
            for seed in range(6):
                cpus = (out / "arm" / f"s{seed}" / "cpus").read_text().split(":")[1].strip()
                group_of[seed] = {"0-1": 0, "2-3": 1}[cpus]
            final = json.loads(path.read_text())
        self.assertTrue(writes, "an emptied queue with idle slots must release something")
        previous = set()
        for released, states in writes:
            self.assertNotIn("queued", states.values(), f"released {released} while a world was queued")
            self.assertTrue(previous <= set(released), f"release taken back: {sorted(previous)} -> {released}")
            previous = set(released)
            running = [group_of[seed] for seed, state in states.items() if state == "running"]
            for group in (0, 1):
                slots = [slot for slot, index in enumerate(instances) if index == group]
                freed = [slot for slot in released if slot in slots]
                self.assertEqual(len(freed), len(slots) - running.count(group),
                                 f"g{group}: released {released} with worlds running in groups {running}")
        # The last write is made with one world still running: three slots given back, that world's kept.
        self.assertEqual(final, dict(released=writes[-1][0], instances=4))
        self.assertEqual(len(final["released"]), 3)
