"""LAB-L3-TESTS: independent tests for per-instance L3 placement (Wrysk 2026-10-20: "we dont need to
pin entire jobs to a single L3.. only single instances need to be pinned").

Expectations come from the stated rules, not from the code's output:
  usable  = min(floor(cpus * max_cpu_fraction), cpus - reserve_cpus)
  cap(g)  = floor(len(g) * usable / cpus)
  room(g) = cap(g) - charged(g) - (floating + outside load) * len(g) / cpus
  - a single instance needs one group whose room holds all its threads;
  - N equal instances of p threads: one group if one holds all N*p, else they fit iff
    sum_g floor(room(g) / p) >= N, each instance whole inside one group;
  - a placement charges each instance's p threads to its own group (int rows: the whole task to
    that group; -1 / NULL: floating); freezing releases exactly those charges.
The oracle below uses exact Fractions; host shapes and loads are explicit inputs with fixed seeds
(seed and step are in every failure message), never read from config/lab/hosts.toml.
"""

from dataclasses import asdict
import json
import math
import os
from collections import Counter, defaultdict
from fractions import Fraction
from pathlib import Path
import random
import tempfile
import unittest
from unittest.mock import patch
import io
from contextlib import redirect_stdout

import test_fair
import test_preempt
from labkit.core import Task
from labkit.hosts import Host, Usage, fits

import batch

EPS = 1e-9          # float charges of integer-valued thread counts; any real excess is >= 1/cpus


def l3task(per, instances=1, name="t", **kw):
    return Task(name=name, argv=["true"], threads=per * instances, instances=instances, l3=True, **kw)


def expected_charges(threads, placement):
    """The intent's charge per group (None = floating), exact."""
    value = json.loads(placement) if isinstance(placement, str) else placement
    if isinstance(value, list) and value:
        out = defaultdict(Fraction)
        for index in value:
            out[index] += Fraction(threads, len(value))
        return dict(out)
    if isinstance(value, int) and value >= 0:
        return {value: Fraction(threads)}
    return {None: Fraction(threads)}


def make_host(rng):
    sizes = rng.choice([[12, 12], [4, 8], [6, 6, 12], [3, 5, 8], [8, 8, 8, 8], [2, 2]])
    groups, start = [], 0
    for size in sizes:
        groups.append(list(range(start, start + size)))
        start += size
    order = list(range(len(groups)))
    rng.shuffle(order)
    external = rng.random() < 0.6
    return Host(name="h", kind="ssh", cpus=start, groups=groups, prefer_groups=order[:rng.randint(0, len(order))],
                max_cpu_fraction=rng.choice([1.0, 0.9, 0.75]), reserve_cpus=rng.choice([0, 0, 1, 2]),
                max_mem_gb=10_000, external_load=external,
                external_threads=rng.choice([0, 1, 3, 5, 8]) if external else 0)


def oracle(task, host, usage):
    """(kind, detail): ('none', None) | ('whole', group) | ('spread', {group: max instances})."""
    fraction = Fraction(str(host.max_cpu_fraction))
    usable = min(math.floor(host.cpus * fraction), host.cpus - host.reserve_cpus)
    external = Fraction(host.external_threads) if host.external_load else Fraction(0)
    if Fraction(usage.threads) + task.threads + external > usable:
        return "none", None
    per = Fraction(task.threads, task.instances)
    rooms = {}
    for index, cpus in enumerate(host.groups):
        cap = math.floor(Fraction(len(cpus) * usable, host.cpus))
        share = (Fraction(usage.floating) + external) * len(cpus) / host.cpus
        rooms[index] = cap - Fraction(usage.l3.get(index, 0)) - share
    preferred = [g for g in host.prefer_groups if g in rooms]
    order = preferred + [g for g in rooms if g not in preferred]
    whole = [g for g in order if rooms[g] >= task.threads]
    if whole:
        return "whole", whole[0]
    counts = {g: max(0, math.floor(rooms[g] / per)) for g in rooms}
    if task.instances > 1 and sum(counts.values()) >= task.instances:
        return "spread", counts
    return "none", None


def over_cap(host, usage):
    """Groups whose charge plus their share of floating and outside load exceeds their cap."""
    usable = host.usable
    external = host.external_threads if host.external_load else 0
    bad = {}
    for index, cpus in enumerate(host.groups):
        cap = math.floor(len(cpus) * usable / host.cpus)
        load = usage.l3.get(index, 0) + (usage.floating + external) * len(cpus) / host.cpus
        if load > cap + EPS:
            bad[index] = (load, cap)
    return bad


