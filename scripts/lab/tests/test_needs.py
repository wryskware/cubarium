"""Placement by needs, not host names (Wrysk 2026-10-28; labkit/hosts.py `allowed`, README "Needs, not hosts").

Fake launches and isolated state (test_fair's harness), never the live daemon. Host sizes, tools
and L3 sizes come from this file, never from config/lab/hosts.toml.
"""

import contextlib
from dataclasses import replace
import io
import json
from pathlib import Path
from types import SimpleNamespace
import unittest
from unittest.mock import patch

import test_fair
from labkit import cli, toolchain
from labkit.core import Context, Task, gpu_lane
from labkit.hosts import Inventory, Usage, could_ever_fit, fits, pin_note
from labkit.kinds.command import Command
from labkit.store import read_events


class NeedsTests(unittest.TestCase):
    setUp = test_fair.FairTests.setUp
    launch = test_fair.FairTests.launch
    task = test_fair.FairTests.task

    def hosts(self, desktop_tools=("nextest",), far_tools=()):
        """desktop (local, 8 threads) and far (ssh, the same size), with these tools."""
        desktop = self.d.inv.hosts["desktop"]
        desktop.tools = list(desktop_tools)
        far = replace(desktop, name="far", kind="ssh", tools=list(far_tools), gpu_lanes=[])
        self.d.inv.hosts["far"] = far
        return desktop, far

    def fill(self, host="desktop"):
        self.task("busy", "sim", state="running", host=host, threads=8)

    def job_spec(self, job, **spec):
        self.d.store.update("jobs", dict(id=job), spec=json.dumps(spec))

    def state(self, job, name="run"):
        return self.d.store.one("SELECT state, host, reason FROM tasks WHERE job=? AND name=?", job, name)

    # ------------------------------------------------------------------ CPU work spills over
    def test_unpinned_cpu_job_places_on_the_remote_host_when_the_desktop_is_full(self):
        self.hosts()
        self.fill()
        self.task("free", "run", threads=4)
        self.task("pinned", "run", submitted=2, threads=4, hosts=["desktop"])
        self.d.schedule()
        self.assertEqual(self.launched, [("free", "run", "far")])
        self.assertEqual(self.state("pinned")["state"], "pending")

    # ------------------------------------------------------------------ tools
    def test_nextest_job_never_places_on_a_host_without_nextest(self):
        desktop, far = self.hosts()
        self.fill()
        argv = ["python3", "snaprun.py", "--", "cargo", "nextest", "run", "--workspace"]
        self.insert("suite", Task(name="test", argv=argv, threads=4))
        self.insert("script", Task(name="test", argv=["bash", "-c", "cargo   nextest run -p x"], threads=4))
        self.insert("declared", Task(name="test", argv=["bash", "suite.sh"], threads=4, needs=["nextest"]))
        self.d.schedule()
        self.assertEqual(self.launched, [])
        for job in ("suite", "script", "declared"):
            self.assertFalse(could_ever_fit(Task(**{**self.spec(job), "hosts": None}), far), job)
        self.d.store.update("tasks", dict(job="busy", name="sim"), state="done")
        self.d.schedule()
        self.assertEqual({host for _, _, host in self.launched}, {"desktop"})
        # A plain cargo test needs no nextest, only labd's rust at the desktop's version (test_toolchain).
        self.assertFalse(could_ever_fit(Task(name="t", argv=["cargo", "test", "-p", "x"]), far))
        far.probed_tools = [toolchain.rust_tool()]
        self.assertTrue(could_ever_fit(Task(name="t", argv=["cargo", "test", "-p", "x"]), far))

    def test_a_host_listing_nextest_serves_it(self):
        _, far = self.hosts(far_tools=("nextest",))
        far.probed_tools = [toolchain.rust_tool()]   # cargo off the desktop also needs labd's rust there
        self.assertTrue(could_ever_fit(Task(name="t", argv=["cargo", "nextest", "run"]), far))

    # ------------------------------------------------------------------ local files
    def test_job_naming_unshippable_local_paths_never_places_remotely(self):
        self.hosts()
        self.fill()
        self.insert("local", Task(name="run", argv=["true"], threads=4, meta=dict(local_inputs=True)))
        self.insert("window", Task(name="run", argv=["true"], threads=4, hidden=True))
        self.insert("portable", Task(name="run", argv=["true"], threads=4))
        self.d.schedule()
        self.assertEqual(self.launched, [("portable", "run", "far")])
        self.assertEqual(self.state("local")["state"], "pending")
        self.assertEqual(self.state("window")["state"], "pending")

    def test_command_kind_marks_local_files_in_code_strings_and_cargo(self):
        ctx = self.d.ctx
        repo = Path(self.temp.name)
        (repo / "scripts").mkdir()
        (repo / "scripts/run.sh").write_text("")
        staged = repo / "inputs.toml"
        staged.write_text("")
        cases = [
            (["bash", "-c", "cd scripts && ./run.sh"], {}, True),        # inside -c code
            (["bash", "scripts/run.sh"], {}, True),
            (["cargo", "run", "--example", "x"], {}, True),                # runs in the checkout
            (["bash", "-c", "set -e; cargo build -p x"], {}, True),
            (["{python}", "{lab}/x.py", "{out}"], {}, False),             # placeholders ship
            (["tool", str(staged)], dict(files=[str(staged)]), False),     # staged by `files`
        ]
        for argv, extra, expected in cases:
            with self.subTest(argv=argv), patch.object(ctx, "repo", repo), \
                    patch("labkit.kinds.command.Path.home", return_value=repo):
                spec = dict(kind="command", argv=argv, _cwd=str(repo), **extra)
                Command().validate(spec, ctx)
                task = Command().plan(SimpleNamespace(spec=spec, state={}), ctx)[0]
                self.assertEqual(bool(task.meta.get("local_inputs")), expected)

    # ------------------------------------------------------------------ one machine
    def test_timing_job_tasks_share_one_host(self):
        self.hosts()
        # The first arm ran on far; the desktop is idle, but the next arm still goes to far.
        self.task("pair", "base", state="done", host="far", threads=4)
        self.insert("pair", Task(name="tip", argv=["true"], threads=4))
        self.job_spec("pair", same_host=True)
        self.task("other", "base", state="done", host="far", threads=4)
        self.insert("other", Task(name="tip", argv=["true"], threads=4))
        self.task("filler", "run", state="running", host="far", threads=6)
        self.d.schedule()
        # far has 2 threads left: the same-host tip waits for it; the unbound one takes the desktop.
        self.assertEqual(self.launched, [("other", "tip", "desktop")])
        self.assertEqual(self.state("pair", "tip")["state"], "pending")
        self.d.store.update("tasks", dict(job="filler", name="run"), state="done")
        self.d.schedule()
        self.assertEqual(self.launched[-1], ("pair", "tip", "far"))

    def test_a_timing_spec_binds_its_tasks_without_same_host(self):
        self.hosts()
        self.task("gpu-timing", "run", state="running", host="far", threads=2)
        self.insert("gpu-timing", Task(name="extra", argv=["true"], threads=2))
        self.job_spec("gpu-timing", timing=["true"])
        self.d.schedule()
        self.assertEqual(self.launched, [("gpu-timing", "extra", "far")])

    def test_same_host_l3_tasks_keep_one_l3_size_class(self):
        desktop, _ = self.hosts()
        desktop.groups, desktop.l3_mb, desktop.prefer_groups = [[0, 1, 2, 3], [4, 5, 6, 7]], [96, 32], []
        self.d.inv.hosts.pop("far")
        self.task("pair", "base", state="running", group=0, threads=4, l3=True)
        self.insert("pair", Task(name="tip", argv=["true"], threads=4, l3=True))
        self.job_spec("pair", same_host=True)
        self.d.schedule()
        # Group 0 (96 MB) is full and group 1 is free, but 32 MB is another class: the tip waits.
        self.assertEqual(self.launched, [])
        self.d.store.update("tasks", dict(job="pair", name="base"), state="done")
        self.d.schedule()
        self.assertEqual(self.launched, [("pair", "tip", "desktop")])
        self.assertEqual(self.d.store.one("SELECT grp FROM tasks WHERE job='pair' AND name='tip'")["grp"], 0)
        # Groups of equal size are one class: an unbound sibling may use either.
        desktop.l3_mb = [32, 32]
        self.d.store.update("tasks", dict(job="pair", name="tip"), state="running", grp=0)
        self.insert("pair", Task(name="tip2", argv=["true"], threads=4, l3=True))
        self.d.schedule()
        self.assertEqual(self.launched[-1], ("pair", "tip2", "desktop"))
        self.assertEqual(self.d.store.one("SELECT grp FROM tasks WHERE job='pair' AND name='tip2'")["grp"], 1)

    # ------------------------------------------------------------------ GPU
    def test_gpu_true_waits_lane_by_lane_when_no_other_card_can_take_it(self):
        desktop, far = self.hosts()
        desktop.gpu_lanes = ["5090", "5080"]
        far.gpu_lanes = ["3070"]
        # The 5080 closed to agents (no allow marker): LAB-ANY-GPU moves an any-card task, exclusive
        # too, to any card that can run it now (tests/test_any_card.py); with none open it waits and
        # says why lane by lane.
        self.d.inv.lab["gpu_5080_allow_file"] = str(self.paths.state / "no-allow-5080")
        self.insert("holder", Task(name="run", argv=["true"], gpu=True))
        self.d.store.update("tasks", dict(job="holder", name="run"), state="running", host="desktop", grp=-1)
        self.insert("compute", Task(name="run", argv=["true"], gpu=True))
        self.d.schedule()
        self.assertEqual(self.launched, [])
        reason = self.state("compute")["reason"]
        self.assertIn("GPU", reason)
        self.assertIn("5080: closed to agents", reason)
        usage = self.d.usage()["desktop"]
        self.assertIsNone(fits(Task(name="t", argv=["true"], gpu=True), desktop, usage))
        self.assertFalse(could_ever_fit(Task(name="t", argv=["true"], gpu=True), far))
        self.assertEqual(fits(Task(name="t", argv=["true"], gpu="5080", vram_gb=2), desktop, usage), -1)
        self.d.store.update("tasks", dict(job="holder", name="run"), state="done")
        self.d.schedule()
        self.assertEqual(self.launched, [("compute", "run", "desktop")])
        self.assertEqual(gpu_lane(Task.from_dict(json.loads(self.d.store.one(
            "SELECT spec FROM tasks WHERE job='compute'")["spec"])).gpu), "5090")

    # ------------------------------------------------------------------ lab unpin
    def test_unpin_widens_a_pending_job_and_refuses_a_running_one(self):
        self.hosts()
        self.fill()
        self.insert("habit", Task(name="run", argv=["true"], threads=4, hosts=["desktop"]))
        self.job_spec("habit", hosts=["desktop"])
        self.insert("needy", Task(name="run", argv=["true"], threads=4, hosts=["desktop"],
                                  meta=dict(local_inputs=True)))
        self.job_spec("needy", hosts=["desktop"])
        self.d.schedule()
        self.assertEqual(self.launched, [])
        for job in ("habit", "needy"):
            self.assertEqual(self.cli("unpin", job), 0)
        self.d.controls()
        self.d.schedule()
        # The habit pin is gone; the needy job still needs the desktop's files.
        self.assertEqual(self.launched, [("habit", "run", "far")])
        self.assertEqual(self.state("needy")["state"], "pending")
        self.assertNotIn("hosts", json.loads(self.d.store.one("SELECT spec FROM jobs WHERE id='habit'")["spec"]))
        events = [e for e in read_events(self.paths.events)[0] if e["event"] == "unpinned"]
        self.assertEqual(sorted(e["job"] for e in events), ["habit", "needy"])
        # A job whose tasks all run is refused: at the CLI, and by labd if a control slips through.
        self.assertEqual(self.cli("unpin", "habit"), 1)
        with self.assertRaises(ValueError):
            self.d.unpin_job("habit")

    def test_unpin_keeps_an_ec2_opt_in(self):
        self.hosts()
        self.insert("paid", Task(name="run", argv=["true"], threads=4, hosts=["ec2"]))
        self.job_spec("paid", hosts=["ec2"])
        self.d.unpin_job("paid")
        task = Task.from_dict(json.loads(self.d.store.one("SELECT spec FROM tasks WHERE job='paid'")["spec"]))
        self.assertIn("ec2", task.hosts)
        self.assertTrue({"desktop", "far"} <= set(task.hosts))

    # ------------------------------------------------------------------ submit note
    def test_submit_note_fires_for_a_habit_pin_and_not_for_a_needed_one(self):
        self.paths.hosts.write_text(
            '[hosts.desktop]\ncpus = 8\ngroups = [8]\ntools = ["nextest"]\n'
            '[hosts.far]\nkind = "ssh"\ncpus = 8\ngroups = [8]\ntools = []\n')
        repo = Path(self.temp.name)
        cases = [
            (dict(kind="command", argv=["true"], hosts=["desktop"]), "nothing in this job needs desktop"),
            (dict(kind="command", argv=["cargo", "nextest", "run"], hosts=["desktop"], cwd="{out}"), None),
            (dict(kind="command", argv=["true"], hosts=["desktop"], cwd=str(repo)), None),     # local files
            (dict(kind="command", argv=["true"], hosts=["desktop", "far"]), None),
            (dict(kind="command", argv=["true"]), None),
            (dict(kind="command", argv=["true"], hosts=["ec2"]), None),
        ]
        for spec, expected in cases:
            with self.subTest(spec=spec):
                path = repo / "spec.json"
                # LAB-GATE: a one-host pin is refused unless the spec says why; with one it is accepted
                # and the pin note still says whether its needs require it.
                path.write_text(json.dumps(dict(spec, _cwd=str(repo), confine="allow", why="pinned on purpose")))
                err = io.StringIO()
                with contextlib.redirect_stderr(err), contextlib.redirect_stdout(io.StringIO()):
                    self.assertEqual(self.cli("submit", str(path)), 0)
                notes = [line for line in err.getvalue().splitlines() if line.startswith("lab: note: hosts")]
                if expected:
                    self.assertEqual(len(notes), 1, err.getvalue())
                    self.assertIn(expected, notes[0])
                    self.assertIn("far", notes[0])
                else:
                    self.assertEqual(notes, [], err.getvalue())

    def test_pin_note_counts_derived_needs(self):
        inventory = Inventory(dict(hosts=dict(desktop=dict(cpus=8, groups=[8], tools=["nextest"]),
                                              far=dict(kind="ssh", cpus=8, groups=[8], tools=[]))))
        hosts = list(inventory.hosts.values())
        nextest = Task(name="t", argv=["cargo", "nextest", "run"], hosts=["desktop"])
        self.assertIsNone(pin_note(dict(hosts=["desktop"]), [nextest], hosts))
        plain = Task(name="t", argv=["true"], hosts=["desktop"])
        self.assertIn("far", pin_note(dict(hosts=["desktop"]), [plain], hosts))

    # ------------------------------------------------------------------ helpers
    def insert(self, job, task, submitted=1):
        self.d.store.x("INSERT OR IGNORE INTO jobs(id,kind,state,spec,out,priority,submitted) VALUES(?,?,?,?,?,?,?)",
                       job, "command", "running", "{}", str(self.paths.runs / job), 0, submitted)
        seq = len(self.d.store.q("SELECT name FROM tasks WHERE job=?", job))
        self.d.store.x("INSERT INTO tasks(job,name,seq,state,spec) VALUES(?,?,?,?,?)",
                       job, task.name, seq, "pending", json.dumps(task.to_dict()))
        return task

    def spec(self, job):
        return json.loads(self.d.store.one("SELECT spec FROM tasks WHERE job=?", job)["spec"])

    def cli(self, *argv):
        with contextlib.redirect_stderr(io.StringIO()) if argv[0] != "submit" else contextlib.nullcontext():
            return cli.main(["--state", str(self.paths.state), "--cache", str(self.paths.cache),
                             "--runs", str(self.paths.runs), "--hosts", str(self.paths.hosts), *argv])


if __name__ == "__main__":
    unittest.main()
