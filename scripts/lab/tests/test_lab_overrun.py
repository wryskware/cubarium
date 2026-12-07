"""LAB-OVERRUN (2026-12-07): labd notices a running task that has overrun, gone idle or already failed a
test, says so in `lab status` and `lab wait`, and refuses checks that would hold a card for hours.
Expectations come from the brief (/build/scratch/lab-overrun/brief.md), not from the code's output:

- `overrun` once per [lab] overrun_factors level past the expected time (learned high, else est_h), never
  before overrun_min_min, never repeated after a restart;
- `idle` per [lab] idle_after_min level: "cpu" when the task's unit used under idle_cpu_fraction of one
  core, "gpu" when an exclusive holder's card read under 5 % throughout; a figure labd does not have (a
  remote task's CPU, an unreadable card) gives no event; a streak that ends starts its levels again;
- `test-failed` once for a cargo-test whose log shows a failed test while it runs (an earlier attempt's
  text does not count);
- `lab status` shows the marks, `--json` carries ran_s, overrun_level, idle_s, test_failed;
- `lab wait --job` returns on each (exit 3) unless --ignore-stuck;
- an idle exclusive cargo-test holder on the 5090 is joined by shared work (LAB-IDLE covers it);
- `lab submit` refuses a whole-workspace suite asking for a card, and a long cargo-test holding one.

Fakes at the boundaries only: the in-use probe's readings (GpuGuard.record_use is fed the probe's JSON),
the unit CPU times the daemon reads from cgroups (Daemon.unit_cpu), the learner's estimate where a
learned bound is the point.
"""

import contextlib
import io
import json
import time
from unittest.mock import patch

import test_any_card as anycard
import test_lab_gate as gate
import test_lab_idle as idle
from labkit import cli
from labkit.learn import Estimate

MIN = 60
CORE_USEC = 1_000_000   # one core-second


class RunCase(anycard.AnyCardCase):
    def setUp(self):
        super().setUp()
        self.d.inv.lab.update(overrun_factors=[2, 5], overrun_min_min=20, idle_after_min=[15, 60],
                              idle_cpu_fraction=0.05)
        self.cpu = {}

    def later(self, minutes, step=1.0, cpu=None, util=None):
        """`minutes` of daemon time in steps: each step the units in `cpu` (unit -> cores) use that CPU,
        the desktop's card reads `util` % (None: no reading), and labd runs a pass."""
        for _ in range(int(round(minutes / step))):
            self.now[0] += step * MIN
            for unit, cores in (cpu or {}).items():
                self.cpu[unit] = self.cpu.get(unit, 0) + cores * step * MIN * CORE_USEC
            if cpu is not None:
                self.d.unit_cpu = (self.now[0], dict(self.cpu))
            if util is not None:
                self.reading(util)
            self.d.schedule()

    def reading(self, util):
        line = f"0, 00000000:01:00.0, {util}, 1000, 32607\n1, 00000000:03:00.0, 0, 400, 16303\n"
        self.d.gpu.record_use(self.desktop, dict(gpus=line, pmon=anycard.PMON_HEAD, ours=[], error=None), self.now[0])

    def alarms(self, name, job=None):
        return [e for e in self.events(name) if job is None or e["job"] == job]


