"""Eidolon's AMD lane (LABD-EIDOLON-GPU, 2026-12-05): the Radeon RX 5600 XT (Navi 10, 1002:731f, 6 GB,
PCI 03:00 beside an integrated Radeon 610M at 0e:00) is the "5600xt" lane, for basic renders only.

Expectations come from the brief and the probed machine, not from the code's output: a spec naming the
lane lands on eidolon with the card's selector and an adapter-name part RADV's name contains; nothing
lands there unnamed; the VRAM budget is sysfs total - used against combined peaks + 3 GiB reserve; an
amdgpu fault on 03:00 holds only that lane (the 610M's lines and benign lines do not); timing jobs, A/B
arms and sim-bench refuse the lane; vesper's NVIDIA lane behaves as before beside it.

Fake ssh transports (sysfs cat, kernel journal), a fake launcher, isolated sqlite state. Nothing remote.
"""

import json
import os
from pathlib import Path
import signal
import subprocess
import sys
import tempfile
import threading

import test_gpu_guard as guard
from test_remote_lanes import FakeRemote, RemoteLaneCase, SIM_BENCH, HOSTS_TOML
from labkit import taskwrap
from labkit.core import SpecError, Task
from labkit.gpuguard import apply_spec
from labkit.hosts import Host, could_ever_fit

GIB = 1024**3
TOTAL = 6425673728            # eidolon's mem_info_vram_total, probed 2026-12-05
DESKTOP_USED = 644837376      # its mem_info_vram_used then (Hyprland session)
SYSFS = "/sys/bus/pci/devices/0000:03:00.0"
# RADV's adapter name for 1002:731f rev CA (libdrm amdgpu.ids: "AMD Radeon RX 5600 XT", family NAVI10).
RADV_NAME = "AMD Radeon RX 5600 XT (RADV NAVI10)"
RESET_03 = "amdgpu 0000:03:00.0: amdgpu: GPU reset begin!"
RING_TIMEOUT_NO_DEVICE = "[drm:amdgpu_job_timedout [amdgpu]] *ERROR* ring gfx_0.0.0 timeout, signaled seq=10, emitted seq=12"
IGPU_FAULT = "amdgpu 0000:0e:00.0: amdgpu: [gfxhub] page fault (src_id:0 ring:24 vmid:3 pasid:32769)"
BENIGN = "amdgpu 0000:03:00.0: Trusted Memory Zone (TMZ) feature disabled as experimental (default)"


class FakeEidolon(FakeRemote):
    """Eidolon's answers: amdgpu sysfs files for the card at 03:00, the kernel journal; no nvidia-smi."""

    def __init__(self, test, used=DESKTOP_USED, ids=("0x1002", "0x731f")):
        super().__init__(test, free=None)
        self.used, self.ids, self.reads = used, ids, []

    def run(self, script, **kwargs):
        self.test.assertLessEqual(kwargs.get("timeout", 0), 5)
        if self.down:
            return subprocess.CompletedProcess([], 255, "", "ssh: Could not resolve hostname")
        if script.startswith("nvidia-smi"):
            return subprocess.CompletedProcess([], 127, "", "bash: nvidia-smi: command not found")
        if script.startswith("cat "):
            self.reads.append(script)
            for name in ("vendor", "device", "mem_info_vram_total", "mem_info_vram_used"):
                self.test.assertIn(f"{SYSFS}/{name}", script)
            return subprocess.CompletedProcess([], 0, f"{self.ids[0]}\n{self.ids[1]}\n{TOTAL}\n{self.used}\n", "")
        return super().run(script, **kwargs)


class AmdLaneCase(RemoteLaneCase):
    def setUp(self):
        super().setUp()
        host = Host("eidolon", kind="ssh", up=True, cpus=24, groups=[list(range(24))], max_cpu_fraction=1,
                    reserve_cpus=0, max_mem_gb=48, gpu_lanes=["5600xt"], gpu_pci_buses={"5600xt": "0000:03:00"},
                    gpu_share_max=3, root=str(self.root / "eidolon"))
        self.d.inv.hosts["eidolon"] = host
        self.eidolon = self.remotes["eidolon"] = FakeEidolon(self)
        self.d.transports["eidolon"] = self.eidolon.transport
        launcher = guard.FakeKiller()
        launcher.name, launcher.python = "setsid", "python3"
        self.d.launchers["eidolon"] = launcher
        self.paths.hosts.write_text(self.paths.hosts.read_text() + '\n[hosts.eidolon]\nkind="ssh"\ngpu_lanes=["5600xt"]\n')
        self.d.gpu.tick()   # opens eidolon's remote kernel watch


