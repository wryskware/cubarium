"""LAB-OVERRUN, independent test pass (2026-12-07). Expectations come from the brief
(/build/scratch/lab-overrun/brief.md, items 1 to 5), not from the implementation's output:

- `overrun` once per [lab] overrun_factors level crossed past the expected time (est_h here), with the
  brief's fields, never before [lab] overrun_min_min, none repeated later or after a daemon restart; a task
  within its expected time gets none;
- `idle` "cpu" once per [lab] idle_after_min level while a local task's CPU time advances under
  [lab] idle_cpu_fraction of a core; none for a busy, paused or unmeasured task (no guesses);
- `idle` "gpu" for a task holding its card alone while the card reads under 5 %; none for a shared task
  or a busy card;
- `test-failed` once, with the first failing line, for a running cargo-test whose log shows a failed test;
  only the new tail of the log is read each pass, bounded;
- one task's broken bookkeeping (garbled live JSON, an unreadable log) stops neither the pass nor the
  other tasks' events;
- an idle exclusive cargo-test holder is joined by shared work; a timing holder never is;
- `lab wait --job` returns exit 3 on each alarm for its own job only, unless --ignore-stuck;
- `lab submit` refuses a whole-workspace suite asking for a card (naming the split) and a cargo-test
  holding a card longer than [lab] gpu_check_max_h unless allowed with a why or a timing.

Every threshold is passed explicitly; time moves only through the fixtures' clock; throwaway state.
Fakes at the boundaries only: the unit CPU times the daemon reads from cgroups (Daemon.unit_cpu), the in-use
probe's card readings (GpuGuard.record_use), the holder's own pmon reading (GpuGuard.sample_holder).
"""

import builtins
import contextlib
import io
import json
import os
import pathlib
import time
from unittest.mock import patch

import test_any_card as anycard
import test_lab_gate as gate
import test_lab_idle as idle
from labkit import cli

MIN = 60
CORE_USEC = 1_000_000   # one core-second in cgroup usage_usec


class WatchCase(anycard.AnyCardCase):
    """A daemon with explicit run-watch thresholds, driven minute by minute through the fixture clock."""

    def setUp(self):
        # Deliberately not the defaults (2, 5 / 20 / 15, 60 / 0.05): a hard-coded default fails here.
        self.settings = dict(overrun_factors=[2, 3], overrun_min_min=20, idle_after_min=[10, 30],
                             idle_cpu_fraction=0.1)
        super().setUp()
        self.cpu = {}

    def make_daemon(self):
        d = super().make_daemon()   # a restart reads the same [lab] table again
        d.inv.lab.update(self.settings)
        return d

    def configure(self, **settings):
        self.settings.update(settings)
        self.d.inv.lab.update(settings)

    def later(self, minutes, cpu=None, util=None, step=1.0):
        """`minutes` of daemon time; each step the units in `cpu` (unit -> cores) use that CPU, the
        desktop's 5090 reads `util` % (None: no reading), then one schedule pass."""
        for _ in range(int(round(minutes / step))):
            self.now[0] += step * MIN
            if cpu is not None:
                for unit, cores in cpu.items():
                    self.cpu[unit] = self.cpu.get(unit, 0) + int(cores * step * MIN * CORE_USEC)
                self.d.unit_cpu = (self.now[0], dict(self.cpu))
            if util is not None:
                line = f"0, 00000000:01:00.0, {util}, 1000, 32607\n1, 00000000:03:00.0, 0, 400, 16303\n"
                self.d.gpu.record_use(self.desktop, dict(gpus=line, pmon=anycard.PMON_HEAD, ours=[], error=None),
                                      self.now[0])
            self.d.schedule()

    def alarms(self, name, job=None):
        return [e for e in self.events(name) if job is None or e["job"] == job]

    def log(self, job, *lines, name="stderr.log", task="test"):
        folder = self.paths.runs / job / task
        folder.mkdir(parents=True, exist_ok=True)
        with (folder / name).open("a") as stream:
            stream.write("".join(line + "\n" for line in lines))
        return folder / name