class OverrunTests(RunCase):
    def test_each_factor_of_est_h_raises_one_overrun_and_a_restart_repeats_none(self):
        self.running("long", "t", 1, est_h=0.25)
        self.later(29)
        self.assertEqual(self.alarms("overrun"), [])
        self.later(2)        # 31 min: past 2 x 15 min
        event, = self.alarms("overrun")
        self.assertEqual((event["job"], event["task"], event["host"], event["level"], event["basis"]),
                         ("long", "t", "desktop", 1, "est_h"))
        self.assertEqual(event["expected_s"], 15 * MIN)
        self.assertGreaterEqual(event["ran_s"], 30 * MIN)
        self.d = self.make_daemon()   # restart: level 1 is kept
        self.later(30)       # 61 min
        self.assertEqual([e["level"] for e in self.alarms("overrun")], [1])
        self.later(15)       # 76 min: past 5 x 15 min
        self.assertEqual([e["level"] for e in self.alarms("overrun")], [1, 2])
        self.later(60)
        self.assertEqual(len(self.alarms("overrun")), 2)

    def test_never_before_the_minimum_running_time(self):
        self.running("short", "t", 1, est_h=0.05)   # 3 min: both factors crossed long before 20 min
        self.later(19)
        self.assertEqual(self.alarms("overrun"), [])
        self.later(2)
        self.assertEqual([e["level"] for e in self.alarms("overrun")], [1, 2])

    def test_the_learned_high_bound_is_the_expected_time_where_labd_has_one(self):
        self.running("learned", "t", 1, est_h=2)   # est_h alone would wait 4 h
        with patch("labkit.runwatch.for_task_row", return_value=Estimate(overrun_h=0.25)):
            self.later(31)
        event, = self.alarms("overrun")
        self.assertEqual((event["basis"], event["expected_s"]), ("learned high", 15 * MIN))

    def test_a_failing_check_is_logged_and_never_stops_the_pass_or_the_other_checks(self):
        self.running("odd", "t", 1, est_h=0.25)
        self.pending("next", "t", 1, preempt=False, l3=False)
        with patch("labkit.runwatch.for_task_row", side_effect=RuntimeError("bad estimate")) as estimate:
            self.later(21, cpu={"u-odd-t": 0.0})
        self.assertTrue(estimate.called)
        self.assertEqual(self.state("next", "t"), "running")      # the pass went on
        self.assertEqual([e["what"] for e in self.alarms("idle", "odd")], ["cpu"])   # the other check ran

    def test_a_task_with_nothing_expected_raises_none(self):
        self.running("open", "t", 1)
        self.later(300, step=10)
        self.assertEqual(self.alarms("overrun"), [])


class IdleTests(RunCase):
    def test_a_local_task_using_no_cpu_is_idle_per_threshold_and_a_busy_spell_restarts_it(self):
        self.running("quiet", "t", 1, est_h=10)
        unit = "u-quiet-t"
        self.later(14, cpu={unit: 0.01})
        self.assertEqual(self.alarms("idle"), [])
        self.later(3, cpu={unit: 0.01})
        event, = self.alarms("idle")
        self.assertEqual((event["what"], event["level"], event["host"]), ("cpu", 1, "desktop"))
        self.assertGreaterEqual(event["idle_s"], 15 * MIN)
        self.later(5, cpu={unit: 2.0})      # working again: the streak ends
        self.later(10, cpu={unit: 0.01})
        self.assertEqual(len(self.alarms("idle")), 1)
        self.later(7, cpu={unit: 0.01})     # a new streak of 15 min: level 1 again
        self.assertEqual([e["level"] for e in self.alarms("idle")], [1, 1])

    def test_a_busy_task_and_a_task_whose_cpu_labd_does_not_have_raise_nothing(self):
        self.running("busy", "t", 1, est_h=10)
        self.running("remote", "t", 1, est_h=10)
        self.d.store.update("tasks", dict(job="remote", name="t"), host="vesper")
        self.running("unread", "t", 1, est_h=10)   # its unit is in no reading
        self.later(70, step=2, cpu={"u-busy-t": 1.0, "u-remote-t": 0.0})
        self.assertEqual(self.alarms("idle"), [])

    def test_an_exclusive_holder_whose_card_reads_idle_raises_gpu_idle(self):
        self.running("holder", "t", 4, gpu="5090", est_h=10)
        self.later(14, step=0.5, util=0)
        self.assertEqual(self.alarms("idle"), [])
        self.later(2, step=0.5, util=0)
        event, = self.alarms("idle")
        self.assertEqual((event["job"], event["what"], event["level"]), ("holder", "gpu", 1))
        self.later(46, step=0.5, util=0)
        self.assertEqual([e["level"] for e in self.alarms("idle")], [1, 2])

    def test_a_used_card_a_shared_task_and_an_unreadable_card_raise_no_gpu_idle(self):
        self.running("used", "t", 4, gpu="5090", est_h=10)
        self.later(20, step=0.5, util=60)
        self.assertEqual(self.alarms("idle"), [])
        self.end("used", "t")
        self.running("shared", "t", 1, gpu="5090", gpu_share=True, vram_gb=2, est_h=10)
        self.later(20, step=0.5, util=0)
        self.assertEqual(self.alarms("idle"), [])
        self.end("shared", "t")
        self.running("blind", "t", 4, gpu="5090", est_h=10)
        self.later(20, step=0.5, util="[N/A]")
        self.assertEqual(self.alarms("idle"), [])

    def test_a_short_spell_of_card_use_restarts_the_gpu_streak(self):
        self.running("holder", "t", 4, gpu="5090", est_h=10)
        self.later(10, step=0.5, util=0)
        self.later(0.5, step=0.5, util=80)
        self.later(10, step=0.5, util=0)
        self.assertEqual(self.alarms("idle"), [])
        self.later(6, step=0.5, util=0)
        self.assertEqual(len(self.alarms("idle")), 1)


