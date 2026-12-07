"""Independent test pass for LAB-SCHED (2026-12-07). Expectations come from the brief
(/build/scratch/labd-audit/brief-sched.md, items 1-9) and the shared interface
(/build/scratch/labd-audit/brief-common.md), not from the implementation's output.

Every test sets the stuck thresholds ([lab] stuck_after_min) itself, never the shipped defaults, moves
time only through the fixtures' clocks, and owns throwaway state (the existing fixtures' temp dirs).
Fakes at the boundaries only: ssh transports, nvidia-smi, launchers, a loopback ComfyUI.
"""

import json
from pathlib import Path
from unittest.mock import Mock

import pytest

import test_any_card as anycard
import test_evict as ev
import test_fair
import test_remote_lanes as remote
from labkit import history
from labkit.store import read_events
from test_history_independent import make_lab  # noqa: F401  (pytest fixture)

MIN = 60
STUCK_FIELDS = {"event", "job", "task", "waited_s", "level", "reason", "could_run_on", "blocked_by"}


def live_of(row):
    return json.loads(row["live"] or "{}")


class Case(remote.RemoteLaneCase):
    """desktop (8 threads, 16 GB budget), vesper (20 threads, 3080ti) and wardian (12 threads, 3070)."""

    def thresholds(self, *minutes):
        self.d.inv.lab["stuck_after_min"] = list(minutes)

    def fill_desktop(self):
        self.running("bulk", "b", 8)

    def later(self, minutes):
        self.now[0] += minutes * MIN
        self.d.schedule()

    def stuck(self, job):
        return [e for e in self.events("stuck") if e["job"] == job]

    def widened(self, job):
        return [e for e in self.events("widened") if e["job"] == job]

    def spec(self, job, name="t"):
        return json.loads(self.row(job, name)["spec"])


# ------------------------------------------------------------------ item 1: the wait clock and `stuck`

class StuckEventTests(Case):
    def test_configured_thresholds_raise_one_event_each_with_the_interface_fields(self):
        """Item 1 + interface: one `stuck` per threshold crossed, from [lab] stuck_after_min (here 5 and
        12 min, not the defaults), with every interface field; repeated passes add nothing."""
        self.thresholds(5, 12)
        self.fill_desktop()
        self.pending("w", "t", 2, preempt=False, l3=False, local_only=True)
        self.d.schedule()
        for _ in range(4):           # 4 minutes: below the first threshold
            self.later(1)
        self.assertEqual(self.stuck("w"), [])
        self.later(2)                # 6 min
        self.later(1)                # 7 min: same level, nothing new
        self.later(1)
        event, = self.stuck("w")
        self.assertLessEqual(STUCK_FIELDS, set(event))   # events.jsonl adds its own ts/seq envelope
        self.assertEqual((event["job"], event["task"], event["level"]), ("w", "t", 1))
        self.assertGreaterEqual(event["waited_s"], 5 * MIN)
        self.assertLess(event["waited_s"], 12 * MIN)
        self.assertIsInstance(event["reason"], str)
        self.assertTrue(event["reason"].strip())
        self.assertTrue(str(event["blocked_by"]).strip())
        # Lifting local_only, vesper and wardian have room now; the full desktop has none.
        self.assertEqual(sorted(event["could_run_on"]), ["vesper", "wardian"])
        self.assertEqual(live_of(self.row("w", "t"))["stuck_level"], 1)
        for _ in range(6):           # 13 min: the second threshold, once
            self.later(1)
        self.assertEqual([e["level"] for e in self.stuck("w")], [1, 2])
        self.later(60)               # no third threshold configured: nothing more
        self.assertEqual([e["level"] for e in self.stuck("w")], [1, 2])

    def test_a_timing_task_is_never_widened_and_is_stuck_only_from_its_first_threshold_of_120(self):
        """Interface: timing tasks use only thresholds of 120 min and above; item 6: never widened even
        when pinned while another host has room."""
        self.thresholds(10, 150)
        self.fill_desktop()
        self.pending("tm", "t", 2, preempt=False, l3=False, hosts=["desktop"], spec=dict(timing=["true"]))
        before = self.spec("tm")
        self.d.schedule()
        self.later(11)
        self.later(130)              # 141 min
        self.assertEqual(self.stuck("tm"), [])
        self.later(10)               # 151 min
        self.assertEqual(len(self.stuck("tm")), 1)
        self.assertEqual(self.widened("tm"), [])
        self.assertEqual(self.spec("tm")["hosts"], before["hosts"])

    def test_a_dependency_wait_starts_no_clock_and_the_clock_runs_from_when_it_finished(self):
        """Item 1 + interface: `waiting_since` is the moment the task became eligible (dependencies
        done), so the first threshold counts from there, not from submission."""
        self.thresholds(10)
        self.fill_desktop()
        self.running("dep", "a", 1)
        self.pending("dep", "b", 2, preempt=False, l3=False, local_only=True, deps=["a"])
        self.d.schedule()
        for _ in range(4):
            self.later(10)           # 40 min of dependency time
        self.assertEqual(self.stuck("dep"), [])
        self.assertNotIn("waiting_since", live_of(self.row("dep", "b")))
        self.end("dep", "a")
        self.later(1)
        eligible = self.now[0]
        self.assertAlmostEqual(live_of(self.row("dep", "b"))["waiting_since"], eligible, delta=MIN)
        self.later(8)                # 8 min after the dependency ended: not stuck yet
        self.assertEqual(self.stuck("dep"), [])
        self.later(3)                # 11 min
        event, = self.stuck("dep")
        self.assertLess(event["waited_s"], 15 * MIN)   # dependency time is not counted


