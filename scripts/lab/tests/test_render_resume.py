"""Resuming a nextest suite a VRAM watchdog stopped (LAB-UNBLOCK, 2026-12-06): the render suite was cut
off twice in a day when ComfyUI filled the 5090. Expectations from the brief: `lab revive` of such a job
reruns only the tests that did not pass (failed or never finished), on whichever lane is open; a real
test failure is not revived; any other command runs whole.

The PASS/FAIL lines below are nextest's own format (copied from a real run's log); nextest itself is
not run here (it was checked by hand on a CPU crate: 95 tests, 92 left out by the profile, 3 ran).
"""

import json
from pathlib import Path
import tempfile
import unittest

import test_preempt as base
from labkit.core import Task
from labkit.kinds.cargo_test import resume_skip
from labkit.snaprun import RESUME_PROFILE, decode_skip, passed_tests, resume_command

LOG = """\
    Starting 6 tests across 3 binaries (1113 tests skipped)
        PASS [   5.989s] (1/6) cubarium-gpu wgpu_backend::render_core::core_tests::far_split::grows
        SLOW [>  2.000s] (─────────) cubarium-gpu wgpu_backend::render_core::core_tests::far_split::slow_one
        PASS [   6.216s] (2/6) cubarium-gpu wgpu_backend::render_core::core_tests::far_split::slow_one
        FAIL [   0.226s] (3/6) cubarium sink::gpu::voxel::hosted::fallback_period_coalescing
  stdout ───
    test sink::gpu::voxel::hosted::fallback_period_coalescing ... FAILED
        PASS [   1.000s] (4/6) cubarium::it hosted::frame
"""
COMMAND = ["cargo", "nextest", "run", "-p", "cubarium-gpu", "-p", "cubarium", "--lib", "--tests",
           "--no-fail-fast", "-E", "package(cubarium-gpu)"]


class ResumeCommandTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(prefix=".resume-", dir=base.REPO)
        self.addCleanup(self.temp.cleanup)
        self.dir = Path(self.temp.name)

    def test_only_pass_lines_count_and_each_binary_keeps_its_names(self):
        self.assertEqual(passed_tests(LOG), {
            "cubarium-gpu": ["wgpu_backend::render_core::core_tests::far_split::grows",
                             "wgpu_backend::render_core::core_tests::far_split::slow_one"],
            "cubarium::it": ["hosted::frame"]})

    def test_the_resumed_command_keeps_the_runs_own_arguments_and_adds_the_leaving_out_profile(self):
        config = self.dir / "resume.toml"
        command = resume_command(COMMAND, passed_tests(LOG), config)
        self.assertEqual(command[:7], ["cargo", "nextest", "run", "--tool-config-file",
                                       f"labd-resume:{config.resolve()}", "--profile", RESUME_PROFILE])
        self.assertEqual(command[7:], COMMAND[3:])
        text = config.read_text()
        self.assertIn(f"[profile.{RESUME_PROFILE}]", text)
        self.assertIn("binary_id(=cubarium-gpu) & (test(=wgpu_backend::render_core::core_tests::far_split::grows)"
                      " | test(=wgpu_backend::render_core::core_tests::far_split::slow_one))", text)
        self.assertIn("binary_id(=cubarium::it) & (test(=hosted::frame))", text)
        self.assertNotIn("fallback_period_coalescing", text)   # it failed: it runs again
        self.assertNotIn("inherits", text)

    def test_a_named_nextest_profile_is_inherited_not_dropped(self):
        config = self.dir / "resume.toml"
        command = resume_command([*COMMAND[:3], "--profile", "ci", *COMMAND[3:]], passed_tests(LOG), config)
        self.assertEqual(command.count("--profile"), 1)
        self.assertNotIn("ci", command)
        self.assertIn('inherits = "ci"', config.read_text())

    def test_other_commands_and_an_empty_pass_list_run_whole(self):
        config = self.dir / "resume.toml"
        check = ["cargo", "check", "--workspace"]
        self.assertEqual(resume_command(check, passed_tests(LOG), config), check)
        self.assertEqual(resume_command(COMMAND, {}, config), COMMAND)
        self.assertFalse(config.exists())

    def test_a_suites_worth_of_names_stays_far_below_the_one_argument_limit(self):
        # ~1,200 passes (the 2026-12-05 vesper run passed 1,177): the argv carries them compressed.
        names = {"cubarium-gpu": [f"wgpu_backend::render_core::core_tests::case_{i:04}_draws_the_picture"
                                  for i in range(1200)]}
        task = cargo_task()
        out = self.dir / "test"
        out.mkdir()
        (out / "stderr.log").write_text("\n".join(f"        PASS [   1.000s] ({i}/2000) cubarium-gpu {n}"
                                                  for i, n in enumerate(names["cubarium-gpu"])))
        self.assertEqual(resume_skip(task, out), 1200)
        blob = task.argv[task.argv.index("--resume-skip") + 1]
        self.assertLess(len(blob), 128 * 1024)
        self.assertEqual(decode_skip(blob), names)


