"""LAB-ANY-GPU (2026-12-06). Expectations come from the owner's words and the brief
(/build/scratch/LAB-ANY-GPU/brief.md), not from the code's output:

- "they shouldnt even be asking for a specific card.. the jobs should just be assigned": a task that
  asks for any card (gpu = true) is placed at once on the first card that can run it now: the 5090 if
  it is really free, else the 5080 (allow marker, Godot app closed, one task), else a remote card;
  exclusive and local_only tasks included (local_only only on the desktop's own cards);
- a task that names a card, and a timing, keeps today's behaviour exactly (never moved);
- nothing usable: it waits and says why lane by lane;
- "if i run something, it should implicitly get put into labd as like 'in use'": a card the owner's own
  program computes on (outside labd) is in use, on every lane and host, held for a while after it
  stops; `lab gpu status` says so plainly.

Fakes at the boundaries only: nvidia-smi free memory and pgrep (labkit.gpuguard's subprocess.run), the
ssh transports (tests/test_remote_lanes.py), and the in-use probe's readings (GpuGuard.record_use is fed
the probe's JSON as a host would print it).
"""

import contextlib
import io
import json
import subprocess
from unittest.mock import patch

import test_remote_lanes as remote
from labkit import cli
from labkit.daemon import running_phase_reason
from labkit.gpuguard import lane_use

# nvidia-smi as the desktop prints it: the 5090 at 01:00, the 5080 at 03:00.
DESKTOP_GPUS = "0, 00000000:01:00.0, 97, 27071, 32607\n1, 00000000:03:00.0, 3, 4173, 16303\n"
PMON_HEAD = ("# gpu         pid   type     sm    mem    enc    dec    jpg    ofa     fb   ccpm    command \n"
             "# Idx           #    C/G      %      %      %      %      %      %     MB     MB    name \n")


def pmon(*rows):
    """rows: (gpu index, pid, sm, fb MB, name)."""
    return PMON_HEAD + "".join(f"    {g}  {pid}     C     {sm}      1      -      -      -      -  {fb}      0    {name}\n"
                               for g, pid, sm, fb, name in rows)


class AnyCardCase(remote.RemoteLaneCase):
    def setUp(self):
        super().setUp()
        self.desktop = self.d.host("desktop")
        self.desktop.gpu_lanes = ["5090", "5080"]
        self.desktop.gpu_pci_buses = {"5090": "0000:01:00", "5080": "0000:03:00"}
        self.free = {"5090": 20.0, "5080": 12.0}   # GiB free: memory is no reason to move here
        self.game = False
        probe = patch("labkit.gpuguard.subprocess.run", side_effect=self.probe)
        probe.start()
        self.addCleanup(probe.stop)
        self.allow = self.paths.state / "allow-5080"
        self.allow.touch()
        self.d.inv.lab["gpu_5080_allow_file"] = str(self.allow)
        self.d.inv.lab["gpu_in_use_hold_s"] = 120
        self.started = {}
        plain = self.d.launch

        def launch(row, task, host, group):
            # The harness's unit start, plus what labd's start_unit records: the task as it runs and
            # its running reason.
            self.started[row["job"]] = task
            done = plain(row, task, host, group)
            self.d.store.update("tasks", dict(job=row["job"], name=task.name), spec=json.dumps(task.to_dict()),
                                reason=running_phase_reason(task))
            return done
        self.d.launch = launch
        self.paths.hosts.write_text(self.paths.hosts.read_text().replace(
            "[hosts.desktop]\n", '[hosts.desktop]\ngpu_lanes = ["5090", "5080"]\n', 1))

    def probe(self, argv, **kw):
        if argv[0] == "nvidia-smi":
            lane = {"0": "5090", "1": "5080"}[argv[argv.index("-i") + 1]]
            return subprocess.CompletedProcess(argv, 0, str(int(self.free[lane] * 1024)), "")
        return subprocess.CompletedProcess(argv, 0 if self.game else 1, "", "")

    def comfy_computing(self, sm=90):
        """The desktop's probe: ComfyUI's python on the 5090 at `sm` % with 26 GB, a labd task beside it."""
        sample = dict(gpus=DESKTOP_GPUS, pmon=pmon((0, 4242, sm, 26966, "python3"), (0, 777, 50, 900, "hosted_capture")),
                      ours=[777], error=None)
        self.d.gpu.record_use(self.desktop, sample, self.now[0])

    def any_card(self, job, **kw):
        return self.pending(job, "t", 2, preempt=False, l3=False, gpu=True, **kw)

    def reason(self, job):
        return self.row(job, "t")["reason"] or ""