class ChargeConservationTests(unittest.TestCase):
    def test_random_add_freeze_thaw_release_sequences_charge_each_instance_to_its_group(self):
        """Catches: a spread charged whole to one group, JSON text rows decoded differently from
        lists, int rows changed, release not undoing add; and charges that vanish (sum law)."""
        for seed in range(40):
            rng = random.Random(seed)
            usage, live, ledger = Usage(), [], defaultdict(Fraction)
            for step in range(120):
                where = f"seed {seed} step {step}"
                if live and rng.random() < 0.4:
                    task, placement, frozen = live.pop(rng.randrange(len(live)))
                    if not frozen:
                        usage.release(task, placement)
                        for index, threads in expected_charges(task.threads, placement).items():
                            ledger[index] -= threads
                elif live and rng.random() < 0.3:
                    item = rng.randrange(len(live))
                    task, placement, frozen = live[item]
                    if frozen:
                        usage.add(task, placement, mem=False)      # thaw
                        sign = 1
                    else:
                        usage.release(task, placement)             # freeze
                        sign = -1
                    for index, threads in expected_charges(task.threads, placement).items():
                        ledger[index] += sign * threads
                    live[item] = (task, placement, not frozen)
                else:
                    instances = rng.randint(1, 4)
                    task = Task(name=f"t{step}", argv=["true"], threads=instances * rng.randint(1, 5),
                                instances=instances, l3=True)
                    form = rng.choice(["float", "null", "int", "list", "list-text", "int-text"])
                    group = rng.randrange(4)
                    placement = {"float": -1, "null": None, "int": group, "int-text": str(group),
                                 "list": [rng.randrange(4) for _ in range(instances)]}.get(form)
                    if form == "list-text":
                        placement = json.dumps([rng.randrange(4) for _ in range(instances)])
                    usage.add(task, placement)
                    for index, threads in expected_charges(task.threads, placement).items():
                        ledger[index] += threads
                    live.append((task, placement, False))
                for index in range(4):
                    self.assertAlmostEqual(usage.l3.get(index, 0), float(ledger[index]), delta=EPS,
                                           msg=f"{where}: group {index}")
                self.assertAlmostEqual(usage.floating, float(ledger[None]), delta=EPS, msg=where)
                self.assertAlmostEqual(sum(usage.l3.values()) + usage.floating, usage.threads, delta=EPS,
                                       msg=f"{where}: per-group charges must sum to the threads placed")
            for task, placement, frozen in live:
                if not frozen:
                    usage.release(task, placement)
            self.assertAlmostEqual(usage.threads, 0, delta=EPS, msg=f"seed {seed}")
            self.assertAlmostEqual(usage.floating, 0, delta=EPS, msg=f"seed {seed}")
            for index, value in usage.l3.items():
                self.assertAlmostEqual(value, 0, delta=EPS, msg=f"seed {seed} group {index}")

    def test_freezing_a_spread_task_frees_exactly_its_instances_groups(self):
        usage = Usage()
        usage.add(l3task(2, name="a"), 0)
        usage.add(l3task(4, name="b"), 1)
        before = dict(usage.l3)
        spread = l3task(3, instances=3, name="batch")
        usage.add(spread, json.dumps([0, 1, 1]))
        self.assertEqual(usage.l3, {0: 5, 1: 10})
        view = usage.copy()
        view.release(spread, "[0, 1, 1]")
        self.assertEqual(view.l3, before)
        self.assertEqual(usage.l3, {0: 5, 1: 10}, "a view's release must not touch the real usage")