class EidolonLaneTests(AmdLaneCase):
    def test_a_spec_naming_the_lane_lands_on_eidolon_with_its_card_selected(self):
        self.queued("e", "5600xt", 1)          # no hosts pin: the lane alone places it
        self.d.schedule()
        self.assertEqual((self.state("e", "t"), self.host_of("e")), ("running", "eidolon"))
        spec = self.prepared_env("e", "eidolon")
        self.assertEqual(spec["env"]["MESA_VK_DEVICE_SELECT"], "1002:731f!")   # lspci 1002:731f
        self.assertIn(spec["env"]["CUBARIUM_GPU"].lower(), RADV_NAME.lower())
        self.assertNotIn(spec["env"]["CUBARIUM_GPU"].lower(), "amd radeon 610m (radv raphael_mendocino)")
        self.assertEqual(spec["gpu_watch_lane"], "5600xt")
        self.assertTrue(spec["gpu_watch_unit"])
        self.assertEqual(spec["gpu_watch_card"], dict(path=SYSFS, device="1002:731f"))

    def test_the_lane_requires_a_budget_and_always_shares(self):
        with self.assertRaisesRegex(ValueError, "vram_gb"):
            Task("bad", ["true"], gpu="5600xt")
        self.assertTrue(Task("t", ["true"], gpu="5600xt", vram_gb=1, gpu_share=False).gpu_share)
        with self.assertRaisesRegex(ValueError, "conflicts"):
            Task("bad", ["true"], gpu="5600xt", vram_gb=1, env={"MESA_VK_DEVICE_SELECT": "10de:2420!"})

    def test_nothing_lands_on_eidolon_unnamed(self):
        eidolon = self.d.host("eidolon")
        for task in (Task("a", ["true"], gpu=True), Task("b", ["true"], gpu="5090", gpu_share=True, vram_gb=1),
                     Task("c", ["true"], gpu="5080", vram_gb=1), Task("d", ["true"], gpu="3070", vram_gb=1),
                     Task("e", ["true"], gpu="3080ti", vram_gb=1)):
            with self.subTest(gpu=task.gpu):
                self.assertFalse(could_ever_fit(task, eidolon))
        for other in ("vesper", "wardian", "desktop"):
            self.assertFalse(could_ever_fit(Task("f", ["true"], gpu="5600xt", vram_gb=1), self.d.host(other)))
        self.queued("v", "3080ti", 1)
        self.d.schedule()
        self.assertEqual(self.host_of("v"), "vesper")

    def test_vram_budget_is_sysfs_total_minus_used_against_peaks_plus_the_reserve(self):
        # Free = (6425673728 - 644837376) / 2^30 = 5.384 GiB. One 1.2 GiB peak: 4.2 fits; two: 5.4 does not.
        self.queued("g0", "5600xt", 1.2, submitted=0)
        self.queued("g1", "5600xt", 1.2, submitted=1)
        self.d.schedule()
        self.assertEqual((self.state("g0", "t"), self.state("g1", "t")), ("running", "pending"))
        self.assertIn("waiting for 5600xt VRAM: 5.38 GiB free; 2.4 GiB budget + 3 GiB reserve",
                      self.row("g1", "t")["reason"])
        self.assertTrue(self.eidolon.reads)   # read from sysfs, never nvidia-smi

    def test_a_desktop_session_using_more_vram_closes_admission(self):
        self.eidolon.used = TOTAL - int(3.5 * GIB)    # 3.5 GiB free: 1 + 3 > 3.5
        self.queued("g", "5600xt", 1)
        self.d.schedule()
        self.assertEqual(self.state("g", "t"), "pending")
        self.assertIn("3.50 GiB free", self.row("g", "t")["reason"])

    def test_another_card_at_the_lanes_address_closes_admission(self):
        self.eidolon.ids = ("0x10de", "0x2484")       # the card moved: never admit onto the wrong device
        self.queued("g", "5600xt", 1)
        self.d.schedule()
        self.assertEqual(self.state("g", "t"), "pending")
        self.assertIn("not the 5600xt lane's 1002:731f", self.row("g", "t")["reason"])

    def test_an_amdgpu_fault_on_its_bus_holds_only_eidolons_lane(self):
        self.on("e", "eidolon", "5600xt")
        self.on("v", "vesper", "3080ti")
        self.running("cpu", "t", 1)
        self.eidolon.lines = [RESET_03]
        self.d.gpu.tick()
        self.assertEqual(set(self.d.gpu.holds()), {"eidolon-5600xt"})
        self.assertEqual(self.state("e", "t"), "failed")
        self.assertEqual((self.state("v", "t"), self.state("cpu", "t")), ("running", "running"))
        self.queued("e2", "5600xt", 1)
        self.d.schedule()
        self.assertIn("lab gpu resume", self.row("e2", "t")["reason"])
        self.d.gpu.resume("eidolon-5600xt")
        self.d.schedule()
        self.assertEqual(self.state("e2", "t"), "running")

    def test_a_ring_timeout_naming_no_device_holds_the_lane(self):
        self.eidolon.lines = [RING_TIMEOUT_NO_DEVICE]
        self.d.gpu.tick()
        self.assertEqual(set(self.d.gpu.holds()), {"eidolon-5600xt"})

    def test_the_integrated_gpus_faults_and_benign_lines_hold_nothing(self):
        self.eidolon.lines = [IGPU_FAULT, BENIGN, "amdgpu 0000:03:00.0: enabling device (0006 -> 0007)",
                              guard.XID_LINE]   # an NVRM Xid is no fault of an AMD card
        self.d.gpu.tick()
        self.assertEqual(self.d.gpu.holds(), {})

    def test_an_xid_on_vesper_still_holds_only_vespers_lane(self):
        from test_remote_lanes import VESPER_XID
        self.remotes["vesper"].lines = [VESPER_XID]
        self.eidolon.lines = [BENIGN]
        self.d.gpu.tick()
        self.assertEqual(set(self.d.gpu.holds()), {"vesper-3080ti"})