class PlacementTests(AnyCardCase):
    def test_a_free_5090_is_taken_and_shown_as_given(self):
        self.any_card("free")
        self.d.schedule()
        self.assertEqual((self.state("free", "t"), self.started["free"].gpu), ("running", True))
        self.assertIn("given the 5090", self.reason("free"))

    def test_5090_in_use_sends_exclusive_shared_and_local_only_tasks_to_the_open_5080_at_once(self):
        self.comfy_computing()
        for job, kw in (("excl", {}), ("shared", dict(gpu_share=True, vram_gb=4)), ("local", dict(local_only=True))):
            with self.subTest(job=job):
                self.any_card(job, **kw)
                self.d.schedule()   # one pass: no delay
                self.assertEqual(self.state(job, "t"), "running")
                self.assertEqual((self.host_of(job), self.started[job].gpu), ("desktop", "5080"))
                self.assertFalse(self.started[job].gpu_share)   # the 5080's contract: one task, exclusive
                self.assertIn("given the 5080", self.reason(job))
                self.assertIn("in use by Wrysk", self.reason(job))
                self.end(job, "t")

    def test_app_open_skips_the_5080_and_a_movable_task_goes_to_vesper_at_once(self):
        self.comfy_computing()
        self.game = True
        self.any_card("cap", vram_gb=6)
        self.d.schedule()
        self.assertEqual((self.state("cap", "t"), self.host_of("cap")), ("running", "vesper"))
        task = self.started["cap"]
        self.assertEqual((task.gpu, task.gpu_share, task.vram_gb), ("3080ti", True, 6))
        self.assertEqual(task.env["MESA_VK_DEVICE_SELECT"], "10de:2420!")

    def test_an_exclusive_task_without_a_budget_runs_elsewhere_under_the_default_one(self):
        self.comfy_computing()
        self.game = True
        self.d.inv.lab["gpu_default_vram_gb"] = 3
        self.any_card("plain")
        self.d.schedule()
        self.assertEqual(self.host_of("plain"), "vesper")
        self.assertEqual(self.started["plain"].vram_gb, 3)

    def test_a_requeued_task_asks_for_any_card_again(self):
        self.comfy_computing()
        self.any_card("again")
        self.d.schedule()
        self.assertEqual(self.started["again"].gpu, "5080")
        self.d.store.update("tasks", dict(job="again", name="t"), state="pending", reason="requeued")
        self.now[0] += 1000   # long after ComfyUI stopped: the 5090 is free again
        self.d.schedule()
        spec = json.loads(self.row("again", "t")["spec"])
        self.assertIs(spec["gpu"], True)
        self.assertNotIn("gpu_moved", spec["meta"])

    def test_named_cards_and_timings_are_never_moved(self):
        self.comfy_computing()
        cases = {"named": dict(gpu="5090"), "timing": dict(meta=dict(timing="run-timing")),
                 "optout": dict(gpu_fallback=False)}
        for job, kw in cases.items():
            with self.subTest(job=job):
                self.pending(job, "t", 2, preempt=False, l3=False, **dict(dict(gpu=True), **kw))
                self.d.schedule()
                # Today's behaviour: an exclusive 5090 task is admitted on the 5090 as before.
                self.assertEqual(self.state(job, "t"), "running")
                self.assertEqual(self.host_of(job), "desktop")
                self.assertIn(self.started[job].gpu, (True, "5090"))
                self.assertNotIn("gpu_moved", json.loads(self.row(job, "t")["spec"])["meta"])
                self.end(job, "t")

    def test_nothing_usable_waits_and_says_why_lane_by_lane(self):
        self.comfy_computing()
        self.allow.unlink()
        self.remotes["vesper"].down = True
        self.d.host("vesper").up = False
        wardian = self.d.host("wardian")
        self.d.gpu.record_use(wardian, dict(gpus="0, 00000000:09:00.0, 99, 6000, 8192",
                                            pmon=pmon((0, 31, 95, 5800, "Cyberpunk2077")), ours=[]), self.now[0])
        self.any_card("stuck", vram_gb=4)
        self.d.schedule()
        self.assertEqual(self.state("stuck", "t"), "pending")
        why = self.reason("stuck")
        self.assertIn("desktop-5090 in use by Wrysk", why)
        self.assertIn("5080: closed to agents", why)
        self.assertIn("3080ti: no host with it is up", why)
        self.assertIn("3070: waiting: wardian-3070 in use by Wrysk: Cyberpunk2077", why)

    def test_local_files_never_reach_a_remote_card_and_the_reason_says_so(self):
        self.comfy_computing()
        self.game = True
        self.any_card("home", local_only=True, vram_gb=4)
        self.d.schedule()
        self.assertEqual(self.state("home", "t"), "pending")
        self.assertIn("vesper cannot run it: it needs this machine (local_only)", self.reason("home"))


