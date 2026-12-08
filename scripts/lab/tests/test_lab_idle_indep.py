"""LAB-IDLE, independent test pass: idle exclusive holders take shared tasks, any-card tasks share,
thread bookings follow measured use, idle overcommit lends to short CPU tasks.

Expectations come from /build/scratch/LAB-IDLE/brief.md and scripts/lab/README.md ("Idle holders",
"Any card", "Learned thread bookings", "Idle overcommit"), hand-worked below. Every policy value is
set explicitly here and chosen apart from the shipped defaults, so a rule that ignores its config
fails. Fake launcher, fake card readings (GpuGuard.sample_holder, free_vram), isolated sqlite, a
controlled clock; never the live labd, never a real card.
"""

import json

import pytest

import test_gpu_guard as guard
from labkit import learn
from labkit.core import Task
from labkit.history import workload
from labkit.transfer import Recorder

SAMPLE_S = 30          # README "Idle holders": labd samples the holder every 30 s
JOIN_MIN = 2           # [lab] gpu_idle_join_min for these tests (shipped default differs)
JOIN_SM = 15           # [lab] gpu_idle_join_sm
JOIN_VRAM = 3          # [lab] gpu_idle_join_vram_gb


class IdleCase(guard.GuardCase):
    def setUp(self):
        super().setUp()
        self.d.inv.lab.update(gpu_idle_join_min=JOIN_MIN, gpu_idle_join_sm=JOIN_SM, gpu_idle_join_vram_gb=JOIN_VRAM,
                              gpu_default_vram_gb=4, gpu_5080_allow_file=str(self.root / "no-5080-marker"))
        self.free = 40.0
        self.d.gpu.free_vram = lambda lane="5090": self.free
        self.reading = (0.0, 0.0)              # (holder SM %, holder GiB) per sample
        self.d.gpu.sample_holder = lambda row, lane: self.reading

    def holder(self, **kw):
        """A running task holding the 5090 alone (names the card, no gpu_share)."""
        self.running("holder", "t", 1, gpu="5090", **kw)

    def waiter(self, job="waiter", vram=2.0, submitted=2):
        self.pending(job, "t", 1, jp=0, preempt=False, l3=False, gpu="5090", gpu_share=True, vram_gb=vram,
                     submitted=submitted)

    def idle_for(self, seconds):
        """Sample every SAMPLE_S over `seconds` of controlled time; the clock ends at the last sample."""
        for step in range(seconds // SAMPLE_S + 1):
            if step:
                self.now[0] += SAMPLE_S
            self.d.gpu.idle_tick()


class IdleHolderJoinTests(IdleCase):
    def test_shared_waiter_joins_an_idle_holder_only_after_the_configured_window(self):
        # Window 2 min: idle for 90 s is not enough; idle past 2 min is (the shipped 10 min would not be).
        self.holder()
        self.waiter()
        self.idle_for(JOIN_MIN * 60 - SAMPLE_S)
        self.d.schedule()
        self.assertEqual(self.state("waiter", "t"), "pending")
        self.idle_for(2 * SAMPLE_S)
        self.d.schedule()
        self.assertEqual(self.state("waiter", "t"), "running")
        self.assertEqual(self.state("holder", "t"), "running")   # joined, never stopped or frozen
        self.assertFalse(self.kills())
        self.assertFalse([c for c in self.freezer.calls if c[0] in ("freeze", "stop")])

    def test_idle_means_both_low_sm_and_low_held_memory_under_configured_thresholds(self):
        # (SM %, GiB): under 15 % and 3 GiB joins (both above the shipped 10 % / 2 GiB); either over waits.
        for reading, joined in (((12.0, 2.5), True), ((20.0, 0.0), False), ((0.0, 4.0), False)):
            with self.subTest(reading=reading):
                self.setUp()
                self.reading = reading
                self.holder()
                self.waiter()
                self.idle_for(3 * JOIN_MIN * 60)
                self.d.schedule()
                self.assertEqual(self.state("waiter", "t"), "running" if joined else "pending")
                self.doCleanups()

    def test_a_timing_holder_is_never_joined(self):
        # A real phased job: shared work, then its exclusive timing phase on the 5090.
        self.freezer.python = "python3"
        spec = self.d.kinds["command"].validate(
            dict(kind="command", argv=["prepare", "{out}"], timing=["measure", "{out}"], gpu="5090", vram_gb=2,
                 threads=1, mem_gb=1, cwd=str(self.root)), self.d.ctx)
        self.job("phased", **spec)
        self.d.add_tasks(self.d.job("phased"), self.d.kinds["command"].plan(self.d.job("phased"), self.d.ctx))
        self.d.schedule()
        self.d.task_ended(self.row("phased", "run"), dict(rc=0, ended=self.now[0]))
        self.d.schedule()
        self.assertEqual(self.state("phased", "run-timing"), "running")
        self.waiter(submitted=5)
        self.idle_for(3 * JOIN_MIN * 60)
        self.d.schedule()
        self.assertEqual(self.state("waiter", "t"), "pending")

    def test_window_zero_turns_joining_off(self):
        self.d.inv.lab["gpu_idle_join_min"] = 0
        self.holder()
        self.waiter()
        self.idle_for(30 * 60)
        self.d.schedule()
        self.assertEqual(self.state("waiter", "t"), "pending")

    def test_a_joined_holder_counts_toward_the_share_count_limit(self):
        self.d.host("desktop").gpu_share_max = 2   # holder + one shared task
        self.holder()
        self.waiter("w1", vram=1, submitted=2)
        self.waiter("w2", vram=1, submitted=3)
        self.idle_for(JOIN_MIN * 60 + SAMPLE_S)
        self.d.schedule()
        self.d.schedule()
        self.assertEqual(sorted(self.state(j, "t") for j in ("w1", "w2")), ["pending", "running"])
        self.assertEqual(self.state("w1", "t"), "running")   # FIFO: the earlier one

    def test_a_joined_holder_counts_its_vram_toward_the_budget(self):
        # Free 20 GiB, 3 GiB reserve (README). Holder's declared peak, or gpu_default_vram_gb when it
        # declared none, is in the budget: 10 + 9 + 3 > 20 waits although 9 + 3 alone would fit.
        self.free = 20.0
        cases = ((10, 4, 2, True), (10, 4, 9, False), (None, 12, 2, True), (None, 12, 6, False))
        for holder_vram, default, waiter_vram, joined in cases:
            with self.subTest(holder=holder_vram, default=default, waiter=waiter_vram):
                self.setUp()
                self.free = 20.0
                self.d.inv.lab["gpu_default_vram_gb"] = default
                self.holder(vram_gb=holder_vram)
                self.waiter(vram=waiter_vram)
                self.idle_for(JOIN_MIN * 60 + SAMPLE_S)
                self.d.schedule()
                self.assertEqual(self.state("waiter", "t"), "running" if joined else "pending")
                self.doCleanups()


class AnyCardShareTests(IdleCase):
    def test_tasks_asking_for_any_card_share_it_under_the_configured_default_budget(self):
        self.d.inv.lab["gpu_default_vram_gb"] = 6
        for job, at in (("a", 2), ("b", 3)):
            self.pending(job, "t", 1, jp=0, preempt=False, l3=False, gpu=True, submitted=at)
        self.d.schedule()
        self.assertEqual((self.state("a", "t"), self.state("b", "t")), ("running", "running"))
        for job in ("a", "b"):
            spec = json.loads(self.row(job, "t")["spec"])
            self.assertTrue(spec["gpu_share"])
            self.assertEqual(spec["vram_gb"], 6)

    def test_a_named_5090_and_gpu_fallback_false_still_hold_the_card_alone(self):
        for label, kw in (("named", dict(gpu="5090")), ("no-fallback", dict(gpu=True, gpu_fallback=False))):
            with self.subTest(label):
                self.setUp()
                for job, at in (("a", 2), ("b", 3)):
                    self.pending(job, "t", 1, jp=0, preempt=False, l3=False, submitted=at, **kw)
                self.d.schedule()
                self.assertEqual((self.state("a", "t"), self.state("b", "t")), ("running", "pending"))
                self.assertFalse(json.loads(self.row("a", "t")["spec"]).get("gpu_share"))
                self.doCleanups()


def done_run(case, job):
    """The finished work phase a timing phase follows (`timing_for`), done on the desktop."""
    case.d.store.x("INSERT INTO tasks(job,name,seq,state,spec,host,grp,started,finished) VALUES(?,?,?,?,?,?,?,?,?)",
                   job, "run", 9, "done", json.dumps(Task(name="run", argv=["true"]).to_dict()), "desktop", -1,
                   case.now[0] - 50, case.now[0] - 10)


# ------------------------------------------------------------------ learned thread bookings

TCFG = dict(learn.DEFAULTS, learn_threads_min_samples=4, learn_threads_window=4, learn_threads_margin=1.5,
            learn_threads_fraction=0.5)
_seq = [0]


def run_row(used, *, kind="command", threads=16, outcome="done", rc=0, source="live", hours=1.0):
    """One closed execution (the fields learn.py reads) whose mean busy threads were `used`."""
    _seq[0] += 1
    end = 1000.0 + _seq[0]
    return dict(source=source, job="j", task="t", job_name="job", kind=kind, host="desktop", threads=threads,
                program="prog", args=None, config=None, config_sha=None, overrides_sha=None, world_size=None,
                started=end - hours * 3600, ended=end, recorded=end, frozen_s=0.0, paused_s=0.0, outcome=outcome,
                rc=rc, est_h=None, reason=None, progress_start=None, progress_end=None, progress_total=None,
                cpu_s=used * hours * 3600)


def booked(rows, asked=16, kind="command", instances=1):
    model = learn.Model(TCFG)
    for r in rows:
        model.add(r)
    keys = learn.keys_of(kind, "prog", None, None, None, None, None, asked, "job", "t")
    return learn.booked_threads(model, keys, asked, instances)[0]


def test_booking_needs_the_configured_number_of_clean_live_runs():
    # 2.1 busy x 1.5 = 3.15 -> 4 threads of 16 (the shipped 1.25 margin would give 3).
    assert booked([run_row(2.1)] * 3) == 16
    assert booked([run_row(2.1) for _ in range(4)]) == 4
    # Failed runs and replayed rows are not clean live evidence.
    noise = [run_row(2.1, outcome="failed", rc=1) for _ in range(4)] + [run_row(2.1, source="replay") for _ in range(4)]
    assert booked(noise + [run_row(2.1) for _ in range(3)]) == 16


def test_booking_shrinks_only_within_the_configured_fraction_of_the_ask():
    # Fraction 0.5 of 16 = 8: 5.3 x 1.5 = 7.95 -> 8 books (at most); 5.4 x 1.5 = 8.1 -> 9 keeps 16.
    assert booked([run_row(5.3) for _ in range(4)]) == 8
    assert booked([run_row(5.4) for _ in range(4)]) == 16


def test_booking_reads_the_newest_window_and_rounds_to_whole_instances():
    # Window 4: an older busy run (6.0) falls out; peak 2.0 x 1.5 = 3.
    assert booked([run_row(6.0)] + [run_row(2.0) for _ in range(4)]) == 3
    # 1.0 x 1.5 -> 2, rounded up to whole instances of 4 -> 4.
    assert booked([run_row(1.0) for _ in range(4)], instances=4) == 4


@pytest.mark.parametrize("kind", ["build", "cargo-test"])
def test_builds_and_cargo_tests_keep_their_ask(kind):
    assert booked([run_row(1.0, kind=kind) for _ in range(6)], kind=kind) == 16


class ThreadBookingTests(guard.GuardCase):
    """Through Daemon.schedule: history rows written as history.py writes them for this very task."""
    ASK = 6

    def setUp(self):
        super().setUp()
        self.d.inv.lab.update(learn_threads_min_samples=3, learn_threads_window=10, learn_threads_margin=1.5,
                              learn_threads_fraction=0.5)

    def queue(self, spec=None, **kw):
        self.job("cpu", **dict(spec or {}, preempt=False))
        task = Task(name="t", argv=["prog", "-j", str(kw.pop("threads", self.ASK))], l3=False, est_h=0.5, **kw)
        task.threads = int(task.argv[-1])
        self.d.store.x("INSERT INTO tasks(job,name,seq,state,spec) VALUES(?,?,?,?,?)", "cpu", "t", 0, "pending",
                       json.dumps(task.to_dict()))
        if task.meta.get("timing_for"):
            done_run(self, "cpu")
        self.history(task, spec or {}, used=1.2)
        return task

    def history(self, task, spec, used, runs=4):
        """`runs` clean live runs of this task's key, each using `used` busy threads on average."""
        fields = workload(task, spec)
        for index in range(runs):
            end = self.now[0] - 100 - index
            row = dict(source="live", job=f"old{index}", task="t", job_name=None, kind="command", host="desktop",
                       threads=task.threads, started=end - 3600, ended=end, recorded=end, frozen_s=0.0, paused_s=0.0,
                       outcome="done", rc=0, cpu_s=used * 3600, state="done", **fields)
            self.d.store.x(f"INSERT INTO executions({','.join(row)}) VALUES({','.join('?' * len(row))})", *row.values())
        # The fixture matches the task's own learned key, so a kept ask is never vacuous.
        stored = self.d.store.one("SELECT * FROM executions ORDER BY id DESC LIMIT 1")
        assert learn.row_keys(stored).full == learn.task_keys(task, spec, None, "command").full

    def spec(self):
        return json.loads(self.row("cpu", "t")["spec"])

    def test_a_task_that_used_far_fewer_threads_is_booked_at_its_use_and_still_runs_with_its_ask(self):
        self.freezer.python = "python3"
        self.queue()
        self.d.schedule()
        self.assertEqual(self.state("cpu", "t"), "running")
        # 1.2 busy x 1.5 = 1.8 -> 2 of 6 (at most half: books).
        self.assertEqual((self.spec()["threads"], self.spec()["meta"]["threads_asked"]), (2, self.ASK))
        self.assertEqual(self.d.usage()["desktop"].threads, 2)
        job = self.d.job("cpu")
        view = job.tasks["t"]
        launch, _, _ = self.d.prepare(job, view, view.task, self.d.host("desktop"), -1, Recorder())
        self.assertEqual(launch["argv"][-2:], ["-j", str(self.ASK)])   # the program is not told 2

    def test_quiet_tasks_keep_their_ask(self):
        variants = (("threads_hard", dict(spec=dict(threads_hard=True))),
                    ("timing", dict(meta=dict(timing_for="run"))),
                    ("same-host comparison", dict(spec=dict(same_host=True))),
                    ("every thread of its named host", dict(hosts=["desktop"], threads=8)))
        for label, kw in variants:
            with self.subTest(label):
                self.setUp()
                task = self.queue(**kw)
                self.d.schedule()
                self.assertEqual(self.spec()["threads"], task.threads)
                self.assertNotIn("threads_asked", self.spec().get("meta", {}))
                self.doCleanups()


# ------------------------------------------------------------------ idle overcommit

class OvercommitTests(guard.GuardCase):
    """Desktop: 8 cpus, charged full by `bulk`, measured 1 busy core: about 7 idle threads to lend."""

    def setUp(self):
        super().setUp()
        self.host = self.d.host("desktop")
        self.host.idle_overcommit = self.host.external_load = True
        self.d.inv.lab.update(idle_overcommit_max_threads=3, idle_overcommit_max_h=0.5,
                              idle_overcommit_margin_threads=0.5, probe_s=60)
        self.d.gpu.free_vram = lambda lane="5090": 40

    def bulk(self, threads=None):
        self.running("bulk", "t", self.host.usable if threads is None else threads, started=self.now[0] - 100,
                     est_h=3)

    def sample(self):
        """A fresh whole-host sample after every launch so far: 1 busy core."""
        self.now[0] += 2
        self.d.apply_probe(self.host, dict(up=True, busy=1, load=1, sampled_at=self.now[0] - 1))

    def filler(self, job="filler", threads=2, **kw):
        self.pending(job, "t", threads, jp=0, preempt=False, l3=False, est_h=0.25, **kw)

    def test_a_short_cpu_task_borrows_idle_threads_up_to_the_configured_cap(self):
        self.bulk()
        self.sample()
        self.filler("wide", threads=4)      # 7 idle >= 4 + 0.5, but over the 3-thread cap
        self.d.schedule()
        self.assertEqual(self.state("wide", "t"), "pending")
        self.filler("small", threads=3, submitted=3)
        self.d.schedule()
        self.assertEqual(self.state("small", "t"), "running")
        self.assertIn("idle_overcommit", json.loads(self.row("small", "t")["spec"])["meta"])
        self.assertEqual(self.state("bulk", "t"), "running")
        self.assertFalse(self.freezer.calls)

    def test_nothing_borrows_beside_a_timing_or_hard_thread_task_until_it_leaves(self):
        for label in ("timing", "threads_hard"):
            with self.subTest(label):
                self.setUp()
                if label == "timing":
                    self.running("quiet", "t", 1, meta=dict(timing_for="run"))
                else:   # through the scheduler, as a spec saying threads_hard = true
                    self.pending("quiet", "t", 1, jp=0, preempt=False, l3=False, spec=dict(threads_hard=True))
                    self.d.schedule()
                    self.assertEqual(self.state("quiet", "t"), "running")
                self.bulk(self.host.usable - 1)
                self.sample()
                self.filler()
                self.d.schedule()
                self.assertEqual(self.state("filler", "t"), "pending")
                self.end("quiet", "t")
                self.running("bulk2", "t", 1, started=self.now[0] - 100, est_h=3)   # charged full again
                self.sample()
                self.d.schedule()
                self.assertEqual(self.state("filler", "t"), "running")
                self.doCleanups()

    def test_a_timing_task_never_borrows(self):
        self.bulk()
        self.sample()
        self.filler("timed", meta=dict(timing_for="run"))
        done_run(self, "timed")
        self.d.schedule()
        self.assertEqual(self.state("timed", "t"), "pending")
        self.end("bulk", "t")      # with charged room it does start: only borrowing was refused
        self.d.schedule()
        self.assertEqual(self.state("timed", "t"), "running")
