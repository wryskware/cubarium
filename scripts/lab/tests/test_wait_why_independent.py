"""LAB-WAITWHY, independent checks: a reserved thread wait names its cause, history classes it,
`lab history --waits` prorates it, and scheduling is the same as main 793b7c1b.

Expectations are hand-worked from the brief's requirements, not from test_wait_why.py. One
24-thread host with two 12-thread L3 groups, a fixed clock, fake launches and an isolated sqlite
(fixture from test_fair). The scheduling-unchanged check runs one scenario through main's labkit
(`git archive 793b7c1b scripts/lab`) and through this tree's, each in its own `python3 -I`
subprocess, and compares launches, groups, reservations and their starts, and reasons with the
cause suffix removed.
"""

import contextlib
import io
import json
from pathlib import Path
import re
import subprocess
import sys
import tempfile
import time
import unittest
from types import SimpleNamespace as NS
from unittest.mock import patch

import test_fair
from labkit import cli, history

HOUR = 3600
LAB = Path(__file__).resolve().parents[1]        # scripts/lab
WORKTREE = Path(__file__).resolve().parents[3]
MAIN = "793b7c1b"
SUFFIX = re.compile(r"\(reserved\): (host full|no room in one L3 group|behind a reservation for \S+"
                    r"(?: \(\+\d+ more\))?)")


class Fixture(unittest.TestCase):
    def setUp(self):
        test_fair.FairTests.setUp(self)
        self.now = 40 * HOUR
        self.d.clock = lambda: self.now
        host = self.d.host("desktop")
        host.cpus, host.max_cpu_fraction, host.reserve_cpus, host.max_mem_gb = 24, 1, 0, 64
        host.groups = [list(range(12)), list(range(12, 24))]
        self.d.inv.lab["overdue_grace_min"] = 30

    def launch(self, row, task, host, group):
        return test_fair.FairTests.launch(self, row, task, host, group)

    def task(self, job, name, **kw):
        kw.setdefault("started", self.now - HOUR)
        return test_fair.FairTests.task(self, job, name, **kw)

    def reason(self, job, name):
        return self.d.store.one("SELECT reason FROM tasks WHERE job=? AND name=?", job, name)["reason"] or ""


class CauseTests(Fixture):
    def test_l3_task_with_host_room_but_no_group_room_reads_group_room(self):
        # 7 + 7 run in the two groups: 10 threads free on the host, 5 in each group.
        self.task("a", "a", state="running", threads=7, l3=True, group=0, est_h=30)
        self.task("b", "b", state="running", threads=7, l3=True, group=1, est_h=30)
        self.task("timer", "t", submitted=2, threads=6, l3=True, est_h=2)
        self.d.schedule()
        self.assertEqual(self.launched, [])
        reason = self.reason("timer", "t")
        self.assertTrue(reason.startswith("waiting for 6 threads on desktop (reserved): no room in one L3 group"),
                        reason)
        self.assertEqual(history.classify(reason), "group room")

    def test_l3_task_the_host_cannot_hold_even_floating_reads_host_full(self):
        # Both causes apply (no group has room either); host full comes first.
        cases = dict(
            threads=dict(running=dict(threads=10), mem_gb=0),            # 20 + 6 > 24
            memory=dict(running=dict(threads=7, mem_gb=50), mem_gb=20),  # 20 threads fit; 50 + 20 GB > 64
        )
        for label, case in cases.items():
            with self.subTest(label):
                self.setUp()
                self.task("a", "a", state="running", l3=True, group=0, est_h=30, **case["running"])
                self.task("b", "b", state="running", threads=case["running"]["threads"], l3=True, group=1,
                          est_h=30)
                self.task("timer", "t", submitted=2, threads=6, l3=True, mem_gb=case["mem_gb"], est_h=2)
                self.d.schedule()
                self.assertEqual(self.launched, [])
                reason = self.reason("timer", "t")
                self.assertTrue(reason.startswith("waiting for 6 threads on desktop (reserved): host full"), reason)
                self.assertEqual(history.classify(reason), "host full")
                self.doCleanups()

    def test_easy_refusal_names_only_the_reservations_it_would_delay(self):
        # busy (20 threads) ends in 1 h. Three reservations start then: narrow (20) would still
        # fit beside a 4-thread backfill (24), wide/w1 and wide/w2 (22 each) would not. The
        # 4-thread 10 h backfill fits now (24) but runs past that start.
        self.task("busy", "busy", state="running", threads=20, est_h=2)
        self.task("narrow", "n", submitted=2, threads=20, priority=5, est_h=2)
        self.task("wide", "w1", submitted=3, threads=22, priority=4, est_h=2)
        self.task("wide", "w2", submitted=3, threads=22, priority=3, est_h=2)
        self.task("fork", "f", submitted=4, threads=4, est_h=10)
        self.d.schedule()
        self.assertEqual(self.launched, [])
        for job, name, threads in (("narrow", "n", 20), ("wide", "w1", 22), ("wide", "w2", 22)):
            self.assertTrue(self.reason(job, name).startswith(
                f"waiting for {threads} threads on desktop (reserved): host full"), self.reason(job, name))
        reason = self.reason("fork", "f")
        self.assertTrue(reason.startswith(
            "waiting for 4 threads on desktop (reserved): behind a reservation for wide/w1 (+1 more)"), reason)
        self.assertNotIn("narrow", reason)
        self.assertEqual(history.classify(reason), "behind reservation")