class InUseTests(AnyCardCase):
    def test_probe_reading_counts_only_processes_labd_did_not_start(self):
        sample = dict(gpus=DESKTOP_GPUS, pmon=pmon((0, 4242, 61, 26966, "python3"), (0, 777, 30, 900, "hosted_capture"),
                                                    (1, 2670, 3, 611, "Hyprland")), ours=[777])
        use = lane_use(sample, self.desktop)
        self.assertEqual((use["5090"]["sm"], use["5090"]["mb"], use["5090"]["names"]), (61, 26966, ["python3"]))
        self.assertEqual(use["5080"]["sm"], 3)

    def test_a_desktop_session_below_the_threshold_is_not_use(self):
        sample = dict(gpus=DESKTOP_GPUS, pmon=pmon((1, 2670, 3, 611, "Hyprland"), (1, 1077875, 13, 429, "firefox")),
                      ours=[])
        self.d.gpu.record_use(self.desktop, sample, self.now[0])
        self.assertIsNone(self.d.gpu.in_use("desktop", "5080"))

    def test_a_named_remote_card_in_use_is_held_until_after_the_owner_stops(self):
        wardian = self.d.host("wardian")
        gaming = dict(gpus="0, 00000000:09:00.0, 99, 6000, 8192", pmon=pmon((0, 31, 95, 5800, "Cyberpunk2077")), ours=[])
        quiet = dict(gpus="0, 00000000:09:00.0, 0, 300, 8192", pmon=pmon((0, 31, 0, 300, "Cyberpunk2077")), ours=[])
        self.d.gpu.record_use(wardian, gaming, self.now[0])
        self.queued("still", "3070", 2)
        self.d.schedule()
        self.assertEqual(self.state("still", "t"), "pending")
        self.assertIn("wardian-3070 in use by Wrysk: Cyberpunk2077, 95 %, 5.7 GB", self.reason("still"))
        self.now[0] += 60
        self.d.gpu.record_use(wardian, quiet, self.now[0])
        self.d.schedule()
        self.assertEqual(self.state("still", "t"), "pending")   # held: 60 s < 120 s since the last use
        self.now[0] += 61
        self.d.gpu.record_use(wardian, quiet, self.now[0])
        self.d.schedule()
        self.assertEqual((self.state("still", "t"), self.host_of("still")), ("running", "wardian"))

    def test_an_unreadable_card_is_not_in_use(self):
        self.d.gpu.record_use(self.desktop, dict(error="nvidia-smi: not found"), self.now[0])
        self.assertIsNone(self.d.gpu.in_use("desktop", "5090"))

    def test_gpu_status_says_who_uses_the_card_and_which_card_a_task_was_given(self):
        self.comfy_computing()
        self.any_card("shown")
        self.d.schedule()
        self.d.gpu.publish_use()
        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            cli.print_gpu_lanes(self.d.store, self.paths)
        lines = out.getvalue().splitlines()
        line = next(l for l in lines if l.startswith("desktop-5090"))
        self.assertIn("desktop-5090: in use by Wrysk: python3, 90 %, 26.3 GB", line)
        line = next(l for l in lines if l.startswith("desktop-5080"))
        self.assertIn("shown/t", line)
        self.assertIn("given the 5080 (asked for any card)", line)
