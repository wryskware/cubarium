"""Released instances (labkit/hosts.py header): a multi-instance task's launcher gives back the
slot of a finished world that no queued world will take, and labd stops charging that slot's share.

Expectations are hand-worked from the rule, not copied from output:
  - a released instance drops threads/instances from the group that instance was placed in;
  - memory and GPU stay charged; a missing or garbled file, out-of-range indices or a remote task
    release nothing;
  - batch.py releases nothing while any world is queued, then gives back each group's idle places,
    and never takes a release back.
"""

import json
import os
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

import test_fair
from labkit.core import Task
from labkit.hosts import Host, Usage, charges, read_released

import batch


def sim(threads, instances=1, name="t", **kw):
    return Task(name=name, argv=["true"], threads=threads, instances=instances, l3=True, **kw)


class ChargeTests(unittest.TestCase):
    def test_released_instances_drop_their_share_from_their_own_group(self):
        task = sim(24, instances=8)        # 3 threads per instance
        group = [0, 0, 0, 0, 1, 1, 1, 1]
        self.assertEqual(charges(task, group), {0: 12, 1: 12})
        task.released = frozenset({1, 5, 6})   # one g0 world, two g1 worlds gone
        self.assertEqual(charges(task, group), {0: 9, 1: 6})
        usage = Usage()
        usage.add(task, group)
        self.assertEqual((usage.threads, usage.l3), (15, {0: 9, 1: 6}))

    def test_one_group_placement_and_floating_drop_the_same_share(self):
        task = sim(12, instances=4)
        task.released = frozenset({0, 3})
        self.assertEqual(charges(task, 1), {1: 6})
        self.assertEqual(charges(task, -1), {None: 6})

    def test_memory_and_gpu_stay_charged(self):
        task = sim(8, instances=2, mem_gb=5, gpu=True)
        task.released = frozenset({0})
        usage = Usage()
        usage.add(task, [0, 1])
        self.assertEqual((usage.threads, usage.mem, usage.gpu), (4, 5, 1))

    def test_paused_released_task_frees_exactly_its_threads_once(self):
        task = sim(8, instances=2)
        task.released = frozenset({1})
        usage = Usage()
        usage.add(task, [0, 1])
        usage.release(task, [0, 1])
        self.assertEqual(usage.threads, 0)
        self.assertFalse(any(usage.l3.values()))

    def test_read_released_ignores_garbage(self):
        with tempfile.TemporaryDirectory() as temp:
            path = Path(temp) / "released.json"
            self.assertEqual(read_released(path, 4), frozenset())                    # missing
            path.write_text("{not json")
            self.assertEqual(read_released(path, 4), frozenset())                    # garbled
            path.write_text(json.dumps(dict(released="1")))
            self.assertEqual(read_released(path, 4), frozenset())                    # wrong shape
            path.write_text(json.dumps(dict(released=[1, 4, -1, True, "2", 3])))
            self.assertEqual(read_released(path, 4), frozenset({1, 3}))              # only valid indices
            self.assertEqual(read_released(path, 1), frozenset())                    # single instance


