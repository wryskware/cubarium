"""LAB-SCHED (2026-12-07): labd notices a stuck task, widens what it safely can, and loses its
placement bugs. Expectations come from the brief (/build/scratch/labd-audit/brief-sched.md) and the
shared interface (brief-common.md), not from the code's output:

- every eligible pending task has a wait clock (`waiting_since`, `stuck_level` in its row's live
  JSON); one `stuck` event per [lab] stuck_after_min threshold crossed (default 30, 120, 360 min;
  timing tasks only from 120), never repeated after a restart; dependency time starts no clock;
- no pending task is left without a reason (a pinned host that is down says so);
- an any-card task whose 5090 is free but whose desktop has no room tries the other cards in the
  same pass, and a lane refused for its upload slot passes to the next lane;
- at the first threshold a named card becomes any card and a host pin is dropped when another host
  has room (event `widened`); local_only / local-file tasks and `confine = "allow"` + `why` jobs
  are never widened and only raise `stuck` (naming the paths);
- a task waiting on outside load gets the same clock, its `could_run_on` naming the other hosts;
- a cancelled remote task finishes aborting in a bounded number of fetch tries.

Fakes at the boundaries only (test_remote_lanes / test_any_card): ssh transports, nvidia-smi, launchers.
"""

import json
import os
from pathlib import Path
from unittest.mock import Mock, patch

import test_any_card as anycard
import test_remote_lanes as remote

MIN = 60


def live(case, job, name="t"):
    return json.loads(case.row(job, name)["live"] or "{}")


class ClockCase(remote.RemoteLaneCase):
    def fill_desktop(self):
        """The desktop's 8 threads taken by labd work that runs on."""
        self.running("bulk", "b", 8)

    def later(self, minutes):
        self.now[0] += minutes * MIN
        self.d.schedule()

    def stuck(self, job=None):
        return [e for e in self.events("stuck") if job is None or e["job"] == job]


class WaitClockTests(ClockCase):
    def test_each_threshold_raises_one_stuck_event_and_a_restart_repeats_none(self):
        self.fill_desktop()
        self.pending("w", "t", 2, preempt=False, l3=False, local_only=True)
        self.d.schedule()
        start = self.now[0]
        self.assertEqual(live(self, "w")["waiting_since"], start)
        self.assertEqual(live(self, "w")["stuck_level"], 0)
        self.later(29)
        self.assertEqual(self.stuck(), [])
        self.later(2)     # 31 min
        self.later(1)     # a later pass at the same level adds nothing
        event, = self.stuck("w")
        self.assertEqual((event["task"], event["level"]), ("t", 1))
        self.assertGreaterEqual(event["waited_s"], 30 * MIN)
        self.assertTrue(event["reason"])
        self.assertIn("local_only", event["blocked_by"])
        self.assertEqual(live(self, "w")["stuck_level"], 1)
        self.later(90)    # 2 h 2 min
        self.assertEqual([e["level"] for e in self.stuck("w")], [1, 2])
        self.d = self.make_daemon()   # a restart keeps the level: nothing is raised again
        self.d.schedule()
        self.later(1)
        self.assertEqual([e["level"] for e in self.stuck("w")], [1, 2])

    def test_a_timing_task_is_stuck_only_from_two_hours(self):
        self.fill_desktop()
        self.pending("tm", "t", 2, preempt=False, l3=False, local_only=True, spec=dict(timing=["true"]))
        self.d.schedule()
        self.later(61)
        self.assertEqual(self.stuck("tm"), [])
        self.later(60)
        event, = self.stuck("tm")
        self.assertEqual(event["level"], 1)
        self.assertEqual(self.events("widened"), [])

    def test_dependency_time_starts_no_clock_and_is_not_waiting(self):
        self.fill_desktop()
        self.running("dep", "a", 1)
        self.pending("dep", "b", 2, preempt=False, l3=False, local_only=True, deps=["a"])
        self.d.schedule()
        self.later(45)
        self.assertNotIn("waiting_since", live(self, "dep", "b"))
        self.assertIn("a", self.row("dep", "b")["reason"])   # never a blank reason
        self.assertEqual(self.stuck(), [])
        self.end("dep", "a")
        self.later(1)
        self.assertEqual(live(self, "dep", "b")["waiting_since"], self.now[0])
        record = json.loads(self.row("dep", "b")["wait"])
        self.assertEqual(record["since"], self.now[0])   # the wait starts when its dependency ended
        self.assertNotIn("depends", record["s"])
        self.assertNotIn("phase", record["s"])

    def test_a_pinned_host_that_is_down_says_so(self):
        self.d.host("vesper").up = False
        self.pending("pin", "t", 2, preempt=False, l3=False, hosts=["vesper"])
        self.d.schedule()
        reason = self.row("pin", "t")["reason"] or ""
        self.assertIn("vesper is down", reason)
        self.assertIn("pinned", reason)

    def test_outside_load_gets_the_clock_and_names_the_other_hosts(self):
        desktop = self.d.host("desktop")
        desktop.external_load, desktop.external_threads = True, 7
        self.pending("out", "t", 2, preempt=False, l3=False, local_only=True)
        self.d.schedule()
        self.assertIn("outside load", self.row("out", "t")["reason"])
        self.later(31)
        event, = self.stuck("out")
        self.assertIn("outside load", event["reason"])
        self.assertEqual(sorted(event["could_run_on"]), ["vesper", "wardian"])
        self.assertEqual(self.events("widened"), [])


