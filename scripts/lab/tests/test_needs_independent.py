"""Independent contracts from the LAB-NEEDS-TESTS brief (2026-10-28).

Only temporary inventories, sqlite databases and recorded launches. No live daemon,
SSH, GPU execution or background jobs. Resource numbers are fixture inputs.
"""

import contextlib
from dataclasses import replace
import io
import json
from pathlib import Path
import subprocess
import tarfile
import tempfile
from types import SimpleNamespace
import unittest
from unittest.mock import patch

from labkit import cli, toolchain
from labkit.core import Task
from labkit.daemon import Daemon, UNCERTAIN_START
from labkit.hosts import Inventory, Usage, could_ever_fit, fits
from labkit.kinds import build
from labkit.kinds.command import Command
from labkit.store import Paths, read_events


class IndependentNeedsTests(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory(prefix=".needs-independent-", dir=Path(__file__).resolve().parents[3])
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        self.paths = Paths(self.root / "state", self.root / "cache", self.root / "runs",
                           self.root / "hosts.toml", repo=self.root)
        self.paths.hosts.write_text(
            '[hosts.desktop]\ncpus=8\ngroups=[4,4]\ntools=["nextest"]\n'
            'gpu_lanes=["5090","5080"]\nmax_mem_gb=16\nmax_cpu_fraction=1\nreserve_cpus=0\n'
            '[hosts.eidolon]\nkind="ssh"\ncpus=8\ngroups=[4,4]\ntools=[]\n'
            'gpu_lanes=["3070"]\nmax_mem_gb=16\nmax_cpu_fraction=1\nreserve_cpus=0\n')
        inv = Inventory.load(self.paths.hosts)
        self.desktop, self.eidolon = inv.hosts.values()
        self.desktop.l3_mb = [96, 32]
        self.eidolon.l3_mb = [32, 32]
        self.eidolon.up = True
        self.cloud = replace(self.eidolon, name="paid-instance", kind="ec2", cpus=16,
                             groups=[list(range(16))], gpu_lanes=[])
        inv.hosts[self.cloud.name] = self.cloud
        self.d = Daemon(self.paths, inv, kinds={"command": Command()}, clock=lambda: 1000)
        self.addCleanup(self.d.store.db.close)
        # No executor is submitted to in this fixture; shutdown never waits on work.
        self.addCleanup(self.d.pool.shutdown, wait=False)
        self.addCleanup(self.d.xfer.shutdown, wait=False)
        self.d.local_load = lambda: None
        self.launched = []
        self.d.launch = self.record_launch
        for target, kwargs in (
            ("labkit.daemon.mem_available_gb", dict(return_value=100)),
            ("labkit.launch.LocalTransport.run", dict(side_effect=AssertionError("unexpected host command"))),
            ("labkit.launch.SshTransport.run", dict(side_effect=AssertionError("unexpected SSH"))),
        ):
            mock = patch(target, **kwargs)
            mock.start()
            self.addCleanup(mock.stop)

    def record_launch(self, row, task, host, group):
        self.launched.append((row["job"], task.name, host.name, group))
        self.d.store.update("tasks", dict(job=row["job"], name=task.name), state="running",
                            host=host.name, grp=group, started=1000)
        return True

    def insert(self, job, task, *, spec=None, state="pending", host=None, group=-1):
        self.d.store.x("INSERT OR IGNORE INTO jobs(id,kind,state,spec,out,submitted) VALUES(?,?,?,?,?,?)",
                       job, "command", "running", json.dumps(spec or {}), str(self.paths.runs / job), 1)
        seq = len(self.d.store.q("SELECT name FROM tasks WHERE job=?", job))
        self.d.store.x("INSERT INTO tasks(job,name,seq,state,spec,host,grp,started) VALUES(?,?,?,?,?,?,?,?)",
                       job, task.name, seq, state, json.dumps(task.to_dict()), host, group,
                       900 if state in ("running", "done") else None)

    def row(self, job, name="run"):
        return dict(self.d.store.one("SELECT * FROM tasks WHERE job=? AND name=?", job, name))

    def saved_task(self, job, name="run"):
        return Task.from_dict(json.loads(self.row(job, name)["spec"]))

    def fill(self, host="desktop"):
        self.insert("busy-" + host, Task(name="run", argv=["true"], threads=8),
                    state="running", host=host)

    def command(self, **fields):
        spec = dict(kind="command", argv=["true"], _cwd=str(self.root))
        spec.update(fields)
        Command().validate(spec, self.d.ctx)
        return Command().plan(SimpleNamespace(spec=spec, state={}, out=self.root / "out"), self.d.ctx)[0]

    def cli(self, *args):
        out, err = io.StringIO(), io.StringIO()
        with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
            rc = cli.main(["--state", str(self.paths.state), "--cache", str(self.paths.cache),
                           "--runs", str(self.paths.runs), "--hosts", str(self.paths.hosts), *args])
        return rc, out.getvalue(), err.getvalue()

    def test_cpu_spillover_and_ec2_opt_in(self):
        self.fill()
        self.insert("cpu", self.command(threads=8))
        self.insert("explicit", self.command(threads=1, hosts=["desktop"]))
        self.insert("paid", self.command(threads=1, hosts=["ec2"]))
        self.d.schedule()
        self.assertEqual(self.row("cpu")["host"], "eidolon")
        self.assertEqual(self.row("explicit")["state"], "pending")
        self.assertEqual(self.row("paid")["host"], self.cloud.name)
        self.insert("overflow", self.command(threads=1))
        self.d.schedule()
        self.assertEqual(self.row("overflow")["state"], "pending", "EC2 requires explicit opt-in")

    def test_resource_limits_and_explicit_hosts(self):
        cases = [dict(mem_gb=17), dict(threads=9), dict(arch="aarch64"), dict(hosts=["desktop"])]
        for fields in cases:
            with self.subTest(fields=fields):
                task = Task(name="run", argv=["true"], **fields)
                self.assertFalse(could_ever_fit(task, self.eidolon))
                self.assertIsNone(fits(task, self.eidolon, Usage()))
        task = Task(name="run", argv=["true"], threads=8, mem_gb=16, arch="x86_64", hosts=["eidolon"])
        self.assertTrue(could_ever_fit(task, self.eidolon))
        self.assertIsNotNone(fits(task, self.eidolon, Usage()))
        charged = Usage()
        charged.add(Task(name="busy", argv=["true"], mem_gb=1), -1)
        self.assertIsNone(fits(task, self.eidolon, charged))

    def test_nextest_detection_and_host_capability(self):
        self.fill()
        commands = [dict(argv=["cargo", "nextest", "run"]),
                    dict(argv=["bash", "-c", "set -eu; cargo   nextest run -p tiny"]),
                    dict(argv=["python3", "runner.py"], needs=["nextest"]),
                    dict(argv=["true"], remote_argv=["bash", "-c", "cargo nextest run"])]
        for i, fields in enumerate(commands):
            self.insert(str(i), Task(name="run", **fields))
        self.d.schedule()
        self.assertEqual(self.launched, [], "nextest-less eidolon must not receive any form of nextest")
        self.eidolon.tools = ["nextest"]
        self.eidolon.probed_tools = [toolchain.rust_tool()]   # cargo off the desktop needs labd's rust too
        self.d.schedule()
        self.assertEqual({job for job, _, _, _ in self.launched}, {"0", "1", "2", "3"})
        self.assertEqual({host for _, _, host, _ in self.launched}, {"eidolon"})

    def test_local_paths_require_staging(self):
        data = self.root / "local.dat"
        data.write_text("input")
        self.fill()
        cases = [
            ("argv", dict(argv=["reader", str(data)]), False),
            ("shell", dict(argv=["bash", "-c", f"reader {data}"]), False),
            ("cwd", dict(cwd=str(self.root)), False),
            ("local-only", dict(local_only=True), False),
            ("hidden", dict(hidden=True), False),
            ("files", dict(argv=["reader", str(data)], files=[str(data)]), True),
            ("inputs", dict(argv=["reader", "{input:dataset}"], inputs=["dataset"]), True),
        ]
        self.d.store.x("INSERT INTO artifacts(key,path) VALUES(?,?)", "dataset", str(data))
        for name, fields, _ in cases:
            self.insert(name, self.command(**fields))
        self.d.schedule()
        for name, _, portable in cases:
            with self.subTest(name=name):
                row = self.row(name)
                self.assertEqual(row["state"], "running" if portable else "pending")
                self.assertEqual(row["host"], "eidolon" if portable else None)

    def test_remote_only_local_need_fails_at_plan(self):
        data = self.root / "local.dat"
        data.write_text("input")
        self.d.insert_job("impossible", dict(kind="command", argv=["reader", str(data)],
                                             hosts=["eidolon"], _cwd=str(self.root)))
        self.d.plan_jobs()
        row = self.d.store.one("SELECT state,reason FROM jobs WHERE id='impossible'")
        self.assertIn(row["state"], ("aborting", "aborted"))
        self.assertIn("local", row["reason"].lower())
        self.assertIn("eidolon", row["reason"])
        self.assertFalse(self.d.store.q("SELECT * FROM tasks WHERE job='impossible'"))

    def test_same_host_waits_for_host_and_l3_class(self):
        # Historical placements still bind after the first task has finished.
        for marker in (dict(same_host=True), dict(timing=["measure"])):
            for anchor_state in ("running", "done"):
                with self.subTest(marker=marker, anchor_state=anchor_state):
                    self.d.store.x("DELETE FROM tasks")
                    self.d.store.x("DELETE FROM jobs")
                    self.launched.clear()
                    self.insert("pair", Task(name="first", argv=["true"], threads=4, l3=True),
                                spec=marker, state=anchor_state, host="desktop", group=0)
                    if anchor_state == "done":
                        self.insert("occupant", Task(name="run", argv=["true"], threads=4, l3=True),
                                    state="running", host="desktop", group=0)
                    self.insert("pair", Task(name="later", argv=["true"], threads=4, l3=True))
                    self.d.schedule()
                    self.assertEqual(self.row("pair", "later")["state"], "pending",
                                     "idle eidolon and the desktop's 32 MB group cannot replace 96 MB")
                    self.d.store.x("UPDATE tasks SET state='done' WHERE state='running'")
                    self.d.schedule()
                    self.assertEqual(self.launched, [("pair", "later", "desktop", 0)])
        # Equal-size groups are interchangeable; binding must not serialize the whole host.
        self.d.store.x("DELETE FROM tasks")
        self.d.store.x("DELETE FROM jobs")
        self.insert("equal", Task(name="first", argv=["true"], threads=4, l3=True),
                    spec=dict(same_host=True), state="running", host="eidolon", group=0)
        self.insert("equal", Task(name="later", argv=["true"], threads=4, l3=True))
        self.d.schedule()
        self.assertEqual((self.row("equal", "later")["host"], self.row("equal", "later")["grp"]),
                         ("eidolon", 1))

    def test_gpu_boolean_cannot_fall_back_to_display_or_3070(self):
        occupied = Usage()
        occupied.add(Task(name="holder", argv=["true"], gpu="5090"), -1)
        automatic = Task(name="run", argv=["true"], gpu=True, vram_gb=2)
        # The slot rule never falls back: an exclusive task waits for the 5090. The only way onto the
        # 5080 for a 5090 request is the shared-task move while ComfyUI holds the 5090 and the app is
        # closed (labkit/gpuguard.py GpuGuard.fallback; tests/test_gpu_fallback.py).
        self.assertIsNone(fits(automatic, self.desktop, occupied), "free 5080 is not a fallback for an exclusive task")
        self.assertFalse(could_ever_fit(automatic, self.eidolon))
        self.assertIsNone(fits(automatic, self.eidolon, Usage()))
        self.assertIsNotNone(fits(automatic, self.desktop, Usage()))
        for lane, host in (("5080", self.desktop), ("3070", self.eidolon)):
            with self.subTest(lane=lane):
                named = Task(name="run", argv=["true"], gpu=lane, vram_gb=2)
                self.assertTrue(could_ever_fit(named, host))
                self.assertIsNotNone(fits(named, host, occupied if host is self.desktop else Usage()))

    def test_unpin_pending_only_and_event(self):
        pin = dict(hosts=["desktop"])
        self.insert("mixed", Task(name="live", argv=["true"], threads=8, hosts=["desktop"]),
                    spec=pin, state="running", host="desktop")
        self.insert("mixed", Task(name="run", argv=["true"], hosts=["desktop"]))
        before = self.row("mixed", "live")
        self.assertEqual(self.cli("unpin", "mixed")[0], 0)
        self.d.controls()
        self.assertEqual(self.row("mixed", "live"), before, "running task must be byte-for-byte unchanged")
        self.d.schedule()
        self.assertEqual(self.row("mixed")["host"], "eidolon")
        events = [e for e in read_events(self.paths.events)[0] if e["event"] == "unpinned"]
        self.assertEqual(len(events), 1)
        self.assertEqual(events[0]["job"], "mixed")
        self.assertEqual(events[0]["tasks"], ["run"])
        self.assertNotEqual(self.cli("unpin", "mixed")[0], 0)
        with self.assertRaises(ValueError):
            self.d.unpin_job("mixed")

    def test_unpin_refuses_launching_atomically(self):
        for launching in ("staging", "uncertain"):
            with self.subTest(launching=launching):
                self.insert(launching, Task(name="ordinary", argv=["true"], hosts=["desktop"]),
                            spec=dict(hosts=["desktop"]))
                self.insert(launching, Task(name="run", argv=["true"], hosts=["desktop"]))
                if launching == "staging":
                    self.d.staging[(launching, "run")] = SimpleNamespace(host="desktop", group=0)
                else:
                    self.d.store.update("tasks", dict(job=launching, name="run"), reason=UNCERTAIN_START + " fixture")
                before = [self.row(launching, name) for name in ("ordinary", "run")]
                with self.assertRaisesRegex(ValueError, "launch"):
                    self.d.unpin_job(launching)
                self.assertEqual([self.row(launching, name) for name in ("ordinary", "run")], before)

    def test_unpin_rederives_and_preserves_local_needs(self):
        self.fill()
        # A task planned before local_inputs existed must acquire the need when unpinned.
        data = self.root / "private.dat"
        data.write_text("local")
        self.insert("local", Task(name="run", argv=["reader", str(data)], hosts=["desktop"]),
                    spec=dict(hosts=["desktop"]))
        self.assertEqual(self.cli("unpin", "local")[0], 0)
        self.d.controls()
        self.d.schedule()
        self.assertEqual(self.row("local")["state"], "pending")
        self.assertFalse(could_ever_fit(self.saved_task("local"), self.eidolon))
        self.assertEqual(self.cli("unpin", "local", "--to", "eidolon")[0], 0)
        self.d.controls()
        errors = [e for e in read_events(self.paths.events)[0] if e["event"] == "control-error"]
        self.assertEqual(len(errors), 1, "explicit widening must still enforce local needs")
        self.assertIn("local", errors[0]["reason"])

    def test_unpin_preserves_ec2_permission_per_task(self):
        cases = [
            ("plain", ["desktop"], ["desktop"], None, False),
            ("paid", ["ec2"], ["ec2"], None, True),
            ("task-opt-in", None, ["ec2"], None, True),
            ("task-opt-out", ["ec2"], ["desktop"], None, False),
            ("to-paid", ["desktop"], ["desktop"], ["desktop", "ec2"], False),
        ]
        for name, job_hosts, task_hosts, target, paid in cases:
            with self.subTest(case=name):
                self.insert(name, Task(name="run", argv=["true"], hosts=task_hosts),
                            spec=dict(hosts=job_hosts) if job_hosts else {})
                args = ["unpin", name] + (["--to", *target] if target else [])
                self.assertEqual(self.cli(*args)[0], 0)
                self.d.controls()
                task = self.saved_task(name)
                self.assertEqual(could_ever_fit(task, self.cloud), paid,
                                 "unpin must neither grant nor revoke the task's EC2 opt-in")
                self.assertTrue(could_ever_fit(task, self.desktop))
                if target is None:
                    self.assertTrue(could_ever_fit(task, self.eidolon))

    def test_submit_note_distinguishes_habit_from_need(self):
        # Suppress only the separate GPU declaration notice, leaving the real pin-note path intact.
        for name, fields, expect_note in (
            ("habit", {}, True), ("gpu", dict(gpu=True), False),
            ("local", dict(cwd=str(self.root)), False),
        ):
            with self.subTest(case=name), patch("labkit.cli.apply_spec", return_value=None):
                spec = self.root / (name + ".json")
                # LAB-GATE: a one-host pin says why (else it is refused); the pin note judges the rest.
                spec.write_text(json.dumps(dict(kind="command", argv=["true"], hosts=["desktop"], confine="allow",
                                                why="pinned on purpose", **fields)))
                rc, out, err = self.cli("submit", str(spec))
                self.assertEqual(rc, 0, err)
                notes = [line for line in err.splitlines() if line.startswith("lab: note: hosts")]
                self.assertEqual(bool(notes), expect_note, err)
                # LAB-GATE: the job id alone on the first line; where it starts follows
                self.assertRegex(out.splitlines()[0], r"^\d{4}-\d{6}-\S+$", "stdout starts with the job id")

    def test_source_archive_ships_atelier_and_bypasses_old_cache(self):
        repo = self.root / "repo"
        (repo / "assets/atelier").mkdir(parents=True)
        (repo / "assets/atelier/tiny.bin").write_bytes(b"fixture atelier")
        (repo / "source.txt").write_text("source")
        def git(*args):
            return subprocess.run(["git", "-C", str(repo), *args], check=True, capture_output=True,
                                  text=True, timeout=20).stdout.strip()
        git("init", "-q")
        git("add", "assets/atelier/tiny.bin", "source.txt")
        git("-c", "user.name=Test", "-c", "user.email=test@example.invalid", "-c", "commit.gpgsign=false",
            "-c", "core.hooksPath=/dev/null", "commit", "-qm", "fixture")
        commit = git("rev-parse", "HEAD")
        old = self.root / "old.tar"
        old.write_bytes(b"stale source without atelier")
        self.d.store.x("INSERT INTO artifacts(key,path) VALUES(?,?)", "source:" + commit, str(old))
        key = build.source_key(self.d.ctx, str(repo), commit)
        self.assertFalse(self.d.ensure_input(key, "consumer"), "old cache must not satisfy the source request")
        provider = self.d.store.one("SELECT job FROM providers WHERE key=?", key)
        self.assertIsNotNone(provider)
        job = self.d.job(provider["job"])
        archive = self.root / "archive"
        archive.mkdir()
        argv = [a.replace("{out}", str(archive)) for a in job.spec["argv"]]
        subprocess.run(argv, check=True, capture_output=True, timeout=20)
        with tarfile.open(archive / "source.tar") as tar:
            self.assertIn("assets/atelier/tiny.bin", tar.getnames())
            member = tar.extractfile("assets/atelier/tiny.bin")
            self.assertIsNotNone(member)
            self.assertEqual(member.read(), b"fixture atelier")


if __name__ == "__main__":
    unittest.main()