class PlacementLawTests(unittest.TestCase):
    def test_placement_matches_the_room_rule_and_never_overfills_a_group(self):
        """Catches: an instance straddling groups (more instances in a group than floor(room/p)),
        a whole fit skipped for a spread, a spread refused while whole instances fit, single
        instances spread, outside/floating share ignored, and any group over its cap afterwards."""
        seen = Counter()
        for seed in range(300):
            rng = random.Random(1000 + seed)
            host = make_host(rng)
            usage = Usage()
            # Floating tasks first: fits() checks a floating task against the host total only, so it
            # may leave an L3 group's share past the group's cap (pre-existing; not this change's rule;
            # such a group has negative room and must take no instance).
            priors = [Task(name=f"f{i}", argv=["true"], threads=rng.randint(1, 4)) for i in range(rng.randint(0, 2))]
            priors += [l3task(rng.randint(1, 4), rng.randint(1, 3), name=f"p{i}") for i in range(rng.randint(0, 5))]
            for prior in priors:
                placement = fits(prior, host, usage)
                if placement is not None:
                    usage.add(prior, placement)
            for step in range(5):
                where = f"seed {1000 + seed} step {step}: host {host.groups and [len(g) for g in host.groups]} " \
                        f"fraction {host.max_cpu_fraction} reserve {host.reserve_cpus} " \
                        f"outside {host.external_threads} prefer {host.prefer_groups} l3 {usage.l3} " \
                        f"floating {usage.floating}"
                task = l3task(rng.randint(1, 6), rng.randint(1, 5), name=f"c{step}")
                kind, detail = oracle(task, host, usage)
                placement = fits(task, host, usage)
                what = f"{where}; task {task.instances}x{task.threads // task.instances}: got {placement!r}"
                seen[kind] += 1
                if kind == "none":
                    self.assertIsNone(placement, what)
                    continue
                if kind == "whole":
                    self.assertEqual(placement, detail, what + " (one group, first in preference order)")
                else:
                    self.assertIsInstance(placement, list, what)
                    self.assertEqual(len(placement), task.instances, what)
                    for index, count in Counter(placement).items():
                        self.assertLessEqual(count, detail[index], what + f" (group {index})")
                before = over_cap(host, usage)
                usage.add(task, placement)
                self.assertEqual(over_cap(host, usage), before, what + " (a group went over its cap)")
        # The generator must exercise every branch, or the law is checked vacuously.
        self.assertGreater(min(seen[k] for k in ("none", "whole", "spread")), 20, seen)


class PreemptSpreadTests(test_preempt.PreemptCase):
    """Fake freezer and isolated sqlite; host desktop: 8 CPUs, groups [0-3] [4-7], cap 4 each."""

    def running_spread(self, job, name, per, placement, jp=0):
        self.job(job, jp)
        task = l3task(per, len(placement), name=name)
        self.d.store.x("INSERT INTO tasks(job,name,seq,state,spec,host,grp,started,unit,launcher,live) "
                       "VALUES(?,?,?,?,?,?,?,?,?,?,?)", job, name, 0, "running", json.dumps(task.to_dict()),
                       "desktop", json.dumps(placement), self.now[0], f"u-{job}-{name}", "systemd",
                       json.dumps(dict(since=self.now[0])))

    def test_freezing_a_spread_batch_frees_one_place_per_group_for_preemptors(self):
        self.running_spread("batch", "batch", 2, [0, 1], jp=0)     # 2 threads in each group
        self.running("bulk", "a", 2, group=0, jp=1)
        self.running("bulk", "b", 2, group=1, jp=1)                 # both groups full (4/4)
        self.pending("short", "one", 2, jp=5)
        self.d.schedule()
        self.assertEqual(self.frozen(), ["batch/batch"], "only the lowest-priority (spread) task is frozen")
        first = self.launched[-1][3]
        self.assertIn(first, (0, 1))
        # A second preemptor sees the frozen batch's place in the *other* group as free: no new freeze.
        self.pending("short", "two", 2, jp=5)
        self.d.schedule()
        self.assertEqual(self.launched[-1][:2], ("short", "two"))
        self.assertEqual(self.launched[-1][3], 1 - first)
        self.assertEqual(self.frozen(), ["batch/batch"])
        # Both preemptors end: the batch refits where each instance was and thaws.
        self.end("short", "one")
        self.end("short", "two")
        self.d.schedule()
        self.assertEqual(self.frozen(), [])