class WideningTests(ClockCase):
    def test_a_host_pin_is_dropped_when_another_host_has_room(self):
        self.fill_desktop()
        self.pending("pin", "t", 2, preempt=False, l3=False, hosts=["desktop"])
        self.d.schedule()
        self.later(31)
        widened, = self.events("widened")
        self.assertEqual((widened["job"], widened["task"]), ("pin", "t"))
        self.assertIn("desktop", widened["what"])
        self.assertIsNone(json.loads(self.row("pin", "t")["spec"])["hosts"])
        self.later(0)
        self.assertEqual(self.state("pin", "t"), "running")
        self.assertIn(self.host_of("pin"), ("vesper", "wardian"))

    def test_local_files_are_never_widened_and_stuck_names_the_paths(self):
        (self.root / "input-data.bin").write_text("x")
        self.fill_desktop()
        self.pending("loc", "t", 2, preempt=False, l3=False, cwd=str(self.root), meta=dict(local_inputs=True))
        self.d.store.update("tasks", dict(job="loc", name="t"), spec=json.dumps(dict(
            json.loads(self.row("loc", "t")["spec"]), argv=["cat", "input-data.bin"])))
        before = self.row("loc", "t")["spec"]
        self.d.schedule()
        self.later(31)
        self.assertEqual(self.events("widened"), [])
        self.assertEqual(self.row("loc", "t")["spec"], before)
        event, = self.stuck("loc")
        self.assertIn("input-data.bin", event["blocked_by"])
        self.assertEqual(sorted(event["could_run_on"]), ["vesper", "wardian"])

    def test_confine_allow_with_a_why_is_never_widened(self):
        self.fill_desktop()
        self.pending("kept", "t", 2, preempt=False, l3=False, hosts=["desktop"],
                     spec=dict(confine="allow", why="reads the desktop's display"))
        self.d.schedule()
        self.later(31)
        self.assertEqual(self.events("widened"), [])
        self.assertEqual(json.loads(self.row("kept", "t")["spec"])["hosts"], ["desktop"])
        event, = self.stuck("kept")
        self.assertIn("vesper", event["could_run_on"])


class CardTests(anycard.AnyCardCase):
    def fill_desktop(self):
        self.running("bulk", "b", 8)

    def test_a_free_5090_on_a_full_desktop_sends_an_any_card_task_to_another_card_at_once(self):
        self.fill_desktop()
        self.any_card("cap", vram_gb=4)
        self.d.schedule()   # one pass
        self.assertEqual((self.state("cap", "t"), self.host_of("cap")), ("running", "vesper"))
        self.assertEqual(self.started["cap"].gpu, "3080ti")

    def test_a_lane_refused_for_its_upload_slot_passes_to_the_next_lane(self):
        self.fill_desktop()
        self.d.stage_busy = lambda name: name == "vesper"
        self.any_card("cap", vram_gb=4)
        self.d.schedule()
        self.assertEqual((self.state("cap", "t"), self.host_of("cap")), ("running", "wardian"))
        self.assertEqual(self.started["cap"].gpu, "3070")

    def test_a_named_card_becomes_any_card_at_the_first_threshold(self):
        self.running("hold", "h", 1, gpu="5090")   # an exclusive task holds the 5090
        self.pending("named", "t", 2, preempt=False, l3=False, gpu="5090")
        self.d.schedule()
        self.assertEqual(self.state("named", "t"), "pending")
        self.now[0] += 31 * MIN
        self.d.schedule()
        widened, = self.events("widened")
        self.assertIn("5090", widened["what"])
        self.assertIs(json.loads(self.row("named", "t")["spec"])["gpu"], True)
        self.d.schedule()
        self.assertEqual(self.state("named", "t"), "running")
        self.assertNotEqual(self.started["named"].gpu, "5090")