class OverrunTests(WatchCase):
    def test_one_overrun_per_factor_with_the_briefs_fields_none_repeated_even_after_a_restart(self):
        self.running("late", "t", 1, est_h=0.25)     # expected 15 min: factors 2, 3 -> 30, 45 min
        self.running("ontime", "t", 1, est_h=10)     # never past its expected time here
        self.later(28)
        self.assertEqual(self.alarms("overrun"), [], "past the minimum but within 2 x expected: no event")
        self.later(3)                                # 31 min
        event, = self.alarms("overrun")
        self.assertEqual({k: event[k] for k in ("job", "task", "host", "level", "basis", "expected_s")},
                         dict(job="late", task="t", host="desktop", level=1, basis="est_h", expected_s=15 * MIN))
        self.assertGreaterEqual(event["ran_s"], 30 * MIN)
        self.assertLessEqual(event["ran_s"], 31 * MIN, "written on the first pass past the factor")
        self.later(10)                               # 41 min: between the factors
        self.assertEqual(len(self.alarms("overrun")), 1)
        self.d = self.make_daemon()                  # restart over the same state
        self.later(5)                                # 46 min: past 3 x 15
        self.assertEqual([e["level"] for e in self.alarms("overrun")], [1, 2])
        self.d = self.make_daemon()
        self.later(120, step=5)                      # no third factor: nothing more, ever
        self.assertEqual([(e["job"], e["level"]) for e in self.alarms("overrun")], [("late", 1), ("late", 2)])

    def test_the_minimum_running_time_holds_back_a_level_without_swallowing_the_next(self):
        self.configure(overrun_factors=[2, 5], overrun_min_min=30)
        self.running("small", "t", 1, est_h=0.2)     # expected 12 min: 2x = 24 min, 5x = 60 min
        self.later(29)
        self.assertEqual(self.alarms("overrun"), [], "24 min passed but the minimum is 30")
        self.later(2)
        self.assertEqual([e["level"] for e in self.alarms("overrun")], [1], "only 2 x is crossed at 31 min")
        self.later(30)
        self.assertEqual([e["level"] for e in self.alarms("overrun")], [1, 2])


class CpuIdleTests(WatchCase):
    def test_a_task_whose_cpu_stops_advancing_gets_one_event_per_duration_and_a_busy_one_none(self):
        self.running("light", "t", 1, est_h=10)      # 0.05 core: under the 0.1 fraction
        self.running("busy", "t", 1, est_h=10)       # 0.5 core: working
        use = {"u-light-t": 0.05, "u-busy-t": 0.5}
        self.later(8, cpu=use)
        self.assertEqual(self.alarms("idle"), [])
        self.later(5, cpu=use)                       # 13 min: past 10
        event, = self.alarms("idle")
        self.assertEqual((event["job"], event["task"], event["host"], event["what"], event["level"]),
                         ("light", "t", "desktop", "cpu", 1))
        self.assertGreaterEqual(event["idle_s"], 10 * MIN)
        self.later(20, cpu=use)                      # 33 min: past 30
        self.later(30, cpu=use)
        self.assertEqual([(e["job"], e["level"]) for e in self.alarms("idle")], [("light", 1), ("light", 2)])

    def test_a_paused_task_gets_no_cpu_idle_event(self):
        self.running("held", "t", 1, est_h=10)
        self.d.preempt.pause(self.row("held", "t"))  # frozen by `lab pause`: of course it uses no CPU
        self.later(40, cpu={"u-held-t": 0.0})
        self.assertEqual(self.alarms("idle"), [])

    def test_no_cpu_figure_or_a_stale_one_writes_no_event(self):
        self.running("blind", "t", 1, est_h=10)
        self.later(40)                               # labd has no unit CPU reading at all
        self.assertEqual(self.alarms("idle"), [])
        self.running("stale", "t", 1, est_h=10)
        self.d.unit_cpu = (self.now[0], {"u-stale-t": 0, "u-blind-t": 0})   # one reading, then none: a stopped sampler
        self.later(40)
        self.assertEqual(self.alarms("idle"), [], "a reading that stopped coming is no figure, not zero use")