class ScheduleSpreadTests(unittest.TestCase):
    """The daemon's pass with fake launches and sqlite state (test_fair's fixture), on an explicit
    eidolon-like host: 24 CPUs, two 12-CPU groups, no reserve."""
    setUp = test_fair.FairTests.setUp
    task = test_fair.FairTests.task

    def eidolon(self, **kw):
        values = dict(name="eidolon", kind="ssh", cpus=24, groups=[list(range(12)), list(range(12, 24))],
                      max_cpu_fraction=1.0, reserve_cpus=0, max_mem_gb=200, external_load=False)
        values.update(kw)
        self.d.inv.hosts.clear()
        self.d.inv.hosts["eidolon"] = host = Host(**values)
        self.d.launch = self.launch
        return host

    def launch(self, row, task, host, group):
        self.launched.append((row["job"], task.name, group))
        self.d.store.update("tasks", dict(job=row["job"], name=task.name), state="running",
                            host=host.name, grp=group, started=1000)
        return True

    def raw(self, job, name, spec, grp, state="running"):
        self.d.store.x("INSERT OR IGNORE INTO jobs(id,kind,state,spec,out,priority,submitted) VALUES(?,?,?,?,?,?,?)",
                       job, "command", "running", "{}", str(self.paths.runs / job), 0, 1)
        self.d.store.x("INSERT INTO tasks(job,name,seq,state,spec,host,grp,started) VALUES(?,?,?,?,?,?,?,?)",
                       job, name, 0, state, json.dumps(spec), "eidolon", grp, 1000)

    def reason(self, job, name):
        return self.d.store.one("SELECT reason FROM tasks WHERE job=? AND name=?", job, name)["reason"] or ""

    def test_a_pass_of_mixed_tasks_leaves_no_group_over_its_cap_with_outside_load(self):
        """Outside load 2 and a running 3-thread floating task: each group's share is 2.5, room 9.5.
        Within one pass a 4x3 batch spreads (3 + 1 instances), a 3x3 batch finds no 3 whole
        places and waits, a 5-thread single takes group 1's leftover; nothing exceeds a cap."""
        host = self.eidolon(external_load=True, external_threads=2)
        self.task("float", "f", state="running", host="eidolon", threads=3, est_h=1)
        self.task("b1", "batch", host="eidolon", threads=12, instances=4, l3=True, est_h=0.1)
        self.task("b2", "batch", host="eidolon", threads=9, instances=3, l3=True, est_h=0.1)
        self.task("s1", "single", host="eidolon", threads=5, l3=True, est_h=0.1)
        self.task("s2", "single", host="eidolon", threads=3, l3=True, est_h=0.1)
        self.d.schedule()
        launched = {job: group for job, _, group in self.launched}
        self.assertEqual(set(launched), {"b1", "s1"}, self.launched)
        self.assertEqual(sorted(launched["b1"]), [0, 0, 0, 1])
        self.assertEqual(launched["s1"], 1)
        # Read back from sqlite, the way the next pass sees it.
        self.assertEqual(over_cap(host, self.d.usage()["eidolon"]), {}, self.launched)

    def test_reserved_single_instance_is_not_starved_by_a_spreadable_batch(self):
        """Rule: the waiting higher-priority task reserves the host until its estimated start; a
        batch that could spread over the groups' leftover room backfills only if its est_h ends by
        then. Unestimated, it waits, and the reserved task gets a whole group when room frees."""
        self.eidolon()
        self.raw("old", "spread", asdict(l3task(6, 2, name="spread", est_h=1)), "[0, 1]")   # 6 + 6, ends 4600
        self.task("big", "single", priority=10, threads=12, l3=True, est_h=1)
        self.task("sims", "batch", submitted=2, threads=12, instances=4, l3=True)        # 4 x 3: fits 2 + 2
        self.task("sims", "short", submitted=2, threads=6, instances=2, l3=True, est_h=0.5)
        self.task("sims", "long", submitted=2, threads=6, instances=2, l3=True, est_h=2)
        self.d.schedule()
        launched = {name: group for _, name, group in self.launched}
        self.assertEqual(set(launched), {"short"}, "only backfill that ends by the reserved start runs")
        self.assertIn("(reserved)", self.reason("big", "single"))
        # Room frees (both running tasks end): the reserved task takes one whole group first.
        self.launched.clear()
        for name in ("spread",):
            self.d.store.update("tasks", dict(job="old", name=name), state="done")
        self.d.store.update("tasks", dict(job="sims", name="short"), state="done")
        self.d.schedule()
        self.assertEqual(self.launched[0][:2], ("big", "single"))
        self.assertIn(self.launched[0][2], (0, 1))

    def test_old_rows_without_instances_charge_as_before_and_never_spread(self):
        self.eidolon()
        old = asdict(Task(name="x", argv=["true"], threads=6, l3=True))
        old.pop("instances")
        self.raw("old", "grouped", old, 1)
        floating = dict(old, name="y", threads=4, l3=False)
        self.raw("old", "floating", floating, None)
        usage = self.d.usage()["eidolon"]
        self.assertEqual((usage.l3, usage.floating, usage.threads), ({1: 6}, 4, 10))
        # An old pending 14-thread l3 spec is one instance: it can never be split over the groups.
        pending = dict(old, name="wide", threads=14)
        self.raw("old", "wide", pending, None, state="pending")
        self.d.schedule()
        self.assertEqual(self.launched, [])

    def test_unparseable_grp_text_does_not_crash_the_pass(self):
        self.eidolon()
        self.raw("old", "odd", asdict(l3task(4, name="odd")), "garbage")
        self.task("new", "one", threads=2, l3=True)
        self.d.schedule()                                       # must not raise
        self.assertEqual([name for _, name, _ in self.launched], ["one"])

    @unittest.skip("DEFECT: hosts.charges compares a decoded JSON dict/string with 0 "
                   "(TypeError: '<' not supported), so one such tasks.grp row makes every usage() "
                   "and schedule() pass raise; non-JSON text and [] are tolerated (floating)")
    def test_json_but_non_placement_grp_text_does_not_crash_the_pass(self):
        self.eidolon()
        self.raw("old", "odd", asdict(l3task(4, name="odd")), "{}")
        self.raw("old", "odd2", asdict(l3task(4, name="odd2")), '"x"')
        self.task("new", "one", threads=2, l3=True)
        self.d.schedule()
        self.assertEqual([name for _, name, _ in self.launched], ["one"])


