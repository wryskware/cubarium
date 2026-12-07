"""GPU guard (labkit/gpuguard.py): every GPU job is flagged, one GPU task at a time, and a GPU fault
is recorded as a note and holds nothing (Wrysk, 2026-12-06: "we need to ignore these faults").

The 2026-10-21 freeze: three GPU jobs ran unflagged (the specs below are those jobs' real specs from
labd's store, with their scripts' GPU lines copied into temp files), a submission hung the RTX 5080,
the kernel logged NVRM Xid 109 for 30 minutes and labd kept starting GPU work.

Fake hosts, a fake kill-recording launcher, a fake kernel-log source and isolated sqlite state; never
the live daemon, never real systemd, never the GPU. One test drives the real journalctl reader
against a stand-in executable that prints kernel lines.
"""

import contextlib
import io
import json
from pathlib import Path
import select
import subprocess
import sys
import tempfile
import time
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))

import test_preempt as base  # noqa: E402  (module import: its test classes are not collected twice)
from labkit import cli  # noqa: E402
from labkit.core import Context, Task  # noqa: E402
from labkit.gpuguard import (FAULTS_KEY, HOLD_KEY, JournalSource, KernelWatch, apply_spec, spec_signals,  # noqa: E402
                             task_signals)
from labkit.hosts import Inventory  # noqa: E402

REPO = base.REPO
XID_LINE = ("2026-10-21T10:48:02-07:00 voidwell kernel: NVRM: Xid (PCI:0000:01:00): 109, pid=4242, "
            "name=voxel_census, Ch 00000008, errorString CTX SWITCH TIMEOUT, Info 0x3c039")
LOST_LINE = "thread 'main' panicked: wgpu error: Validation Error: Parent device is lost"

# The jobs' real specs (sqlite3 -readonly ~/.local/state/labd/labd.sqlite), scripts swapped for copies.
WSJ = {"name": "wsj-count-gpu-tests", "kind": "command", "argv": ["bash", "{script}", "{out}"],
       "threads": 8, "l3": True, "mem_gb": 8, "hosts": ["desktop"], "est_h": 0.4, "timeout_h": 1.0,
       "done_marker": "DONE"}
WSJ_SCRIPT = """#!/bin/bash
set -u
cd /home/wrysk/wryskware/cubarium/.claude/worktrees/wsj-count || exit 1
OUT=${1:?lab task output directory required}
mkdir -p "$OUT"
cargo nextest run -p cubarium-gpu -j 8 --no-fail-fast > "$OUT/gpu.log" 2>&1
rc=$?
printf 'gpu rc=%s\\n' "$rc" > "$OUT/DONE"
exit "$rc"
"""
LIVE = {"name": "live-512", "kind": "command", "argv": ["bash", "{script}", "{out}"], "hosts": ["desktop"],
        "threads": 12, "mem_gb": 32, "l3": True, "est_h": 1.5, "timeout_h": 3, "priority": 50,
        "done_marker": "ALL_DONE"}
LIVE_SCRIPT = """#!/usr/bin/env bash
# LIVE-512 chain. Headless GPU only, never a window (godot --headless: the Rust renderer draws).
set -u
OUT=${1:-/tmp/live-512-out}
G=${GODOT_BIN:-$(command -v godot)}
cd $T
timeout 5400 $G --headless --path game --resolution 1920x1080 --script res://tests/live_512.gd -- \\
  --out $O/found --size w512 --seed 1 --minutes 10 --speeds 1,3 --save $SAVE --wall-cap-s 1200 \\
  > $O/logs/found.log 2>&1
"""
COLONY = {"name": "colony-fx-captures", "kind": "command",
          "binary": {"tree": "{tree}", "commit": "{commit}", "name": "colony_fx_capture", "package": "cubarium",
                     "example": "colony_fx_capture", "dirty": False, "pinned": True},
          "argv": ["bash", "{script}", "{bin}", "{out}"], "hosts": ["desktop"], "threads": 8, "mem_gb": 16,
          "l3": True, "gpu": True, "est_h": 0.5, "timeout_h": 2, "done_marker": "ALL_DONE"}
COLONY_SCRIPT = """#!/usr/bin/env bash
# COLONY-FX run: colony_fx_capture, 160x90 probe first. Headless, never a window.
set -u
BIN=$1; OUT=$2
"$BIN" $R/tiny $CFG $SAVE probe 160 90 > $R/tiny.log 2>&1 || fail "tiny probe failed"
"""


class FakeCtx:
    def __init__(self, repo, inventory=None):
        self.repo = Path(repo)
        self.inventory = inventory

    def path(self, spec, value):
        value = Path(str(value)).expanduser()
        return value if value.is_absolute() else Path(spec.get("_cwd") or self.repo) / value


class InferenceTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(prefix=".gpu-infer-", dir=REPO)
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)
        self.ctx = FakeCtx(self.root)

    def script(self, name, text):
        path = self.root / name
        path.write_text(text)
        return str(path)

    def spec(self, template, script, **extra):
        spec = json.loads(json.dumps(template))
        spec["argv"] = [script if a == "{script}" else a for a in spec["argv"]]
        spec.update(_cwd=str(self.root), cwd=str(self.root), **extra)
        return spec

    def git_tree(self, files):
        tree = self.root / "tree"
        for relative, text in files.items():
            (tree / relative).parent.mkdir(parents=True, exist_ok=True)
            (tree / relative).write_text(text)
        run = lambda *a: subprocess.run(["git", "-C", str(tree), *a], check=True, capture_output=True,  # noqa: E731
                                        text=True, timeout=30).stdout.strip()
        run("init", "-q")
        run("add", ".")
        run("-c", "user.name=t", "-c", "user.email=t@t", "commit", "-qm", "x")
        return tree, run("rev-parse", "HEAD")

    def test_the_freeze_jobs_are_flagged_and_lab_submit_says_so(self):
        wsj = self.spec(WSJ, self.script("run-tests.sh", WSJ_SCRIPT))
        note = apply_spec(wsj, self.ctx)
        self.assertTrue(wsj["gpu"])
        self.assertEqual(wsj["_gpu"]["source"], "inferred")
        self.assertIn("cargo test -p cubarium-gpu", wsj["_gpu"]["signals"])
        self.assertIn("gpu = true set by labd", note)
        live = self.spec(LIVE, self.script("run.sh", LIVE_SCRIPT))
        apply_spec(live, self.ctx)
        self.assertTrue(live["gpu"])
        self.assertIn("godot", live["_gpu"]["signals"])   # --headless is no opt-out: the renderer draws
        # The submit path prints the note and spools the flagged spec; stdout stays the job id.
        paths = base.Paths(self.root / "state", self.root / "cache", self.root / "runs", self.root / "missing.toml")
        out, err = io.StringIO(), io.StringIO()
        with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
            job_id = cli.submit_spec(self.spec(WSJ, self.script("run-tests2.sh", WSJ_SCRIPT)), paths)
        self.assertIn("gpu = true set by labd", err.getvalue())
        spooled = json.loads((paths.state / "incoming" / f"{job_id}.json").read_text())["spec"]
        self.assertTrue(spooled["gpu"])

    def test_a_binary_whose_source_uses_the_gpu_is_flagged_and_a_declared_flag_is_kept(self):
        tree, commit = self.git_tree({
            "crates/cubarium/examples/colony_fx_capture.rs":
                "use cubarium::sink::gpu::voxel::{VoxelGpuSink, VoxelGpuSinkOptions};\nfn main() {}\n",
            "crates/cubarium/examples/voxel_census.rs": "use cubarium_voxel::World;\nfn main() {}\n"})
        script = self.script("colony.sh", COLONY_SCRIPT)
        declared = self.spec(COLONY, script)
        declared["binary"].update(tree=str(tree), commit=commit)
        self.assertIsNone(apply_spec(declared, self.ctx))
        self.assertEqual((declared["gpu"], declared["_gpu"]["source"]), (True, "declared"))
        undeclared = self.spec(COLONY, script)
        undeclared.pop("gpu")
        undeclared["binary"].update(tree=str(tree), commit=commit)
        apply_spec(undeclared, self.ctx)
        self.assertTrue(undeclared.get("gpu"))
        census = self.spec(COLONY, script)
        census.pop("gpu")
        census["binary"].update(tree=str(tree), commit=commit, name="voxel_census", example="voxel_census")
        apply_spec(census, self.ctx)
        self.assertNotIn("gpu", census)

    def test_cpu_only_specs_stay_unflagged(self):
        cpu = [
            # the cargo-test kind's default suite, checks and builds of the GPU crate (compile only)
            dict(kind="cargo-test", repo=str(self.root),
                 command=["cargo", "nextest", "run", "--workspace", "--exclude", "cubarium-gpu"]),
            dict(kind="command", argv=["timeout", "270", "cargo", "check", "-p", "cubarium-gpu", "-p", "cubarium",
                                       "--features", "cubarium/rtx", "--all-targets"]),
            dict(kind="command", argv=["python3", "-c", 'import subprocess; commands=[["cargo","check","--workspace",'
                                       '"--all-targets"],["cargo","check","-p","cubarium-gpu","--all-targets"],'
                                       '["cargo","nextest","run","-p","cubarium-rules"]]']),
            dict(kind="command", argv=["git", "-C", str(self.root), "archive", "--format=tar", "-o",
                                       "{out}/source.tar", "HEAD"]),
            dict(kind="command", argv=["scripts/run-study.py", "--slot", "0", "--", "{bin}", "1", "seed=3",
                                       "gpu=off", "run={out}/run"]),
            dict(kind="command", argv=["bash", self.script("import.sh", "godot --headless --path game --import\n"
                                                           "# never run godot without --import here\n")]),
            dict(kind="command", argv=["bash", "-c", "cargo build --release -p cubarium --example godot_palette"]),
            # test runs that only compile (2026-12-05: these waited two hours on a held 5090 lane)
            dict(kind="command", argv=["cargo", "nextest", "run", "-p", "cubarium", "--release", "--no-run"]),
            dict(kind="command", argv=["cargo", "test", "-p", "cubarium-gpu", "--features", "rtx", "--no-run"]),
        ]
        for spec in cpu:
            spec.setdefault("_cwd", str(self.root))
            with self.subTest(spec=spec.get("argv") or spec.get("command")):
                self.assertEqual(spec_signals(spec, self.ctx), [])
                apply_spec(spec, self.ctx)
                self.assertNotIn("gpu", spec)

    def test_whole_workspace_test_runs_are_gpu(self):
        (self.root / "Cargo.toml").write_text('[workspace]\nmembers = ["crates/cubarium", "crates/cubarium-gpu"]\n')
        for command in (["cargo", "nextest", "run", "--workspace"], ["cargo", "test", "--all"], ["cargo", "test"],
                        ["cargo", "test", "-p", "cubarium-gpu", "--", "--no-run"],   # a test binary's argument
                        ["cargo", "nextest", "run", "-p", "cubarium", "--features", "rtx", "hosted"]):
            with self.subTest(command=command):
                spec = dict(kind="cargo-test", repo=str(self.root), command=command, _cwd=str(self.root))
                apply_spec(spec, self.ctx)
                self.assertTrue(spec.get("gpu"))
        # A bare `cargo test` inside a CPU crate is not.
        crate = self.root / "crates/rules"
        crate.mkdir(parents=True)
        (crate / "Cargo.toml").write_text('[package]\nname = "cubarium-rules"\n')
        self.assertEqual(spec_signals(dict(kind="cargo-test", repo=str(crate), command=["cargo", "test"]), self.ctx), [])

    def test_explicit_opt_out_is_kept_and_recorded(self):
        spec = self.spec(WSJ, self.script("opt.sh", WSJ_SCRIPT), gpu=False)
        note = apply_spec(spec, self.ctx)
        self.assertIs(spec["gpu"], False)
        self.assertEqual(spec["_gpu"]["source"], "opt-out")
        self.assertIn("cargo test -p cubarium-gpu", spec["_gpu"]["signals"])
        self.assertIn("gpu = false (declared)", note)

    def test_a_gpu_job_naming_only_gpu_less_hosts_is_refused(self):
        inventory = Inventory(dict(hosts=dict(desktop=dict(cpus=8), eidolon=dict(kind="ssh", cpus=24))))
        spec = dict(kind="command", argv=["cargo", "nextest", "run", "-p", "cubarium-gpu"], hosts=["eidolon"])
        with self.assertRaisesRegex(ValueError, "no GPU slot"):
            apply_spec(spec, FakeCtx(self.root, inventory))