class BookkeepingFailureTests(Case):
    def test_a_broken_task_row_never_stops_the_pass(self):
        """Brief preamble: a failure in the new bookkeeping logs and is skipped. A malformed live JSON
        and a nonsense stuck level on two tasks: the pass completes, another task still gets its
        `stuck` event in the same pass and a task that fits still starts."""
        self.thresholds(5)
        self.fill_desktop()
        for job in ("bad", "odd", "good"):
            self.pending(job, "t", 2, preempt=False, l3=False, local_only=True)
        self.d.schedule()
        self.d.store.update("tasks", dict(job="bad", name="t"), live="{not json")
        self.d.store.update("tasks", dict(job="odd", name="t"),
                            live=json.dumps(dict(waiting_since=self.now[0], stuck_level="high")))
        self.now[0] += 6 * MIN
        self.pending("fits", "t", 2, preempt=False, l3=False)   # vesper and wardian have room
        self.d.schedule()            # must not raise
        self.assertEqual(len(self.stuck("good")), 1)
        self.assertEqual(self.state("fits", "t"), "running")
        self.pending("next", "t", 2, preempt=False, l3=False)
        self.later(1)                # and the pass after that still schedules
        self.assertEqual(self.state("next", "t"), "running")


def test_a_daemon_restart_keeps_the_clock_and_repeats_no_event(make_lab):
    """Item 1: never repeated after a restart, and a restart does not reset the clock (a fresh daemon
    over the same state, through Daemon.start, as labd restarts)."""
    lab = make_lab()

    def configure():
        lab.d.inv.lab["stuck_after_min"] = [10, 1000]
        lab.d.launch = lambda row, task, host, group: lab.start(row["job"], task.name, host.name, group) and True

    configure()
    lab.add("hog", threads=8, hosts=["home"])
    lab.start("hog")
    lab.add("w", threads=2, local_only=True)       # home is full; far is not local
    lab.d.schedule()
    since = live_of(lab.row("w"))["waiting_since"]
    lab.now += 6 * MIN
    lab.d.schedule()
    lab.restart()
    configure()
    lab.now += 5 * MIN                              # 11 min in all, 5 of them under the new daemon
    lab.d.schedule()
    stuck = [e for e in read_events(lab.paths.events)[0] if e["event"] == "stuck"]
    assert [(e["job"], e["level"]) for e in stuck] == [("w", 1)]
    assert stuck[0]["waited_s"] >= 10 * MIN
    assert live_of(lab.row("w"))["waiting_since"] == since
    lab.restart()
    configure()
    lab.now += MIN
    lab.d.schedule()
    stuck = [e for e in read_events(lab.paths.events)[0] if e["event"] == "stuck"]
    assert len(stuck) == 1


# ------------------------------------------------------------------ item 6: widening

class WideningTests(Case):
    def test_a_pin_is_kept_when_no_other_host_has_room_now(self):
        """Item 6: a hosts pin is dropped only when another host meets the needs and has room now;
        otherwise the task only raises `stuck`."""
        self.thresholds(5)
        self.fill_desktop()
        self.d.host("vesper").up = False
        self.d.host("wardian").up = False
        self.pending("pin", "t", 2, preempt=False, l3=False, hosts=["desktop"])
        self.d.schedule()
        self.later(6)
        self.assertEqual(self.widened("pin"), [])
        self.assertEqual(self.spec("pin")["hosts"], ["desktop"])
        event, = self.stuck("pin")
        self.assertEqual(event["could_run_on"], [])
        self.later(1)
        self.assertEqual(self.state("pin", "t"), "pending")

    def test_confined_tasks_are_never_widened_and_only_raise_stuck(self):
        """Item 6: never widen same_host, local_only (labd cannot know it would work elsewhere) or a
        hidden-window task, though each is pinned to a full desktop while vesper has room."""
        self.thresholds(5)
        self.fill_desktop()
        cases = dict(same=dict(spec=dict(same_host=True)), local=dict(local_only=True), hidden=dict(hidden=True))
        for job, kw in cases.items():
            self.pending(job, "t", 2, preempt=False, l3=False, hosts=["desktop"], **kw)
        # Placement fields only: `meta` is labd's own notes (lab-idle writes threads_hard there).
        placed = lambda job: {k: v for k, v in json.loads(self.row(job, "t")["spec"]).items() if k != "meta"}  # noqa: E731
        before = {job: placed(job) for job in cases}
        self.d.schedule()
        self.later(6)
        self.later(1)
        for job in cases:
            with self.subTest(job=job):
                self.assertEqual(self.widened(job), [])
                self.assertEqual(placed(job), before[job])
                self.assertEqual(self.state(job, "t"), "pending")
                event, = self.stuck(job)
                self.assertIn("vesper", event["could_run_on"])