class GpuIdleTests(WatchCase):
    def test_an_exclusive_holder_on_an_idle_card_gets_gpu_idle_and_shared_tasks_or_a_busy_card_none(self):
        self.running("shared", "t", 1, gpu="5090", gpu_share=True, vram_gb=2, est_h=10)
        self.later(20, util=0, step=0.5)
        self.assertEqual(self.alarms("idle"), [], "a shared task does not hold the card")
        self.end("shared", "t")
        self.running("used", "t", 4, gpu="5090", est_h=10)
        self.later(20, util=40, step=0.5)
        self.assertEqual(self.alarms("idle"), [], "a card in use is not idle")
        self.end("used", "t")
        self.running("holder", "t", 4, gpu="5090", est_h=10)
        self.later(9, util=0, step=0.5)
        self.assertEqual(self.alarms("idle"), [])
        self.later(2, util=0, step=0.5)              # 11 min of an idle card while it held it
        event, = self.alarms("idle")
        self.assertEqual((event["job"], event["host"], event["what"], event["level"]), ("holder", "desktop", "gpu", 1))
        self.assertGreaterEqual(event["idle_s"], 10 * MIN)
        self.assertLess(event["idle_s"], 12 * MIN, "the streak starts when the holder started, not at the card's")
        self.later(20, util=0, step=0.5)
        self.assertEqual([e["level"] for e in self.alarms("idle", "holder")], [1, 2])

    def test_a_timing_holding_its_card_alone_is_judged_like_any_exclusive_holder(self):
        # Brief item 1 says "a task holding a card exclusively", no exception for timings (item 2 only keeps
        # shared work off them); an idle card under a timing is still a held, idle card.
        self.running("bench", "run-timing", 4, gpu="5090", est_h=10, meta=dict(timing_for="run"))
        self.later(12, util=0, step=0.5)
        self.assertEqual([(e["job"], e["what"]) for e in self.alarms("idle")], [("bench", "gpu")])