class TestFailedTests(RunCase):
    def log(self, job, *lines, name="stderr.log"):
        out = self.paths.runs / job / "test"
        out.mkdir(parents=True, exist_ok=True)
        with (out / name).open("a") as stream:
            stream.write("".join(line + "\n" for line in lines))

    def test_the_first_failed_test_is_reported_once_and_an_earlier_attempt_does_not_count(self):
        self.log("suite", "        FAIL [   2.000s] cubarium::old_attempt")   # a previous attempt's text
        self.running("suite", "test", 4, kind="cargo-test", est_h=1)
        self.later(1)
        self.log("suite", "        PASS [   0.100s] cubarium::a", "        PASS [   0.200s] cubarium::b")
        self.later(1)
        self.assertEqual(self.alarms("test-failed"), [])
        self.log("suite", "        FAIL [   1.500s] cubarium::render::sky_band")
        self.later(1)
        event, = self.alarms("test-failed")
        self.assertEqual((event["job"], event["task"]), ("suite", "test"))
        self.assertIn("cubarium::render::sky_band", event["first"])
        self.log("suite", "test cubarium::other ... FAILED", name="stdout.log")
        self.later(2)
        self.d = self.make_daemon()
        self.later(2)
        self.assertEqual(len(self.alarms("test-failed")), 1)

    def test_libtest_failures_count_and_other_kinds_are_not_read(self):
        self.running("lib", "test", 4, kind="cargo-test", est_h=1)
        self.running("cmd", "test", 1, est_h=1)
        self.later(1)
        self.log("lib", "test water::tests::flow ... FAILED", name="stdout.log")
        self.log("cmd", "        FAIL [   1.500s] not::a::cargo_test")
        self.later(1)
        event, = self.alarms("test-failed")
        self.assertEqual(event["job"], "lib")
        self.assertIn("water::tests::flow", event["first"])


class StatusTests(RunCase):
    def lab(self, *argv):
        out = io.StringIO()
        args = ["--state", str(self.paths.state), "--cache", str(self.paths.cache), "--runs", str(self.paths.runs),
                "--hosts", str(self.paths.hosts), *argv]
        with contextlib.redirect_stdout(out), contextlib.redirect_stderr(io.StringIO()):
            self.assertEqual(cli.main(args), 0)
        return out.getvalue()

    def test_status_shows_the_marks_and_json_carries_them(self):
        self.now[0] = time.time() - 2 * 3600   # `lab status` reads the wall clock
        self.running("holder", "test", 4, gpu="5090", kind="cargo-test", est_h=0.25)
        self.running("calm", "t", 1, est_h=10)
        self.later(1)
        (self.paths.runs / "holder" / "test").mkdir(parents=True, exist_ok=True)
        (self.paths.runs / "holder" / "test" / "stderr.log").write_text("        FAIL [ 1.0s] a::b\n")
        self.later(40, step=0.5, util=0)
        text = self.lab("status")
        line = next(l for l in text.splitlines() if "holder/test" in l)
        self.assertIn("overrun level 1", line)
        self.assertRegex(line, r"idle \d+ min \(gpu\)")
        self.assertIn("a::b", line)
        rows = {r["id"]: r for r in json.loads(self.lab("status", "--json"))}
        holder, = rows["holder"]["tasks"]
        self.assertEqual(holder["overrun_level"], 1)
        self.assertGreaterEqual(holder["idle_s"], 15 * MIN)
        self.assertIn("a::b", holder["test_failed"])
        self.assertGreaterEqual(holder["ran_s"], 40 * MIN)
        calm, = rows["calm"]["tasks"]
        self.assertEqual((calm["overrun_level"], calm["idle_s"], calm["test_failed"]), (None, None, None))
        self.assertGreaterEqual(calm["ran_s"], 40 * MIN)