class CardWideningTests(anycard.AnyCardCase):
    def test_a_named_remote_card_on_a_down_host_becomes_any_card_and_starts_elsewhere(self):
        """Item 6: at the first threshold a named card becomes any card (`widened`), and the task then
        starts on another free card."""
        self.d.inv.lab["stuck_after_min"] = [5]
        self.d.host("wardian").up = False
        self.pending("named", "t", 2, preempt=False, l3=False, gpu="3070", vram_gb=2)
        self.d.schedule()
        self.assertEqual(self.state("named", "t"), "pending")
        self.assertTrue((self.row("named", "t")["reason"] or "").strip())
        self.now[0] += 6 * MIN
        self.d.schedule()
        widened = [e for e in self.events("widened") if e["job"] == "named"]
        self.assertEqual(len(widened), 1)
        self.assertLessEqual({"event", "job", "task", "what"}, set(widened[0]))
        self.assertIn("3070", widened[0]["what"])
        self.assertIs(json.loads(self.row("named", "t")["spec"])["gpu"], True)
        self.d.schedule()
        self.assertEqual(self.state("named", "t"), "running")
        self.assertNotEqual(self.host_of("named"), "wardian")
        self.assertNotEqual(self.started["named"].gpu, "3070")


# ------------------------------------------------------------------ item 3: any card, desktop full

class AnyCardMemoryTests(anycard.AnyCardCase):
    def test_a_free_5090_on_a_desktop_without_memory_sends_an_any_card_task_to_another_card_at_once(self):
        """Item 3: the 5090 is free but the desktop has no memory budget for the task (16 GB, 14 held):
        another open card takes it in the same pass."""
        self.d.inv.lab["stuck_after_min"] = [1000]
        self.running("bulk", "b", 1, mem_gb=14)
        self.any_card("cap", vram_gb=4, mem_gb=6)
        self.d.schedule()            # one pass
        self.assertEqual(self.state("cap", "t"), "running")
        self.assertIn(self.host_of("cap"), ("vesper", "wardian"))
        self.assertIn(self.started["cap"].gpu, ("3080ti", "3070"))


# ------------------------------------------------------------------ item 2: never a blank reason

class ReasonTests(anycard.AnyCardCase):
    def test_no_pending_task_is_left_without_a_reason(self):
        """Item 2: every path that leaves a task pending records why."""
        self.d.inv.lab["stuck_after_min"] = [1000]
        self.running("bulk", "b", 8)
        self.d.host("wardian").up = False
        self.running("dep", "a", 1)
        self.pending("dep", "b", 2, preempt=False, l3=False, deps=["a"])
        self.pending("card", "t", 2, preempt=False, l3=False, gpu="3070", vram_gb=2)   # its host is down
        self.pending("pinned", "t", 2, preempt=False, l3=False, hosts=["wardian"])     # its pin is down
        self.pending("local", "t", 2, preempt=False, l3=False, local_only=True)        # desktop full
        self.pending("huge", "t", 64, preempt=False, l3=False)                         # fits no host
        for _ in range(2):
            self.now[0] += MIN
            self.d.schedule()
            blank = [f"{r['job']}/{r['name']}" for r in self.d.store.q("SELECT * FROM tasks WHERE state='pending'")
                     if not (r["reason"] or "").strip()]
            self.assertEqual(blank, [])
        self.assertIn("wardian", self.row("pinned", "t")["reason"])


# ------------------------------------------------------------------ item 8: bounded `aborting`