class ClassifyTests(unittest.TestCase):
    def test_a_stated_cause_wins_over_gpu_words_in_the_blocker_or_a_note(self):
        for word in ("gpu", "vram", "godot", "guard", "lane", "exclusive"):
            with self.subTest(word):
                self.assertEqual(history.classify(
                    f"waiting for 3 threads on desktop (reserved): behind a reservation for {word}-1/{word} "
                    "(+2 more)"), "behind reservation")
        self.assertEqual(history.classify(
            "waiting for 8 threads on desktop (reserved): host full; desktop: idle overcommit: gpu lane busy"),
            "host full")
        self.assertEqual(history.classify(
            "GPU phase: waiting for 12 threads on eidolon (reserved): no room in one L3 group"), "group room")

    def test_reasons_without_a_cause_class_as_main_classed_them(self):
        old = [
            "waiting for 8 threads on desktop (reserved)",
            "waiting for 8 threads on desktop (reserved); eidolon: idle overcommit: would overlap a reserved start",
            "GPU phase: waiting for 12 threads on eidolon (reserved)",
            "waiting for 2 threads on desktop (quick pool)",
            "waiting for 16 GB live memory on desktop",
            "waiting for outside load to drop on desktop (3 threads busy outside labd)",
            "waiting for the GPU on desktop",
            "waiting for a build slot (2/2 in use by other commits)",
        ]
        self.assertEqual(history.classify(old[0]), "reserved")
        main = run_main_labkit(self, "classify", old)
        self.assertEqual([history.classify(text) for text in old], main)


class WaitHoursTests(unittest.TestCase):
    def test_a_wait_straddling_the_window_start_counts_its_inside_share(self):
        t0, t1 = 10 * HOUR, 20 * HOUR
        rows = [
            # 8 h to 12 h, half inside; 2 h of it waiting: 3 threads x 2 h x 1/2.
            dict(host="desktop", wait=json.dumps({"host full": HOUR, "behind reservation": HOUR}),
                 eligible_at=8 * HOUR, started=12 * HOUR, threads=3),
            # An old row: its class stays `reserved`. Wholly inside: 8 x 1 h.
            dict(host="eidolon", wait=json.dumps({"reserved": HOUR}), eligible_at=14 * HOUR, started=15 * HOUR,
                 threads=8),
        ]
        # Still pending at t1, waiting since 6 h: 10 h of its 14 h inside, 2 threads.
        pending = [("waiting for 2 threads on eidolon (reserved): no room in one L3 group",
                    json.dumps(dict(since=6 * HOUR, cls="group room", at=t1, s={"group room": 14 * HOUR})), 2)]
        table = history.wait_hours(rows, pending, t0, t1)
        self.assertEqual(set(table), {"desktop", "eidolon"})
        self.assertAlmostEqual(table["desktop"]["host full"], 1.5)
        self.assertAlmostEqual(table["desktop"]["behind reservation"], 1.5)
        self.assertEqual(set(table["eidolon"]), {"reserved", "group room"})
        self.assertAlmostEqual(table["eidolon"]["reserved"], 8)
        self.assertAlmostEqual(table["eidolon"]["group room"], 20)