class FakeKiller(base.FakeFreezer):
    """The fake freezer plus `kill` (what the guard calls), recording the grace it was given."""

    def kill(self, entries, grace_s):
        self.calls.append(("kill", [u for u, _ in entries], grace_s))
        for unit, _ in entries:
            self.frozen.discard(unit)


class FakeKernel:
    def __init__(self):
        self.lines = []

    def poll(self, now):
        lines, self.lines = self.lines, []
        return lines

    def state(self):
        return dict(state="watching", source="fake", error=None)

    def close(self):
        pass


class GuardCase(base.PreemptCase):
    def setUp(self):
        self.freezer = FakeKiller()
        super().setUp()
        self.kernel = FakeKernel()
        self.d.gpu.kernel = self.kernel

    def make_daemon(self):
        d = super().make_daemon()
        if hasattr(self, "kernel"):
            d.gpu.kernel = self.kernel
        return d

    def state(self, job, name):
        return self.row(job, name)["state"]

    def plan(self, job, *tasks):
        """Tasks through the daemon's own add_tasks (where every planned task is inferred)."""
        self.job(job)
        self.d.add_tasks(self.d.job(job), list(tasks))

    def kills(self):
        return [call for call in self.freezer.calls if call[0] == "kill"]


class GuardTests(GuardCase):
    def test_planned_gpu_tasks_are_flagged_and_share_the_card(self):
        # LAB-IDLE (2026-12-07): a flagged task asks for any card (gpu = true) and shares it under the
        # default VRAM budget; before, it held the 5090 alone ("one at a time").
        argv = ["cargo", "nextest", "run", "-p", "cubarium-gpu", "-j", "2"]
        self.plan("g1", Task(name="t", argv=argv, threads=2, est_h=0.2))
        self.plan("g2", Task(name="t", argv=argv, threads=2, est_h=0.2))
        self.plan("cpu", Task(name="t", argv=["cargo", "nextest", "run", "-p", "cubarium-rules"], threads=2))
        self.assertTrue(json.loads(self.row("g1", "t")["spec"])["gpu"])
        self.assertFalse(json.loads(self.row("cpu", "t")["spec"])["gpu"])
        free = subprocess.CompletedProcess([], 0, str(24 * 1024), "")
        with patch("labkit.gpuguard.subprocess.run", return_value=free):
            self.d.schedule()
        self.assertEqual(sorted(j for j, *_ in self.launched), ["cpu", "g1", "g2"])
        self.assertTrue(json.loads(self.row("g2", "t")["spec"])["gpu_share"])

    def test_an_explicit_opt_out_keeps_planned_tasks_unflagged(self):
        self.job("opt", gpu=False)
        self.d.add_tasks(self.d.job("opt"), [Task(name="t", argv=["nvidia-smi", "-L"])])
        self.assertFalse(json.loads(self.row("opt", "t")["spec"])["gpu"])

    def test_an_xid_line_is_a_note_and_stops_holds_or_delays_nothing(self):
        self.running("gjob", "render", 2, gpu=True)
        self.running("pjob", "paused", 1, gpu=True)
        self.d.pause_control("pause", "pjob/paused")
        self.running("cjob", "sim", 2)
        self.pending("next-cpu", "t", 1, preempt=False, l3=False)
        self.kernel.lines = ["kernel: usb 10-2.3: USB disconnect", XID_LINE]
        self.d.gpu.tick()
        self.assertEqual(self.kills(), [])
        self.assertEqual((self.state("gjob", "render"), self.state("pjob", "paused"), self.state("cjob", "sim")),
                         ("running", "running", "running"))
        self.assertEqual(self.d.gpu.holds(), {})
        fault = self.events("gpu-fault")
        self.assertEqual(len(fault), 1)
        self.assertEqual((fault[0]["host"], fault[0]["source"], fault[0]["held"]), ("desktop", "kernel", False))
        # The running GPU task ends; the next GPU task starts at once, fault or no fault.
        for job, name in (("gjob", "render"), ("pjob", "paused")):
            self.d.store.update("tasks", dict(job=job, name=name), state="done")
        self.pending("next-gpu", "t", 1, preempt=False, l3=False, gpu=True)
        self.d.schedule()
        self.assertEqual(sorted(j for j, *_ in self.launched), ["next-cpu", "next-gpu"])
        # A flood of the same fault is counted on one note, not a note per line.
        self.kernel.lines = [XID_LINE, XID_LINE]
        self.d.gpu.tick()
        self.assertEqual(len(self.events("gpu-fault")), 1)
        notes = self.d.store.kv_get(FAULTS_KEY)
        self.assertEqual((len(notes), notes[0]["repeats"]), (1, 2))

    def test_a_device_lost_line_in_a_gpu_tasks_log_is_a_note_and_the_task_runs_on(self):
        self.running("gjob", "render", 2, gpu=True)
        out = self.paths.runs / "gjob" / "render"
        lab = self.paths.runs / "gjob" / ".lab" / "render"
        out.mkdir(parents=True)
        lab.mkdir(parents=True)
        launch = dict(stdout=str(out / "stdout.log"), stderr=str(out / "stderr.log"))
        (lab / "launch.json").write_text(json.dumps(launch))
        self.d.gpu.launched("gjob", "render", launch, out)
        with open(out / "gpu.log", "a") as log:
            log.write("Error in Queue::submit: Validation Error\n  Caused by: Device is lost\n")
        self.d.gpu.tick()
        self.assertEqual(self.state("gjob", "render"), "running")   # it fails on its own exit code, if at all
        self.assertEqual(self.kills(), [])
        fault = self.events("gpu-fault")[0]
        self.assertEqual((fault["job"], fault["task"]), ("gjob", "render"))
        self.assertIn("gpu.log", fault["source"])
        self.assertEqual(self.d.gpu.holds(), {})

    def test_an_old_hold_is_cleared_at_start_and_lab_gpu_resume_is_a_harmless_no_op(self):
        # A hold an older labd left in the store (the 2026-12-05 ComfyUI fault).
        self.d.store.kv_set(HOLD_KEY, {"desktop": dict(at=self.d.clock(), source="kernel", line=XID_LINE,
                                                       job=None, task=None, repeats=0)})
        self.pending("next-gpu", "t", 1, preempt=False, l3=False, gpu=True)
        self.d.store.db.close()
        self.d = self.make_daemon()
        self.assertEqual(self.d.gpu.holds(), {})
        self.assertEqual(len(self.events("gpu-resumed")), 1)
        self.d.schedule()
        self.assertEqual([j for j, *_ in self.launched], ["next-gpu"])
        self.now[0] = time.time()   # `lab gpu status` notes the faults of the last day by the wall clock
        self.kernel.lines = [XID_LINE]
        self.d.gpu.tick()
        out = io.StringIO()
        argv = ["--state", str(self.paths.state), "--cache", str(self.paths.cache), "--runs", str(self.paths.runs),
                "--hosts", str(self.paths.hosts), "gpu"]
        with contextlib.redirect_stdout(out):
            self.assertEqual(cli.main([*argv, "status"]), 0)
        self.assertNotIn("HELD", out.getvalue())
        self.assertIn("note: GPU fault", out.getvalue())
        self.assertIn("NVRM: Xid", out.getvalue())
        for host in ([], ["desktop"]):
            with contextlib.redirect_stdout(io.StringIO()):
                self.assertEqual(cli.main([*argv, "resume", *host]), 0)
        self.d.controls()
        self.assertEqual(self.d.gpu.holds(), {})