class AbortingTests(remote.RemoteLaneCase):
    def test_a_cancelled_remote_task_leaves_aborting_within_the_configured_tries(self):
        """Item 8: a cancelled remote job finishes aborting within a bounded number of tries whether or
        not its output can be fetched; here [lab] stopped_fetch_tries = 2 and every fetch fails."""
        self.d.inv.lab["stopped_fetch_tries"] = 2
        self.running("gone", "t", 1)
        self.d.store.update("tasks", dict(job="gone", name="t"), host="vesper", state="cancelled",
                            launcher="setsid", unit="u-gone")
        self.d.store.update("jobs", dict(id="gone"), state="aborting")
        self.d.launchers["vesper"].poll = lambda entries: {unit: (None, False) for unit, _ in entries}
        self.d.cleanup_task = Mock()
        Path(self.d.job("gone").out).mkdir(parents=True)
        self.d.mirror = Mock(side_effect=OSError("rsync: change_dir failed: No such file or directory"))
        self.d.xfer = Mock(submit=lambda fn, *args: fn(*args))   # each fetch has failed by the next pass
        for _ in range(6):
            self.d.finish_jobs()
            self.d.drain_transfers()
        state = self.d.store.one("SELECT state FROM jobs WHERE id='gone'")["state"]
        self.assertNotIn(state, ("aborting", "running"))
        self.assertLessEqual(self.d.mirror.call_count, 3)


# ------------------------------------------------------------------ item 5: ComfyUI eviction

@pytest.fixture
def comfy_endpoint():
    endpoint = ev.Comfy()
    try:
        yield endpoint
    finally:
        endpoint.close()


@pytest.fixture
def fair_lab(request):
    case = test_fair.FairTests(methodName="runTest")
    request.addfinalizer(case.doCleanups)
    case.setUp()
    return case


@pytest.mark.parametrize("queue", ["idle", "busy"])
def test_comfyui_holding_card_and_memory_is_asked_only_with_an_empty_queue(fair_lab, comfy_endpoint, queue):
    """Item 5: ComfyUI holds the 5090 and the task does not fit live memory either: ask it to unload
    (the unload is what would make the task fit); a ComfyUI with work in its queue is never asked."""
    lab, comfy = fair_lab, comfy_endpoint
    lab.d.inv.lab["stuck_after_min"] = [1000]
    ev.configure(lab, comfy.url)
    if queue == "busy":
        comfy.queue = {"queue_running": [0], "queue_pending": []}
    lab.d.gpu.host_free_vram = Mock(return_value=1)     # ComfyUI's models fill the card
    lab.task("waiter", "run", gpu=True, gpu_share=True, vram_gb=2, mem_gb=2)
    ev.schedule(lab, 1)                                 # 1 GB live memory: the task's 2 do not fit
    ev.flush(lab)
    ev.schedule(lab, 1)
    assert not lab.launched
    if queue == "idle":
        assert comfy.posts == [("/free", ev.FREE)]
        assert [r["trigger"] for r in ev.releases(lab)] == ["gpu-wait"]
    else:
        assert not comfy.posts
        assert not ev.releases(lab)


# ------------------------------------------------------------------ item 9: dependency time is not waiting

def test_history_waits_exclude_the_time_a_dependency_ran(make_lab):
    """Item 9: a dependent task's wait counts from when its dependencies finished. `a` runs 30 min,
    then `b` waits 10 min for threads; b's recorded wait is ~10 min, not 40, and `lab history
    --waits`' thread-hours (history.wait_hours) count 4 threads x 10 min."""
    lab = make_lab()
    lab.d.inv.lab["stuck_after_min"] = [1000]
    lab.d.launch = lambda row, task, host, group: lab.start(row["job"], task.name, host.name, group) and True
    lab.add("hog", threads=6, hosts=["home"])
    lab.start("hog")
    lab.add("j", "a", threads=1, hosts=["home"])
    lab.add("j", "b", threads=4, hosts=["home"], deps=["a"])
    t0 = lab.now
    lab.d.schedule()
    assert lab.row("j", "a")["state"] == "running"
    for _ in range(30):
        lab.now += MIN
        lab.d.schedule()
    lab.end("j", "a")
    eligible = lab.now
    lab.d.schedule()
    for _ in range(10):
        lab.now += MIN
        lab.d.schedule()
    assert lab.row("j", "b")["state"] == "pending"
    lab.end("hog")
    lab.d.schedule()
    assert lab.row("j", "b")["state"] == "running"
    row, = [r for r in lab.rows("j") if r["task"] == "b"]
    # The brief allows dependency time as its own `depends` class; it is never part of the wait.
    waits = {k: v for k, v in json.loads(row["wait"]).items() if k != "depends"}
    assert 9 * MIN <= sum(waits.values()) <= 11 * MIN, waits
    assert "phase" not in waits
    assert eligible - MIN <= row["eligible_at"] <= eligible + MIN
    hours = history.wait_hours(lab.rows(), [], t0 - 1, lab.now + 1)
    total = sum(v for classes in hours.values() for k, v in classes.items() if k != "depends")
    assert abs(total - 4 * 10 / 60) < 0.1, hours