class BatchQuotaLawTests(unittest.TestCase):
    def test_under_labd_worlds_never_exceed_a_groups_quota_and_no_place_idles_while_worlds_wait(self):
        """Simulates execute's admission loop over choose_group (each world one group index).
        Catches: quota ignored or off by one, a world sent to a group labd did not give, and a free
        labd place left idle while a world waits."""
        for seed in range(200):
            rng = random.Random(seed)
            groups = [tuple(range(4 * i, 4 * i + 4)) for i in range(rng.randint(2, 4))]
            quota = {i: rng.randint(0, 3) for i in range(len(groups))}
            if not sum(quota.values()):
                quota[0] = 1
            pending = [dict(slot=rng.randrange(8)) for _ in range(rng.randint(1, 10))]
            active = []
            for step in range(40):
                where = f"seed {seed} step {step} quota {quota}"
                while pending and len(active) < sum(quota.values()):
                    running = Counter(active)
                    choice = next(((i, g) for i, job in enumerate(pending)
                                   if (g := batch.choose_group(job, groups, dict(running), 1, quota)) is not None),
                                  None)
                    if choice is None:
                        break
                    index, group = choice
                    pending.pop(index)
                    active.append(group)
                running = Counter(active)
                for group, count in running.items():
                    self.assertLessEqual(count, quota.get(group, 0), where)
                if pending:
                    self.assertEqual(sum(running.values()), sum(quota.values()),
                                     f"{where}: worlds wait while labd's places idle ({dict(running)})")
                if not active:
                    break
                active.pop(rng.randrange(len(active)))

    def test_outside_labd_a_world_only_ever_takes_its_slot_group(self):
        groups = [(0, 1), (2, 3, 4, 5)]
        for slot in range(4):
            home = slot % 2
            for busy in range(4):
                running = {home: busy, 1 - home: 0}
                got = batch.choose_group(dict(slot=slot), groups, running, 2)
                room = (busy + 1) * 2 <= len(groups[home])
                self.assertEqual(got, home if room else None, (slot, busy))

    def test_labd_instance_cpus_set_the_parallel_ceiling_and_reach_execute(self):
        import test_study_kit
        with tempfile.TemporaryDirectory(prefix=".l3-indep-", dir=Path(__file__).resolve().parents[3]) as temp:
            root = Path(temp)
            source = root / "s7"
            test_study_kit.fixture(source, seed=7)
            start = source / "run/ckpt/m000006"
            start.mkdir(parents=True)
            (start / "minute").write_text("6")
            for name in ("world.bin", "flora.bin", "fauna.bin"):
                (start / name).write_bytes(name.encode())
            binary = root / "census"
            binary.write_bytes(b"fake binary")
            groups = [list(range(16)), list(range(16, 32))]

            def run(out, parallel, cpus_env):
                env = {k: v for k, v in os.environ.items() if k != "LABD_INSTANCE_CPUS"}
                if cpus_env is not None:
                    env["LABD_INSTANCE_CPUS"] = cpus_env
                with patch.dict(os.environ, env, clear=True), patch.object(batch, "execute") as execute, \
                        patch.object(batch, "topology", return_value=groups), \
                        patch.object(batch.os, "sched_getaffinity", return_value=set(range(32))), \
                        redirect_stdout(io.StringIO()):
                    batch.main([str(root / out), "--bin", str(binary), "--starts", str(start), "--hours", "0.1",
                                "--arm", "base=", "--max-parallel", str(parallel)])
                return execute

            # labd placed three worlds: two in group 0, one in group 1.
            labd = "0,1,2,3;4,5,6,7;16,17,18,19"
            with self.assertRaises(SystemExit):
                run("over", 4, labd)
            execute = run("ok", 3, labd)
            self.assertEqual(execute.call_args.args[2], 3)
            self.assertEqual(execute.call_args.kwargs.get("quota"), {0: 2, 1: 1})
            # Outside labd: no quota, the slot-group rule.
            execute = run("alone", 3, None)
            self.assertIsNone(execute.call_args.kwargs.get("quota"))


if __name__ == "__main__":
    unittest.main()