class TimingRefusalTests(AmdLaneCase):
    def test_a_timing_job_naming_the_lane_is_refused(self):
        spec = dict(kind="command", argv=["true"], timing=["true"], gpu="5600xt", vram_gb=1)
        with self.assertRaisesRegex(SpecError, "basic renders only"):
            self.d.kinds["command"].validate(dict(spec), self.d.ctx)
        with self.assertRaisesRegex(ValueError, "basic renders only"):
            apply_spec(dict(spec), self.d.ctx)
        # The same work without a timing phase is what the lane is for.
        plain = dict(gpu="5600xt", vram_gb=1, argv=["true"])
        apply_spec(plain, self.d.ctx)
        self.assertTrue(plain["gpu_share"])

    def test_an_ab_arm_naming_the_lane_is_refused(self):
        spec = dict(kind="ab", arms={"base": dict(tree="."), "tip": dict(tree=".", gpu="5600xt")})
        with self.assertRaisesRegex(SpecError, "basic renders only"):
            self.d.kinds["ab"].validate(spec, self.d.ctx)

    def test_sim_bench_refuses_gpu_timings_on_eidolon_and_keeps_vesper(self):
        sys.path.insert(0, str(SIM_BENCH))
        self.addCleanup(sys.path.remove, str(SIM_BENCH))
        import tomllib
        import submit
        hosts = tomllib.loads(HOSTS_TOML.read_text())["hosts"]
        self.assertIn("basic renders only", submit.basic_lane_error(submit.host_lane(hosts, "eidolon"), "eidolon"))
        self.assertIsNone(submit.basic_lane_error(submit.host_lane(hosts, "vesper"), "vesper"))
        self.assertIsNone(submit.basic_lane_error(None, "eidolon"))   # --water cpu: no lane asked for


class HostsTomlTests(guard.unittest.TestCase):
    def test_eidolon_lists_the_lane_with_its_bus(self):
        import tomllib
        eidolon = tomllib.loads(HOSTS_TOML.read_text())["hosts"]["eidolon"]
        self.assertEqual(eidolon["gpu_lanes"], ["5600xt"])
        self.assertEqual(eidolon["gpu_pci_buses"], {"5600xt": "0000:03:00"})


class TaskWatchdogTests(guard.unittest.TestCase):
    """The task-local 2 s watchdog on eidolon reads amdgpu sysfs, not nvidia-smi."""

    def card_dir(self, used, ids=("0x1002", "0x731f")):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        path = Path(temp.name)
        for name, value in zip(("vendor", "device", "mem_info_vram_total", "mem_info_vram_used"),
                               (*ids, TOTAL, used)):
            (path / name).write_text(f"{value}\n")
        return dict(path=str(path), device="1002:731f")

    def test_free_vram_from_sysfs(self):
        card = self.card_dir(DESKTOP_USED)
        self.assertAlmostEqual(taskwrap.amd_free_vram(card), (TOTAL - DESKTOP_USED) / GIB)
        with self.assertRaisesRegex(ValueError, "not 1002:731f"):
            taskwrap.amd_free_vram(self.card_dir(DESKTOP_USED, ("0x10de", "0x2484")))

    def test_below_the_floor_it_kills_only_its_own_session(self):
        card = self.card_dir(TOTAL - GIB)          # 1 GiB free: under the 1.5 GiB floor
        lab = Path(card["path"]) / "lab"
        lab.mkdir()
        child = subprocess.Popen(["sleep", "60"], start_new_session=True)
        self.addCleanup(lambda: child.poll() is None and os.killpg(child.pid, signal.SIGKILL))
        stopped = threading.Event()
        watcher = threading.Thread(target=taskwrap.watch_display_vram,
                                   args=("unit", lab, stopped, "5600xt", "setsid", child.pid, card))
        watcher.start()
        watcher.join(10)
        stopped.set()
        self.assertEqual(child.wait(10), -signal.SIGKILL)
        self.assertIn("5600xt VRAM watchdog: 1.00 GiB free", json.loads((lab / "gpu-failure.json").read_text())["reason"])