class WaitsCommandTests(Fixture):
    def test_lab_history_waits_hours_reports_per_host_class_inside_the_window(self):
        now = 1_800_000_000.0
        rows = [
            # 3 h to 1 h ago, window 2 h: half inside -> 4 threads x 2 h x 1/2 = 4.
            ("desktop", 4, now - 3 * HOUR, now - HOUR, {"host full": 2 * HOUR}),
            # Wholly before the window: nothing.
            ("desktop", 8, now - 10 * HOUR, now - 9 * HOUR, {"group room": HOUR}),
            # Wholly inside: 2 x 0.5 h in each class.
            ("eidolon", 2, now - 1.5 * HOUR, now - 0.5 * HOUR, {"behind reservation": HOUR / 2, "reserved": HOUR / 2}),
        ]
        for index, (host, threads, eligible, started, wait) in enumerate(rows):
            self.d.store.x("INSERT INTO executions(source, job, task, kind, host, threads, eligible_at, started, ended,"
                           " wait, outcome) VALUES('live', ?, 'run', 'command', ?, ?, ?, ?, ?, ?, 'done')",
                           f"job{index}", host, threads, eligible, started, started + 60, json.dumps(wait))
        output = io.StringIO()
        with patch("labkit.cli.time.time", return_value=now), contextlib.redirect_stdout(output):
            cli.cmd_history(NS(source="all", kind=None, idle=False, learned=False, waits=True, hours=2), self.paths)
        lines = [line.split() for line in output.getvalue().splitlines()]
        blocks, host = {}, None
        for words in lines:
            if len(words) == 3 and words[1] == "total":
                host = words[0]
                blocks[host] = {"total": float(words[2])}
            elif host and words and re.fullmatch(r"[\d.]+", words[-1]):
                blocks[host][" ".join(words[:-1])] = float(words[-1])
            elif not words:
                host = None
        self.assertEqual(blocks, {"desktop": {"total": 4.0, "host full": 4.0},
                                  "eidolon": {"total": 2.0, "behind reservation": 1.0, "reserved": 1.0}},
                         output.getvalue())


# ---------------------------------------------------------------------- main vs this tree

RUNNER = r'''
import json, sys
sys.path.insert(0, sys.argv[1])
mode, payload = sys.argv[2], json.loads(sys.argv[3])
if mode == "classify":
    from labkit import history
    print(json.dumps([history.classify(text) for text in payload]))
    sys.exit(0)
from pathlib import Path
import labkit.daemon as daemon
from labkit.core import Task
from labkit.daemon import Daemon
from labkit.hosts import Inventory
from labkit.store import Paths
HOUR = 3600
root = Path(sys.argv[4])
paths = Paths(root / "state", root / "cache", root / "runs", root / "hosts.toml")
paths.hosts.write_text("[hosts.desktop]\ncpus=24\n")
inv = Inventory(dict(lab=dict(overdue_grace_min=30), hosts=dict(desktop=dict(
    cpus=24, groups=[list(range(12)), list(range(12, 24))], max_cpu_fraction=1, reserve_cpus=0, max_mem_gb=64,
    launcher="setsid"))))
clock = [40 * HOUR]
d = Daemon(paths, inv, kinds={}, clock=lambda: clock[0])
d.local_load = lambda: None
daemon.mem_available_gb = lambda *a, **k: 100
launched = []
def launch(row, task, host, group):
    launched.append([row["job"], task.name, host.name, group])
    d.store.update("tasks", dict(job=row["job"], name=task.name), state="running", host=host.name, grp=group,
                   started=clock[0])
    return True
d.launch = launch
def add(job, name, submitted=1, state="pending", group=-1, started=None, **kw):
    d.store.x("INSERT OR IGNORE INTO jobs(id,kind,state,spec,out,priority,submitted) VALUES(?,?,?,?,?,?,?)",
              job, "command", "running", "{}", str(paths.runs / job), 0, submitted)
    seq = len(d.store.q("SELECT name FROM tasks WHERE job=?", job))
    task = Task(name=name, argv=["true"], **kw)
    d.store.x("INSERT INTO tasks(job,name,seq,state,spec,host,grp,started) VALUES(?,?,?,?,?,?,?,?)",
              job, name, seq, state, json.dumps(task.to_dict()), "desktop", group,
              clock[0] - HOUR if started is None else started)
for job, name, submitted, state, group, kw in payload["tasks"]:
    add(job, name, submitted=submitted, state=state, group=group, **kw)
record = []
for finish in payload["passes"]:
    d.schedule()
    record.append(dict(
        launched=list(launched),
        reservations={h: [[p, s, t.name] for p, s, t in items] for h, items in sorted(d.reservations.items())},
        reasons={f"{r['job']}/{r['name']}": r["reason"] for r in d.store.q(
            "SELECT job, name, reason FROM tasks WHERE state='pending' ORDER BY job, name")}))
    clock[0] += 0.6 * HOUR
    for job, name in finish:
        d.store.update("tasks", dict(job=job, name=name), state="done")
d.pool.shutdown()
d.store.db.close()
print(json.dumps(record))
'''