def cargo_task(command=COMMAND):
    argv = ["python3", "snaprun.py", "--commit", "abc", "--out", "{out}", "--", *command]
    remote = ["{python}", "{lab}/snaprun.py", "--commit", "abc", "--out", "{out}", "--", *command]
    return Task(name="test", argv=argv, remote_argv=remote, threads=8, mem_gb=8, gpu="5090", gpu_share=True,
                vram_gb=4, meta=dict(kind="cargo-test"))


class ResumeSkipTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(prefix=".resume-", dir=base.REPO)
        self.addCleanup(self.temp.cleanup)
        self.out = Path(self.temp.name) / "test"
        self.out.mkdir()
        (self.out / "stderr.log").write_text(LOG)

    def test_both_argvs_get_the_skip_before_the_command_and_a_second_revive_counts_the_whole_log(self):
        task = cargo_task()
        self.assertEqual(resume_skip(task, self.out), 3)
        for argv in (task.argv, task.remote_argv):
            at = argv.index("--")
            self.assertEqual(argv[at - 2], "--resume-skip")
            self.assertEqual(argv[at + 1:], COMMAND)
        # The second attempt passed the failed test too (its lines are appended to the same log).
        with open(self.out / "stderr.log", "a") as log:
            log.write("        PASS [   0.300s] (1/2) cubarium sink::gpu::voxel::hosted::fallback_period_coalescing\n")
        self.assertEqual(resume_skip(task, self.out), 4)
        self.assertEqual(task.argv.count("--resume-skip"), 1)

    def test_not_a_nextest_suite_or_not_cargo_test_runs_whole(self):
        for task in (cargo_task(["cargo", "test", "-p", "cubarium"]),
                     Task(name="t", argv=["bash", "x.sh"], meta=dict(kind="command"))):
            before = list(task.argv)
            self.assertEqual(resume_skip(task, self.out), 0)
            self.assertEqual(task.argv, before)


class ReviveTests(base.PreemptCase):
    def stopped(self, job, reason, kind="cargo-test"):
        task = cargo_task()
        self.job(job, kind=kind)
        self.d.store.x("UPDATE jobs SET state='aborted' WHERE id=?", job)
        self.d.store.x("INSERT INTO tasks(job,name,seq,state,spec,host,reason) VALUES(?,?,?,?,?,?,?)",
                       job, "test", 0, "failed", json.dumps(task.to_dict()), "desktop", reason)
        out = self.paths.runs / job / "test"
        out.mkdir(parents=True)
        (out / "stderr.log").write_text(LOG)

    def test_a_watchdog_stopped_suite_revives_without_its_passed_tests(self):
        self.stopped("render", "5090 VRAM watchdog: 0.66 GiB free, below 1.5 GiB safety floor")
        self.d.revive("render")
        row = self.row("render", "test")
        self.assertEqual(row["state"], "pending")
        self.assertIn("VRAM watchdog stop): 3 tests that passed are left out", row["reason"])
        spec = json.loads(row["spec"])
        self.assertIn("--resume-skip", spec["argv"])
        self.assertIn("--resume-skip", spec["remote_argv"])
        self.assertEqual(self.d.store.one("SELECT state FROM jobs WHERE id='render'")["state"], "running")

    def test_a_real_test_failure_is_not_revived(self):
        self.stopped("render", "exit 100")
        with self.assertRaisesRegex(ValueError, "no lost, skipped"):
            self.d.revive("render")
        self.assertEqual(self.row("render", "test")["state"], "failed")