class WaitTests(gate.GateCase):
    def event(self, **record):
        record.setdefault("t", time.time() + 1)
        with self.paths.events.open("a") as stream:
            stream.write(json.dumps(record) + "\n")

    def test_overrun_idle_and_test_failed_wake_the_waiter_unless_ignored(self):
        for index, record in enumerate((dict(event="overrun", ran_s=1800, expected_s=900, level=1, basis="est_h"),
                                        dict(event="idle", idle_s=900, level=1, what="gpu"),
                                        dict(event="test-failed", first="FAIL a::b"))):
            with self.subTest(event=record["event"]):
                job = f"1207-00000{index}-suite-aaaa"
                self.job(job)
                self.event(job=job, task="test", **record)
                code, out, _ = self.lab("wait", "--job", job, "--interval", "0.01", "--timeout", "2")
                self.assertEqual(code, cli.WAIT_STUCK)
                self.assertEqual(json.loads(out)["event"], record["event"])
                code, _, _ = self.lab("wait", "--job", job, "--ignore-stuck", "--interval", "0.01", "--timeout", "0.2")
                self.assertEqual(code, 124)


class GateTests(gate.GateCase):
    def test_a_whole_workspace_suite_asking_for_a_card_is_refused_with_the_split_as_the_fix(self):
        for argv in (["cargo", "nextest", "run", "--workspace", "--no-fail-fast"], ["cargo", "test"],
                     ["bash", "-c", "cargo build && cargo nextest run --all"]):
            with self.subTest(argv=argv):
                code, _, err = self.submit(argv=argv, gpu=True, confine="allow", why="the repo checkout")
                self.assertEqual(code, 1)
                self.assertIn("whole workspace", err)
                self.assertIn("-p", err)
                self.assertIn("merge-checks/submit.py", err)
        self.assertEqual(self.spooled(), [])

    def test_device_tests_limited_with_p_and_suites_with_no_card_pass(self):
        for spec in (dict(argv=["cargo", "nextest", "run", "-p", "cubarium-gpu", "--lib", "--tests"], gpu=True),
                     dict(argv=["cargo", "nextest", "run", "--workspace", "--exclude", "cubarium-gpu"], gpu=False),
                     dict(argv=["cargo", "test", "--workspace", "--no-run"], gpu=True)):
            with self.subTest(spec=spec):
                # Allowed on one host: a command job's repo cwd ties it home (another rule, not this one).
                code, _, err = self.submit(**spec, confine="allow", why="the repo checkout")
                self.assertEqual(code, 0, err)

    def test_a_long_cargo_test_holding_a_card_is_refused_unless_allowed(self):
        base = dict(kind="cargo-test", commit="HEAD", command=["cargo", "nextest", "run", "-p", "cubarium-gpu"],
                    gpu=True, threads=4, mem_gb=4)
        code, _, err = self.submit(**base, est_h=2)
        self.assertEqual(code, 1)
        self.assertIn("gpu_check_max_h", err)
        code, _, err = self.submit(**base, est_h=0.5)
        self.assertEqual(code, 0, err)
        code, _, err = self.submit(**base, est_h=2, confine="allow", why="a soak of the device tests")
        self.assertEqual(code, 0, err)
        code, _, err = self.submit(**dict(base, gpu=False, command=["cargo", "nextest", "run", "-p", "cubarium-rules"]),
                                   est_h=2)
        self.assertEqual(code, 0, err)


class IdleHolderJoinTests(idle.IdleCase):
    def test_an_exclusive_cargo_test_holder_at_zero_percent_is_joined_by_shared_work(self):
        # The 2026-12-07 case: a whole-workspace nextest run (gpu = true, threads 4, est_h 2) holding the
        # 5090 alone with the card at 0 % while it crawled through slow tests.
        self.running("merge-suite", "test", 4, gpu=True, gpu_share=False, kind="cargo-test", est_h=2)
        self.d.gpu.sample_holder.return_value = (0.0, 0.3)
        self.shared("waiter")
        self.watch(5)
        self.d.schedule()
        self.assertEqual(self.state("waiter", "t"), "running")
        self.assertEqual(self.state("merge-suite", "test"), "running")
        self.assertFalse(self.kills())
