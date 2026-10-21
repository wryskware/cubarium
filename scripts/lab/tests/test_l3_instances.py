"""L3 placement per instance, not per task (Wrysk 2026-10-20: "we dont need to pin entire jobs to
a single L3.. only single instances need to be pinned").

Expectations are hand-worked from the rules in labkit/hosts.py, not copied from output:
  - a group's room = its share of usable threads minus its charged threads and its share of
    floating/outside load; usable = min(floor(cpus * max_cpu_fraction), cpus - reserve_cpus);
  - a single instance needs one group with room for all its threads (today's rule, unchanged);
  - a task of N equal instances fits when the groups' room holds N instances, each whole in one
    group; each instance is charged and pinned to its own group;
  - batch.py, under labd, keeps every world in one group and never exceeds labd's count per group.
Host shapes are explicit inputs (eidolon-like: 24 CPUs, two 12-CPU groups, no reserve), never read
from config/lab/hosts.toml.
"""

import json
from pathlib import Path
import platform
import sys
import tempfile
import unittest

import test_fair
import test_lab
from labkit.core import Task
from labkit.hosts import Host, Usage, charges, could_ever_fit, fits, refits

import batch

G0 = list(range(0, 6)) + list(range(12, 18))
G1 = list(range(6, 12)) + list(range(18, 24))


def eidolon(**kw):
    values = dict(name="eidolon", kind="ssh", cpus=24, groups=[G0, G1], max_cpu_fraction=1.0, reserve_cpus=0,
                  max_mem_gb=48, external_load=True)
    values.update(kw)
    return Host(**values)


def sim(threads, instances=1, name="t", **kw):
    return Task(name=name, argv=["true"], threads=threads, instances=instances, l3=True, **kw)


def used(**groups):
    """Usage with single-instance tasks already running in the named groups (g0=4, g1=8)."""
    usage = Usage()
    for key, threads in groups.items():
        usage.add(sim(threads, name=f"busy-{key}"), int(key[1:]))
    return usage


class PlacementTests(unittest.TestCase):
    def test_single_twelve_thread_instance_fits_a_twelve_cpu_group_without_reserve(self):
        host = eidolon()
        group = fits(sim(12), host, Usage())
        self.assertIn(group, (0, 1))
        self.assertEqual(len(host.groups[group]), 12)
        self.assertTrue(could_ever_fit(sim(12), host))

    def test_single_instance_over_a_group_never_fits_even_with_threads_free_host_wide(self):
        host = eidolon()
        self.assertIsNone(fits(sim(14), host, Usage()))
        self.assertFalse(could_ever_fit(sim(14), host))
        # The same 14 threads as two 7-thread instances are fine: one per group.
        self.assertEqual(sorted(fits(sim(14, instances=2), host, Usage())), [0, 1])

    def test_three_four_thread_instances_fit_across_two_partly_used_groups(self):
        host = eidolon()
        usage = used(g0=4, g1=8)                 # room 8 in g0 (two instances), 4 in g1 (one)
        self.assertIsNone(fits(sim(12), host, usage))
        placement = fits(sim(12, instances=3), host, usage)
        self.assertEqual(sorted(placement), [0, 0, 1])
        # Charged per instance to its own group: both groups end up full.
        usage.add(sim(12, instances=3), placement)
        self.assertEqual(usage.l3, {0: 12, 1: 12})
        self.assertIsNone(fits(sim(1), host, usage))

    def test_instances_never_split_inside_a_group_gap(self):
        host = eidolon()
        usage = used(g0=7, g1=7)                 # room 5 each: one 4-thread instance per group, not three
        self.assertIsNone(fits(sim(12, instances=3), host, usage))
        self.assertEqual(sorted(fits(sim(8, instances=2), host, usage)), [0, 1])

    def test_whole_task_in_one_group_when_one_has_room(self):
        host = eidolon(prefer_groups=[1, 0])
        self.assertEqual(fits(sim(12, instances=3), host, used(g0=2)), 1)

    def test_outside_load_share_counts_against_every_group(self):
        host = eidolon(external_threads=8)       # 4 threads of share per 12-CPU group: room 8 each
        self.assertIsNone(fits(sim(12), host, Usage(), ), "a 12-thread instance must not fit beside the share")
        self.assertIsNone(fits(sim(18, instances=3), host, Usage()))  # 6-thread instances: one per group
        self.assertEqual(sorted(fits(sim(16, instances=4), host, Usage())), [0, 0, 1, 1])

    def test_could_ever_fit_counts_whole_instances_per_group(self):
        host = eidolon()
        self.assertTrue(could_ever_fit(sim(24, instances=4), host))   # 2 x 6 per group
        self.assertFalse(could_ever_fit(sim(21, instances=3), host))  # 7-thread instances: one per group

    def test_frozen_spread_task_refits_only_where_each_instance_was(self):
        host = eidolon()
        task = sim(12, instances=3)
        self.assertTrue(refits(task, host, used(g0=4, g1=8), [0, 0, 1]))
        self.assertFalse(refits(task, host, used(g0=4, g1=9), [0, 0, 1]))
        # Stored as JSON text in tasks.grp, it charges the same.
        self.assertEqual(charges(task, json.dumps([0, 0, 1])), {0: 8, 1: 4})

    def test_tasks_need_threads_a_multiple_of_instances(self):
        with self.assertRaises(ValueError):
            sim(10, instances=3)