class DaemonUsageTests(unittest.TestCase):
    """labd's usage of a running batch with a release file in its lab dir (test_fair's fixture)."""
    setUp = test_fair.FairTests.setUp
    task = test_fair.FairTests.task
    launch = test_fair.FairTests.launch

    def batch(self, host="local2"):
        self.d.inv.hosts[host] = Host(name=host, kind="local" if host == "local2" else "ssh", cpus=8,
                                      groups=[[0, 1, 2, 3], [4, 5, 6, 7]], max_cpu_fraction=1, reserve_cpus=0,
                                      max_mem_gb=16, launcher="setsid")
        self.task("b", "batch", state="running", host=host, group=json.dumps([0, 0, 1, 1]),
                  threads=8, instances=4, l3=True, mem_gb=4)
        lab = Path(self.d.lab_dir(dict(host="local2", job="b", name="batch")))   # the local path
        lab.mkdir(parents=True, exist_ok=True)
        return lab / "released.json"

    def test_released_file_lowers_the_running_charge(self):
        path = self.batch()
        self.assertEqual(self.d.usage()["local2"].l3, {0: 4, 1: 4})
        path.write_text(json.dumps(dict(released=[3], instances=4)))
        usage = self.d.usage()["local2"]
        self.assertEqual((usage.threads, usage.l3, usage.mem), (6, {0: 4, 1: 2}, 4))

    def test_garbled_or_missing_file_keeps_the_full_charge(self):
        path = self.batch()
        path.write_text("[3")
        self.assertEqual(self.d.usage()["local2"].l3, {0: 4, 1: 4})
        path.unlink()
        self.assertEqual(self.d.usage()["local2"].threads, 8)

    def test_remote_task_is_not_read(self):
        path = self.batch(host="far2")
        path.write_text(json.dumps(dict(released=[0, 1])))
        self.assertEqual(self.d.usage()["far2"].l3, {0: 4, 1: 4})


class BatchReleaseTests(unittest.TestCase):
    def test_nothing_released_while_a_world_is_queued(self):
        self.assertEqual(batch.released_instances([0, 0, 1, 1], {0: 1}, [dict(slot=4)]), frozenset())

    def test_idle_places_released_per_group_once_the_queue_is_empty(self):
        instances = [0, 0, 1, 1]
        released = batch.released_instances(instances, {0: 1, 1: 2}, [])
        self.assertEqual(len(released), 1)
        self.assertTrue(released <= {0, 1})                      # a g0 place
        later = batch.released_instances(instances, {1: 1}, [], released)
        self.assertTrue(released <= later)                       # never taken back
        self.assertEqual(sorted(instances[i] for i in later), [0, 0, 1])

    def test_outside_labd_nothing_is_released(self):
        self.assertEqual(batch.released_instances(None, {}, []), frozenset())

    def worlds(self, out, count):
        jobs = []
        for slot in range(count):
            root = out / "arm" / f"s{slot}"
            command = ["sh", "-c", f'mkdir -p "{root}/run"; touch "{root}/run/DONE"']
            jobs.append(dict(arm="arm", seed=slot, slot=slot, command=command, state="queued"))
        return jobs

    def test_execute_writes_releases_only_under_labd(self):
        groups = [(0, 1), (2, 3)]
        with tempfile.TemporaryDirectory(prefix=".release-batch-", dir=Path(__file__).resolve().parents[3]) as temp:
            out = Path(temp)
            path = out / "lab" / "released.json"
            path.parent.mkdir()
            # Four worlds over three places: the fourth waits for a place, so the file can only
            # hold releases made after the queue emptied; the last exit ends the batch unrecorded.
            with patch.dict(os.environ, {"LABD_RELEASE_FILE": str(path)}):
                batch.execute(out, self.worlds(out / "a", 4), 3, groups, 1, quota={0: 1, 1: 2}, instances=[0, 1, 1])
            data = json.loads(path.read_text())
            self.assertEqual(data["instances"], 3)
            self.assertEqual(len(data["released"]), 2)
            self.assertTrue(set(data["released"]) <= {0, 1, 2})
            path.unlink()
            with patch.dict(os.environ, {}, clear=False):
                os.environ.pop("LABD_RELEASE_FILE", None)
                batch.execute(out / "b", self.worlds(out / "b", 2), 2, groups, 1, quota={0: 1, 1: 1}, instances=[0, 1])
            self.assertFalse(path.exists())
            # Run by hand (no labd placement), the env var alone writes nothing either.
            with patch.dict(os.environ, {"LABD_RELEASE_FILE": str(path)}):
                batch.execute(out / "c", self.worlds(out / "c", 2), 2, groups, 1)
            self.assertFalse(path.exists())


if __name__ == "__main__":
    unittest.main()