class AbortingTests(remote.RemoteLaneCase):
    def cancelled_on_vesper(self, job):
        self.running(job, "t", 1)
        self.d.store.update("tasks", dict(job=job, name="t"), host="vesper", state="cancelled",
                            launcher="setsid", unit=f"u-{job}")
        self.d.store.update("jobs", dict(id=job), state="aborting")
        self.d.launchers["vesper"].poll = lambda entries: {unit: (None, False) for unit, _ in entries}
        self.d.cleanup_task = Mock()

    def job_state(self, job):
        return self.d.store.one("SELECT state FROM jobs WHERE id=?", job)["state"]

    def test_a_removed_outputs_folder_ends_aborting_at_once(self):
        self.cancelled_on_vesper("gone")   # cargo-slot.sh removed the job's folder after `lab cancel`
        self.assertFalse(Path(self.d.job("gone").out).exists())
        self.d.finish_jobs()
        self.assertIn(self.job_state("gone"), ("aborted", "cancelled"))
        self.assertEqual(len(self.events("fetch-abandoned")), 1)

    def test_failing_final_fetches_end_aborting_within_a_bounded_number_of_tries(self):
        self.cancelled_on_vesper("bad")
        Path(self.d.job("bad").out).mkdir(parents=True)
        self.d.mirror = Mock(side_effect=OSError("rsync: connection closed"))
        # Transfers run in place of the worker pool, so each tick's fetch has failed by the next one.
        self.d.xfer = Mock(submit=lambda fn, *args: fn(*args))
        for _ in range(20):
            self.d.finish_jobs()
            self.d.drain_transfers()
        self.assertIn(self.job_state("bad"), ("aborted", "cancelled"))
        self.assertGreaterEqual(self.d.mirror.call_count, 1)
        self.assertLess(self.d.mirror.call_count, 20)
        self.assertEqual(len(self.events("fetch-abandoned")), 1)


class VramCreditTests(remote.RemoteLaneCase):
    def setUp(self):
        super().setUp()
        # labd reads its own processes' card use under the in-use probe's switch (tests turn it off).
        switch = patch.dict(os.environ, LABD_GPU_IN_USE="on")
        switch.start()
        self.addCleanup(switch.stop)
        self.d.gpu.in_use_tick = lambda: None   # no real probe of this machine's cards

    def test_peers_memory_already_allocated_is_not_charged_twice(self):
        # vesper's 15 GiB card: a running peer declared 6 GiB and holds all 6 (9 GiB free now). A second
        # 6 GiB task needs 6 + 3 reserve of the 9: it fits once the peer's held 6 count only once.
        self.on("peer", "vesper", "3080ti", vram=6)
        self.remotes["vesper"].free = 9.0
        self.d.gpu.labd_vram = Mock(return_value=6.0)
        self.queued("next", "3080ti", 6)
        self.d.schedule()
        self.assertEqual((self.state("next", "t"), self.host_of("next")), ("running", "vesper"))

    def test_the_credit_never_exceeds_the_peers_declared_peaks(self):
        # labd processes reading 12 GiB (more than the peer's 6 GiB peak) earn 6 GiB at most: 9 free
        # less (7 + 6 - 6) budget leaves 2 < 3 reserve.
        self.on("peer", "vesper", "3080ti", vram=6)
        self.remotes["vesper"].free = 9.0
        self.d.gpu.labd_vram = Mock(return_value=12.0)
        self.queued("next", "3080ti", 7)
        self.d.schedule()
        self.assertEqual(self.state("next", "t"), "pending")
        self.assertIn("3080ti VRAM", self.row("next", "t")["reason"])