class KernelSourceTests(unittest.TestCase):
    def test_an_unavailable_kernel_log_is_reported_and_retried(self):
        class Refused:
            name = "/dev/kmsg"

            def open(self):
                raise PermissionError("Operation not permitted")

        watch = KernelWatch(sources=[Refused], retry_s=60)
        self.assertEqual(watch.poll(100), [])
        self.assertEqual(watch.state()["state"], "unavailable")
        self.assertIn("Operation not permitted", watch.state()["error"])
        self.assertEqual(watch.poll(130), [])   # within the retry interval: not reopened
        self.assertEqual(KernelWatch("off").state()["state"], "off")

    def test_the_journal_follower_reads_new_lines_without_blocking(self):
        with tempfile.TemporaryDirectory(prefix=".gpu-journal-", dir=REPO) as temp:
            fake = Path(temp) / "journalctl"
            # The access probe (-n 1) prints one line; the follower (-f) prints an Xid and stays up.
            fake.write_text("#!/bin/sh\ncase \" $* \" in *' -f '*) echo 'kernel: NVRM: Xid (PCI:0000:01:00): 109';"
                            " exec sleep 30;; *) echo 'kernel: booted';; esac\n")
            fake.chmod(0o755)
            source = JournalSource([str(fake), "-k", "-f", "-n", "0"])
            source.open()
            try:
                # Wait (bounded) for the follower's line to be readable, then read without blocking.
                ready, _, _ = select.select([source.proc.stdout], [], [], 10)
                self.assertTrue(ready, "the follower printed nothing within 10 s")
                lines = source.read()
                self.assertEqual(lines, ["kernel: NVRM: Xid (PCI:0000:01:00): 109"])
                self.assertEqual(source.read(), [])   # nothing new: returns at once
            finally:
                source.close()


class TaskSignalTests(unittest.TestCase):
    def test_spawned_and_kind_planned_tasks_are_inferred_from_their_argv(self):
        ctx = FakeCtx(REPO)
        self.assertEqual(task_signals(Task(name="a", argv=["{input:binary:x}", "--sink", "gpu"]), ctx), ["--sink gpu"])
        self.assertEqual(task_signals(Task(name="b", argv=["voxel_specimens", "--gpu"]), ctx), ["--gpu"])
        self.assertEqual(task_signals(Task(name="c", argv=["blender", "-b", "x.blend", "-f", "1"]), ctx),
                         ["blender render"])
        self.assertEqual(task_signals(Task(name="d", argv=["blender", "-b", "x.blend", "--python", "export.py"]),
                                      ctx), [])
        self.assertEqual(task_signals(Task(name="e", argv=["{input:binary:y}", "1", "seed=3", "run={out}/run"]), ctx),
                         [])


if __name__ == "__main__":
    unittest.main()