# One pass with all three causes, launches and reservations; later passes after things end.
# Pass 1 by hand: 18 of 24 threads run (g0 9 in group 0, g1 6 in group 1, flo 3 floating,
# overdue). wide (12, l3): 30 > 24, host full. timer (6, l3): 24 fits the host, but group 1 is
# 6 + 6 + 1.5 floating share > 12, group room. forks (3, l3, 20 h) fit group 1 now but would delay
# both reserved starts. short (2, 0.2 h) ends before them and launches.
SCENARIO = dict(
    tasks=[
        ["g0", "g0", 1, "running", 0, dict(threads=9, l3=True, est_h=30)],
        ["g1", "g1", 1, "running", 1, dict(threads=6, l3=True, est_h=2)],
        ["flo", "flo", 1, "running", -1, dict(threads=3, est_h=0.5)],
        ["wide", "w", 2, "pending", -1, dict(threads=12, l3=True, est_h=14, priority=9)],
        ["timer", "t", 2, "pending", -1, dict(threads=6, l3=True, est_h=2, priority=8)],
        *[["forks", f"f{i}", 3, "pending", -1, dict(threads=3, l3=True, est_h=20, priority=5)] for i in range(3)],
        ["short", "s", 4, "pending", -1, dict(threads=2, est_h=0.2, priority=3)],
        ["mem", "m", 5, "pending", -1, dict(threads=4, mem_gb=50, est_h=1, priority=2)],
    ],
    passes=[[["g1", "g1"], ["flo", "flo"], ["short", "s"]], [["mem", "m"]], []],
)


def run_main_labkit(case, mode, payload):
    """Run RUNNER against main's labkit (extracted once per call) and return its JSON."""
    return run_labkit(case, main_labkit(case), mode, payload)


def main_labkit(case):
    temp = tempfile.TemporaryDirectory(prefix=".waitwhy-main-", dir=WORKTREE)
    case.addCleanup(temp.cleanup)
    try:
        archive = subprocess.run(["git", "-C", str(WORKTREE), "archive", MAIN, "scripts/lab/labkit"],
                                 capture_output=True, timeout=60, check=True).stdout
    except (subprocess.CalledProcessError, FileNotFoundError) as error:
        case.skipTest(f"main {MAIN} not available: {error}")
    subprocess.run(["tar", "-x", "-C", temp.name], input=archive, timeout=60, check=True)
    return Path(temp.name) / "scripts/lab"


def run_labkit(case, lab, mode, payload):
    temp = tempfile.TemporaryDirectory(prefix=".waitwhy-run-", dir=WORKTREE)
    case.addCleanup(temp.cleanup)
    script = Path(temp.name) / "runner.py"
    script.write_text(RUNNER)
    state = Path(temp.name) / "state"
    state.mkdir()
    done = subprocess.run([sys.executable, "-I", str(script), str(lab), mode, json.dumps(payload), str(state)],
                          capture_output=True, text=True, timeout=120,
                          env=dict(LABD_TEST_SQLITE_SYNC="OFF", LABD_GPU_WATCH="off", PATH="/usr/bin:/bin"))
    case.assertEqual(done.returncode, 0, done.stderr[-3000:])
    return json.loads(done.stdout.strip().splitlines()[-1])


class SchedulingUnchangedTests(unittest.TestCase):
    def test_launches_groups_reservations_and_starts_match_main(self):
        lab_main = main_labkit(self)
        main = run_labkit(self, lab_main, "schedule", SCENARIO)
        tip = run_labkit(self, LAB, "schedule", SCENARIO)
        stated = " ".join(reason or "" for step in tip for reason in step["reasons"].values())
        plain = " ".join(reason or "" for step in main for reason in step["reasons"].values())
        for step in tip:
            step["reasons"] = {key: SUFFIX.sub("(reserved)", value or "") for key, value in step["reasons"].items()}
        for step in main:
            step["reasons"] = {key: value or "" for key, value in step["reasons"].items()}
        self.assertEqual(tip, main)
        # The arms differ where they should: only this tree states causes, all three occur, and
        # the scenario both launches and reserves.
        for cause in ("host full", "no room in one L3 group", "behind a reservation for "):
            self.assertIn(f"(reserved): {cause}", stated)
        self.assertNotRegex(plain, SUFFIX)
        self.assertTrue(main[0]["launched"] and main[0]["reservations"])


if __name__ == "__main__":
    unittest.main()
