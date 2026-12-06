"""GPU fallback beyond the 5080 (LAB-UNBLOCK, 2026-12-06: "we really need to stop blocking everything
because the 5090 is in use"). Expectations come from the brief, not the code's output:

- a shared 5090 task that named no card, refused by the 5090 for VRAM, may start on another open lane, in
  this order: the desktop's 5080 (only while the allow marker exists and the app is closed), vesper's
  3080 Ti (16 GB), wardian's 3070 (8 GB, only when the task's VRAM ask fits); eidolon's 5600 XT never;
- a task marked as a timing never falls back; a task that named the 5090 (gpu_fallback = false) waits;
- a task that cannot run on a remote host (local files) never goes there;
- a remote lane is tried only after the 5090 has refused for gpu_fallback_remote_after_s (a release of
  the 5090 gets its chance first); the local 5080 at once.

Fake ssh transports (free VRAM, journal), nvidia-smi and pgrep faked at labkit.gpuguard's subprocess.run,
isolated sqlite state. Nothing touches a real card or host.
"""

import subprocess
from unittest.mock import patch

import test_remote_lanes as remote
from labkit.hosts import Host

SELECT_5090 = "10de:2b85!"


class FallbackLaneTests(remote.RemoteLaneCase):
    def setUp(self):
        super().setUp()
        desktop = self.d.host("desktop")
        desktop.gpu_lanes = ["5090", "5080"]
        self.free = {"5090": 2.0, "5080": 12.0}   # GiB free on the desktop's cards
        self.game = False
        probe = patch("labkit.gpuguard.subprocess.run", side_effect=self.probe)
        probe.start()
        self.addCleanup(probe.stop)
        self.allow = self.paths.state / "allow-5080"
        self.d.inv.lab["gpu_5080_allow_file"] = str(self.allow)   # absent: the 5080 is closed
        self.d.inv.lab["gpu_fallback_remote_after_s"] = 90
        self.started = {}   # job -> the task object labd launched
        plain = self.d.launch

        def launch(row, task, host, group):
            self.started[row["job"]] = task
            return plain(row, task, host, group)
        self.d.launch = launch

    def probe(self, argv, **kw):
        if argv[0] == "nvidia-smi":
            lane = {"0": "5090", "1": "5080"}[argv[argv.index("-i") + 1]]
            return subprocess.CompletedProcess(argv, 0, str(int(self.free[lane] * 1024)), "")
        return subprocess.CompletedProcess(argv, 0 if self.game else 1, "", "")

    def gpu_task(self, job, vram=4, **kw):
        kw.setdefault("env", {"MESA_VK_DEVICE_SELECT": SELECT_5090})
        return self.pending(job, "t", 2, preempt=False, l3=False, gpu=kw.pop("gpu", "5090"),
                            gpu_share=kw.pop("gpu_share", True), vram_gb=vram, **kw)

    def later(self, seconds):
        self.now[0] += seconds

    def refusing_for(self, seconds):
        """labd's passes over `seconds` (a pass every 15 s), the 5090 refusing throughout."""
        while seconds > 0:
            step = min(15, seconds)
            self.later(step)
            seconds -= step
            self.d.schedule()

    def reason(self, job):
        return self.row(job, "t")["reason"] or ""

    # ------------------------------------------------------------------ order
    def test_the_open_5080_goes_first_and_at_once(self):
        self.allow.touch()
        self.gpu_task("r")
        self.d.schedule()
        self.assertEqual((self.state("r", "t"), self.host_of("r")), ("running", "desktop"))
        self.assertEqual(self.started["r"].gpu, "5080")

    def test_without_the_marker_vesper_takes_it_once_the_5090_has_refused_long_enough(self):
        self.gpu_task("r")
        self.d.schedule()
        self.assertEqual(self.state("r", "t"), "pending")
        self.assertIn("waiting for 5090 VRAM", self.reason("r"))
        self.assertIn("5080: closed to agents", self.reason("r"))
        self.assertIn("3080ti: tried after the 5090 refuses for 90 s", self.reason("r"))
        self.refusing_for(60)
        self.assertEqual(self.state("r", "t"), "pending")
        self.refusing_for(31)
        self.assertEqual((self.state("r", "t"), self.host_of("r")), ("running", "vesper"))
        task = self.started["r"]
        self.assertEqual((task.gpu, task.gpu_share), ("3080ti", True))
        self.assertEqual(task.env["MESA_VK_DEVICE_SELECT"], "10de:2420!")
        self.assertEqual(task.env["CUBARIUM_TEST_GPU_LANE"], "3080ti")
        self.assertEqual((task.meta["gpu_moved"]["gpu"], task.meta["gpu_moved"]["lane"]), ("5090", "3080ti"))
        self.assertIn("the 5090 lacks the VRAM", task.meta["gpu_moved"]["why"])

    def test_the_app_running_skips_the_open_5080_for_vesper(self):
        self.allow.touch()
        self.game = True
        self.gpu_task("r")
        self.d.schedule()
        self.refusing_for(91)
        self.assertEqual(self.host_of("r"), "vesper")

    def test_vesper_short_of_vram_leaves_it_to_wardians_3070_when_it_fits(self):
        self.remotes["vesper"].free = 5   # 4 + 3 needed
        self.gpu_task("r", vram=4)       # 4 + 3 <= 8: fits the 3070; wardian has 7.5 GiB free
        self.d.schedule()
        self.refusing_for(91)
        self.assertEqual(self.host_of("r"), "wardian")
        self.assertEqual(self.started["r"].gpu, "3070")

    def test_a_task_too_big_for_the_3070_never_goes_there(self):
        self.remotes["vesper"].free = 5
        self.remotes["wardian"].free = 30   # free memory alone would admit it
        self.gpu_task("big", vram=6)       # 6 + 3 > 8 GB
        self.d.schedule()
        self.refusing_for(91)
        self.assertEqual(self.state("big", "t"), "pending")
        self.assertIn("3070: 6 GiB + 3 GiB reserve exceeds its 8 GB", self.reason("big"))
        self.assertIn("3080ti: waiting for 3080ti VRAM", self.reason("big"))

    def test_eidolons_5600xt_is_never_a_fallback(self):
        eidolon = Host("eidolon", kind="ssh", up=True, cpus=12, groups=[list(range(12))], max_cpu_fraction=1,
                       reserve_cpus=0, max_mem_gb=24, gpu_lanes=["5600xt"], gpu_pci_buses={"5600xt": "0000:03:00"},
                       gpu_share_max=2, root=str(self.root / "eidolon"))
        self.d.inv.hosts["eidolon"] = eidolon
        self.remotes["vesper"].down = True
        self.remotes["wardian"].free = 1
        self.gpu_task("r", vram=2)
        self.d.schedule()
        self.refusing_for(91)
        self.assertEqual(self.state("r", "t"), "pending")
        self.assertNotIn("5600xt", self.reason("r"))

    # ------------------------------------------------------------------ never moved
    def test_timings_named_cards_and_local_files_wait_for_the_5090(self):
        self.allow.touch()
        cases = {
            "timing": dict(meta=dict(timing="run-timing")),
            "timing-job": dict(spec=dict(timing=["measure"])),
            "named-5090": dict(gpu_fallback=False),
        }
        for job, kw in cases.items():
            with self.subTest(job=job):
                self.gpu_task(job, **kw)
                self.d.schedule()
                self.refusing_for(91)
                self.assertEqual(self.state(job, "t"), "pending")
                self.assertNotIn(job, self.started)
                self.assertIn("waiting for 5090 VRAM", self.reason(job))
                self.d.store.x("DELETE FROM tasks")
                self.d.store.x("DELETE FROM jobs")
        # Local files: the 5080 (same host) may take it, a remote lane never.
        self.allow.unlink()
        self.gpu_task("local", meta=dict(local_inputs=True))
        self.d.schedule()
        self.refusing_for(91)
        self.assertEqual(self.state("local", "t"), "pending")
        self.allow.touch()
        self.d.schedule()
        self.assertEqual((self.host_of("local"), self.started["local"].gpu), ("desktop", "5080"))

    def test_the_5090_with_room_keeps_its_task(self):
        self.allow.touch()
        self.free["5090"] = 24
        self.gpu_task("r")
        self.d.schedule()
        self.assertEqual((self.host_of("r"), self.started["r"].gpu), ("desktop", "5090"))
        self.assertEqual(self.events("gpu-moved"), [])

    def test_a_refusal_streak_broken_by_an_admission_starts_again(self):
        self.gpu_task("r")
        self.d.schedule()
        self.refusing_for(80)   # 80 s of refusals
        self.free["5090"] = 24
        self.later(120)     # no refusal for two minutes (labd did not ask, or the 5090 admitted it)
        self.free["5090"] = 2
        self.d.schedule()
        self.later(20)
        self.d.schedule()   # 20 s into a new streak: not yet
        self.assertEqual(self.state("r", "t"), "pending")