class TestFailedTests(WatchCase):
    PASSING = ("    Starting 5 tests across 2 binaries",
               "        PASS [   0.100s] cubarium-rules water::tests::fails_when_dry_is_handled",
               "test water::tests::flow ... ok",
               "test result: ok. 5 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out",
               "     Summary [   1.000s] 5 tests run: 5 passed, 0 skipped")

    def test_written_once_with_the_first_failing_line_and_not_for_passing_output(self):
        self.running("suite", "test", 4, kind="cargo-test", est_h=10)
        self.later(1)
        self.log("suite", *self.PASSING)
        self.later(2)
        self.assertEqual(self.alarms("test-failed"), [], "'0 failed' and a test named fails_* are passes")
        self.log("suite", "        FAIL [   1.500s] cubarium-gpu render::sky::band_order",
                 "        FAIL [   2.000s] cubarium-gpu render::sky::second")
        self.later(1)
        event, = self.alarms("test-failed")
        self.assertEqual((event["job"], event["task"]), ("suite", "test"))
        self.assertIn("render::sky::band_order", event["first"])
        self.assertNotIn("second", event["first"])
        self.log("suite", "test water::tests::later ... FAILED", name="stdout.log")
        self.log("suite", "        FAIL [   3.000s] cubarium-gpu render::sky::third")
        self.later(3)
        self.d = self.make_daemon()
        self.later(3)
        self.assertEqual(len(self.alarms("test-failed")), 1, "once per task, as the log grows and after a restart")

    def test_a_huge_new_log_is_read_in_bounded_pieces_and_its_failure_still_found(self):
        self.running("big", "test", 4, kind="cargo-test", est_h=10)
        self.later(1)
        path = self.log("big", "    Starting 99999 tests")
        line = "        PASS [   0.010s] cubarium-rules some::module::a_reasonably_long_test_name_here\n"
        with path.open("a") as stream:
            stream.write(line * (16 * 1024 * 1024 // len(line)))   # 16 MiB of output since the last pass
            stream.write("        FAIL [   9.000s] cubarium-gpu render::the_one_that_failed\n")
        size = path.stat().st_size
        read = []
        real_path_open, real_open = pathlib.Path.open, builtins.open

        class Counting:
            def __init__(self, stream):
                self._stream = stream

            def _count(self, data):
                read[-1] += len(data)
                return data

            def read(self, *a):
                return self._count(self._stream.read(*a))

            def read1(self, *a):
                return self._count(self._stream.read1(*a))

            def readline(self, *a):
                return self._count(self._stream.readline(*a))

            def readlines(self, *a):
                lines = self._stream.readlines(*a)
                read[-1] += sum(len(x) for x in lines)
                return lines

            def __iter__(self):
                for item in self._stream:
                    yield self._count(item)

            def __enter__(self):
                return self

            def __exit__(self, *exc):
                self._stream.close()

            def __getattr__(self, name):
                return getattr(self._stream, name)

        def wrap(stream, target):
            return Counting(stream) if os.path.realpath(str(target)) == os.path.realpath(path) else stream

        def path_open(self_path, *a, **kw):
            return wrap(real_path_open(self_path, *a, **kw), self_path)

        def plain_open(target, *a, **kw):
            stream = real_open(target, *a, **kw)
            return wrap(stream, target) if isinstance(target, (str, bytes, os.PathLike)) else stream

        with patch.object(pathlib.Path, "open", path_open), patch.object(builtins, "open", plain_open):
            for _ in range(20):
                read.append(0)
                self.later(1)
                if self.alarms("test-failed"):
                    break
        self.assertLessEqual(max(read), size // 2, f"bytes read per pass {read} of a {size}-byte log")
        event, = self.alarms("test-failed")
        self.assertIn("the_one_that_failed", event["first"])


class IsolationTests(WatchCase):
    def test_one_tasks_broken_bookkeeping_stops_neither_the_pass_nor_the_other_tasks_events(self):
        self.running("garbled", "test", 1, kind="cargo-test", est_h=0.1)
        self.running("unreadable", "test", 1, kind="cargo-test", est_h=0.1)   # 6 min expected
        self.running("good", "test", 1, kind="cargo-test", est_h=10)
        self.later(1)
        self.d.store.update("tasks", dict(job="garbled", name="test"), live="{not json")
        self.log("garbled", "        FAIL [ 1.0s] garbled::x")
        bad = self.log("unreadable", "        FAIL [ 1.0s] unreadable::x")
        bad.chmod(0)
        self.addCleanup(bad.chmod, 0o644)
        self.log("good", "        FAIL [ 1.0s] good::first_failure")
        self.pending("next", "t", 1, preempt=False, l3=False)
        self.later(21)                               # past 20 min and 3 x 6 min
        self.assertEqual(self.state("next", "t"), "running", "the scheduling pass went on")
        failed = [e for e in self.alarms("test-failed") if e["job"] != "garbled"]
        self.assertEqual([e["job"] for e in failed], ["good"], "an unreadable log gives no event and no crash")
        self.assertIn("good::first_failure", failed[0]["first"])
        self.assertEqual([e["level"] for e in self.alarms("overrun", "unreadable")], [1, 2],
                         "its unreadable log does not cost the task its other checks")


class IdleHolderJoinTests(idle.IdleCase):
    def test_an_idle_exclusive_cargo_test_holder_is_joined_and_a_cargo_test_timing_never(self):
        self.d.gpu.sample_holder.return_value = (0.0, 0.2)   # the holder's own processes: no SM, little VRAM
        self.running("timing", "test", 4, gpu="5090", kind="cargo-test", spec=dict(timing=["true"]), est_h=0.5)
        self.shared("behind-timing")
        self.watch(10)
        self.d.schedule()
        self.assertEqual(self.state("behind-timing", "t"), "pending", "a timing holder is never joined")
        self.end("timing", "test")
        self.end("behind-timing", "t", state="cancelled")
        self.d.gpu.last_idle = None
        self.running("suite", "test", 4, gpu=True, kind="cargo-test", est_h=2)
        self.shared("beside")
        self.watch(10)
        self.d.schedule()
        self.assertEqual((self.state("beside", "t"), self.state("suite", "test")), ("running", "running"))
        self.assertFalse(self.kills())


class WaitTests(gate.GateCase):
    def wait(self, job, *extra, write=()):
        """`lab wait --job` with the clock faked: the records in `write` arrive during its first nap; it
        times out after 5 fake seconds."""
        clock = [1000.0]

        def sleep(seconds):
            if write and clock[0] == 1000.0:
                with self.paths.events.open("a") as stream:
                    for record in write:
                        stream.write(json.dumps(dict(record, t=time.time())) + "\n")
            clock[0] += seconds

        with patch("labkit.cli.time.sleep", side_effect=sleep), \
                patch("labkit.cli.time.monotonic", side_effect=lambda: clock[0]):
            return self.lab("wait", "--job", job, *extra, "--interval", "1", "--timeout", "5")

    def test_each_alarm_for_its_own_job_returns_exit_3_unless_ignored(self):
        alarms = (dict(event="overrun", task="test", host="desktop", ran_s=1800, expected_s=900, level=1, basis="est_h"),
                  dict(event="idle", task="test", host="desktop", idle_s=900, level=1, what="gpu"),
                  dict(event="test-failed", task="test", first="FAIL [ 1.0s] a::b"))
        for index, alarm in enumerate(alarms):
            with self.subTest(event=alarm["event"]):
                mine, other = f"1207-10000{index}-mine-aaaa", f"1207-10000{index}-other-bbbb"
                self.job(mine)
                self.job(other)
                code, _, _ = self.wait(mine, write=[dict(alarm, job=other)])
                self.assertEqual(code, 124, "another job's alarm does not wake this waiter")
                code, out, _ = self.wait(mine, write=[dict(alarm, job=mine)])
                self.assertEqual(code, cli.WAIT_STUCK)
                printed = json.loads(out)
                self.assertEqual((printed["event"], printed["job"]), (alarm["event"], mine))
                code, _, _ = self.wait(mine, "--ignore-stuck", write=[dict(alarm, job=mine)])
                self.assertEqual(code, 124)


GATE_HOSTS = gate.HOSTS.replace("[lab]\n", "[lab]\ngpu_check_max_h = 2\n", 1)
SPLIT = ("-p", "--lib --tests")


class GateTests(gate.GateCase):
    hosts_text = GATE_HOSTS

    def cargo_test(self, command, **spec):
        return self.submit(**dict(dict(kind="cargo-test", commit="HEAD", command=command, threads=4, mem_gb=4,
                                       est_h=0.5), **spec))

    def test_a_whole_workspace_suite_asking_for_a_card_is_refused_and_told_the_split(self):
        # The 2026-12-07 incident spec, then the other whole-suite shapes.
        cases = ((dict(command=["cargo", "nextest", "run", "--workspace", "--no-fail-fast"], gpu=True, est_h=2,
                       timeout_h=3), "cargo-test"),
                 (dict(command=["cargo", "test"], gpu=True), "cargo-test"),
                 (dict(command=["cargo", "nextest", "run", "--no-fail-fast"], gpu=True), "cargo-test"),
                 (dict(argv=["bash", "-c", "cd tree && cargo nextest run --workspace"], gpu=True,
                       confine="allow", why="the tree"), "command"))
        for spec, kind in cases:
            with self.subTest(spec=spec):
                code, _, err = (self.cargo_test(**spec) if kind == "cargo-test" else self.submit(**spec))
                self.assertEqual(code, 1, err)
                for word in SPLIT:
                    self.assertIn(word, err)
        self.assertEqual(self.spooled(), [])

    def test_device_tests_limited_with_p_a_cpu_only_suite_and_a_quick_job_are_accepted(self):
        for spec in (dict(command=["cargo", "nextest", "run", "-p", "cubarium-gpu", "--lib", "--tests"], gpu=True),
                     dict(command=["cargo", "test", "--package", "cubarium-gpu", "--lib", "--tests"], gpu=True),
                     dict(command=["cargo", "nextest", "run", "--workspace", "--no-fail-fast"], gpu=False)):
            with self.subTest(spec=spec):
                code, _, err = self.cargo_test(**spec)
                self.assertEqual(code, 0, err)
        code, _, err = self.submit(quick=True, argv=["cargo", "nextest", "run", "--workspace"], gpu=True,
                                   threads=4, est_h=0.1)
        self.assertEqual(code, 0, f"quick jobs are not judged by the card rules: {err}")

    def test_a_cargo_test_holding_a_card_past_gpu_check_max_h_needs_allow_with_why_or_a_timing(self):
        device = ["cargo", "nextest", "run", "-p", "cubarium-gpu", "--lib", "--tests"]
        code, _, err = self.cargo_test(device, gpu=True, est_h=1.5)
        self.assertEqual(code, 0, f"1.5 h is within this table's gpu_check_max_h = 2: {err}")
        code, _, err = self.cargo_test(device, gpu=True, est_h=3)
        self.assertEqual(code, 1)
        self.assertIn("gpu_check_max_h", err)
        code, _, err = self.cargo_test(device, gpu=True, est_h=3, confine="allow")
        self.assertEqual(code, 1, "allow without a why is not enough")
        code, _, err = self.cargo_test(device, gpu=True, est_h=3, confine="allow", why="a soak of the device tests")
        self.assertEqual(code, 0, err)
        code, _, err = self.cargo_test(device, gpu=True, est_h=3, timing=["true"])
        self.assertEqual(code, 0, f"a timing may hold its card: {err}")
        code, _, err = self.cargo_test(["cargo", "nextest", "run", "-p", "cubarium-rules"], gpu=False, est_h=5)
        self.assertEqual(code, 0, f"no card, no limit: {err}")