class ScheduleTests(unittest.TestCase):
    """The daemon's pass, with fake launches and sqlite state (test_fair's fixture)."""
    setUp = test_fair.FairTests.setUp
    task = test_fair.FairTests.task

    def launch(self, row, task, host, group):
        self.launched.append((row["job"], task.name, host.name, group))
        self.d.store.update("tasks", dict(job=row["job"], name=task.name), state="running",
                            host=host.name, grp=group, started=1000)
        return True

    def test_batch_spreads_on_eidolon_and_its_charge_survives_the_store(self):
        self.d.inv.hosts.clear()
        self.d.inv.hosts["eidolon"] = eidolon(external_load=False)
        self.d.launch = self.launch
        self.task("a", "busy0", state="running", host="eidolon", group=0, threads=4, l3=True)
        self.task("a", "busy1", state="running", host="eidolon", group=1, threads=8, l3=True)
        self.task("batch", "batch", threads=12, instances=3, l3=True, est_h=1)
        self.d.schedule()
        (job, name, host, group), = self.launched
        self.assertEqual((job, host, sorted(group)), ("batch", "eidolon", [0, 0, 1]))
        # Read back from sqlite (a JSON list in grp): both groups are full, so nothing else fits.
        self.assertEqual(self.d.usage()["eidolon"].l3, {0: 12, 1: 12})
        self.launched.clear()
        self.task("late", "one", threads=1, l3=True, est_h=0.1)
        self.d.schedule()
        self.assertEqual(self.launched, [])


class LaunchTests(test_lab.LabCase):
    def test_each_instance_pinned_inside_one_group_and_the_task_to_their_union(self):
        data = self.inventory()                  # local fake host: groups [0, 1] and [2, 3]
        daemon = self.daemon(data)
        script = ('echo "$LABD_INSTANCE_CPUS" > "$0/instances"; '
                  'grep Cpus_allowed_list /proc/self/status > "$0/affinity"')
        job = self.submit(dict(kind="command", argv=["sh", "-c", script, "{out}"], threads=3, instances=3, l3=True,
                               mem_gb=0.1, hosts=["fake"]))
        state, reason = self.finished(daemon, job)
        self.assertEqual(state, "done", reason)
        view = daemon.job(job).tasks["run"]
        instances = [{int(c) for c in item.split(",")} for item in (view.out / "instances").read_text().strip().split(";")]
        self.assertEqual(len(instances), 3)
        groups = [{0, 1}, {2, 3}]
        for cpus in instances:
            self.assertIn(cpus, groups)
        # No group holds more instances than its two CPUs, so the three must span both groups.
        self.assertEqual(sorted(sum(cpus == g for cpus in instances) for g in groups), [1, 2])
        self.assertEqual((view.out / "affinity").read_text().split()[-1], "0-3")


class BatchQuotaTests(unittest.TestCase):
    def test_labd_quota_reads_one_cpu_list_per_instance(self):
        groups = [(0, 1), (2, 3)]
        self.assertEqual(batch.labd_quota(groups, "0,1;2,3;2,3"), {0: 1, 1: 2})
        self.assertIsNone(batch.labd_quota(groups, ""))
        with self.assertRaises(RuntimeError):
            batch.labd_quota(groups, "8,9")

    def test_worlds_stay_within_labds_count_per_group(self):
        # labd gave one place in g0 and two in g1; slots alternate g0, g1, g0.
        with tempfile.TemporaryDirectory(prefix=".l3-batch-", dir=Path(__file__).resolve().parents[3]) as temp:
            out = Path(temp)
            groups = [(0, 1), (2, 3)]
            jobs = []
            for slot in range(3):
                root = out / "arm" / f"s{slot}"
                command = ["sh", "-c", f'mkdir -p "{root}/run"; grep Cpus_allowed_list /proc/self/status > '
                                       f'"{root}/affinity"; touch "{root}/run/DONE"']
                jobs.append(dict(arm="arm", seed=slot, slot=slot, command=command, state="queued"))
            batch.execute(out, jobs, 3, groups, 1, quota={0: 1, 1: 2})
            placed = [(out / "arm" / f"s{slot}" / "affinity").read_text().split()[-1] for slot in range(3)]
            self.assertEqual(sorted(placed), ["0-1", "2-3", "2-3"])
            self.assertEqual([j["state"] for j in jobs], ["done"] * 3)

    def test_alone_a_world_keeps_its_slot_group(self):
        groups = [(0, 1), (2, 3)]
        self.assertEqual(batch.choose_group(dict(slot=2), groups, {0: 1}, 1), 0)
        self.assertIsNone(batch.choose_group(dict(slot=2), groups, {0: 2}, 1))
        # Under labd the same world moves to the group that still has a place.
        self.assertEqual(batch.choose_group(dict(slot=2), groups, {0: 1}, 1, quota={0: 1, 1: 2}), 1)


if __name__ == "__main__":
    unittest.main()
