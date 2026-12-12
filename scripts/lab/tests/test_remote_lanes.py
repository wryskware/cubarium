"""Remote GPU lanes (LABD-VESPER-GPU, 2026-12-04): vesper's RTX 3080 Ti is the "3080ti" lane, an ssh
host's own card exactly as wardian's 3070 is. Expectations come from the brief, not the code's output:
a spec naming the lane lands on vesper with that card's selector; nothing lands there unnamed; the VRAM
budget (combined declared peaks + 3 GiB reserve within live free VRAM) holds; an Xid on vesper holds only
vesper's lane; a sleeping or unreachable laptop makes tasks wait, never fail; wardian's lane is unchanged.

Fake ssh transports (free VRAM, kernel journal), a fake launcher, isolated sqlite state. Nothing remote.
"""

import contextlib
import io
import json
from pathlib import Path
import subprocess
import sys
import tempfile
from unittest.mock import Mock

import test_gpu_guard as guard
from labkit import cli
from labkit.core import Task
from labkit.gpuguard import apply_spec
from labkit.hosts import Host, could_ever_fit
from labkit.transfer import Recorder

SIM_BENCH = Path(__file__).resolve().parents[2] / "sim-bench"
HOSTS_TOML = Path(__file__).resolve().parents[3] / "config/lab/hosts.toml"
# The real line format, on vesper's bus (nvidia-smi 00000000:01:00.0) and on another bus.
VESPER_XID = "vesper kernel: NVRM: Xid (PCI:0000:01:00): 79, pid=1234, GPU has fallen off the bus."
OTHER_BUS_XID = "vesper kernel: NVRM: Xid (PCI:0000:05:00): 13, pid=1234, Graphics Exception"


class FakeRemote:
    """One ssh host's answers: free VRAM (GiB), kernel journal lines, or a failed ssh."""

    def __init__(self, test, free):
        self.test, self.free, self.lines, self.down = test, free, [], False
        self.transport = Mock()
        self.transport.run.side_effect = self.run

    def run(self, script, **kwargs):
        self.test.assertLessEqual(kwargs.get("timeout", 0), 5)
        if self.down:   # ssh: Could not resolve hostname vesper.local
            return subprocess.CompletedProcess([], 255, "", "ssh: Could not resolve hostname")
        if script.startswith("nvidia-smi"):
            return subprocess.CompletedProcess([], 0, f"{self.free * 1024:.0f}\n", "")
        self.test.assertIn("journalctl -k", script)
        lines, self.lines = self.lines, []
        return subprocess.CompletedProcess([], 0, "\n".join(lines + ["-- cursor: c"]), "")


class RemoteLaneCase(guard.GuardCase):
    def setUp(self):
        super().setUp()
        self.remotes = {}
        for name, lane, bus, free, cpus in (("wardian", "3070", "0000:09:00", 7.5, 12),
                                             ("vesper", "3080ti", "0000:01:00", 15.0, 20)):
            host = Host(name, kind="ssh", up=True, cpus=cpus, groups=[list(range(cpus))], max_cpu_fraction=1,
                        reserve_cpus=0, max_mem_gb=24, gpu_lanes=[lane], gpu_pci_buses={lane: bus},
                        gpu_share_max=3, root=str(self.root / name))
            self.d.inv.hosts[name] = host
            remote = self.remotes[name] = FakeRemote(self, free)
            self.d.transports[name] = remote.transport
            launcher = guard.FakeKiller()
            launcher.name, launcher.python = "setsid", "python3"
            self.d.launchers[name] = launcher
        self.paths.hosts.write_text(self.paths.hosts.read_text()
                                    + '\n[hosts.wardian]\nkind="ssh"\ngpu_lanes=["3070"]\n'
                                    + '\n[hosts.vesper]\nkind="ssh"\ngpu_lanes=["3080ti"]\n')
        self.d.gpu.tick()   # opens both remote kernel watches

    def host_of(self, job):
        return self.row(job, "t")["host"]

    def queued(self, job, lane, vram, **kw):
        return self.pending(job, "t", 2, preempt=False, l3=False, gpu=lane, vram_gb=vram, **kw)

    def on(self, job, host, lane, vram=1):
        self.running(job, "t", 1, gpu=lane, vram_gb=vram)
        self.d.store.update("tasks", dict(job=job, name="t"), host=host, launcher="setsid")

    def prepared_env(self, job, host):
        view = self.d.job(job).tasks["t"]
        spec, _, _ = self.d.prepare(self.d.job(job), view, view.task, self.d.host(host), -1, Recorder())
        return spec


class VesperLaneTests(RemoteLaneCase):
    def test_a_spec_naming_the_lane_lands_on_vesper_with_its_card_selected(self):
        self.queued("v", "3080ti", 4)          # no hosts pin: the lane alone places it
        self.d.schedule()
        self.assertEqual(self.state("v", "t"), "running")
        self.assertEqual(self.host_of("v"), "vesper")
        spec = self.prepared_env("v", "vesper")
        self.assertEqual(spec["env"]["MESA_VK_DEVICE_SELECT"], "10de:2420!")   # lspci 10de:2420
        # The water/renderer open the adapter whose lower-cased name contains CUBARIUM_GPU.
        self.assertIn(spec["env"]["CUBARIUM_GPU"].lower(), "nvidia geforce rtx 3080 ti laptop gpu")
        self.assertEqual(spec["gpu_watch_lane"], "3080ti")
        self.assertTrue(spec["gpu_watch_unit"])

    def test_the_lane_requires_a_budget_and_always_shares(self):
        for budget in (None, 0, -2, True, float("nan")):
            with self.subTest(budget=budget), self.assertRaisesRegex(ValueError, "vram_gb"):
                Task("bad", ["true"], gpu="3080ti", vram_gb=budget)
        self.assertTrue(Task("t", ["true"], gpu="3080ti", vram_gb=2, gpu_share=False).gpu_share)
        spec = dict(gpu="3080ti", vram_gb=2)
        apply_spec(spec, self.d.ctx)
        self.assertTrue(spec["gpu_share"])
        with self.assertRaisesRegex(ValueError, "conflicts"):
            Task("bad", ["true"], gpu="3080ti", vram_gb=2, env={"MESA_VK_DEVICE_SELECT": "10de:2484!"})

    def test_nothing_lands_on_vesper_unnamed(self):
        vesper = self.d.host("vesper")
        for task in (Task("a", ["true"], gpu=True), Task("b", ["true"], gpu="5090", gpu_share=True, vram_gb=1),
                     Task("c", ["true"], gpu="5080", vram_gb=1), Task("d", ["true"], gpu="3070", vram_gb=1)):
            with self.subTest(gpu=task.gpu):
                self.assertFalse(could_ever_fit(task, vesper))
        self.assertFalse(could_ever_fit(Task("e", ["true"], gpu="3080ti", vram_gb=1), self.d.host("wardian")))
        self.assertFalse(could_ever_fit(Task("f", ["true"], gpu="3080ti", vram_gb=1), self.d.host("desktop")))
        self.queued("old", True, None)
        self.queued("w", "3070", 1)
        self.d.schedule()
        self.assertNotEqual(self.host_of("old"), "vesper")
        self.assertEqual(self.host_of("w"), "wardian")

    def test_vram_budget_stacks_declared_peaks_plus_the_3_gib_reserve(self):
        # 15 GiB free: two 6 GiB peaks + 3 GiB reserve = 15 fit exactly; a third would need 21.
        for i in range(3):
            self.queued(f"g{i}", "3080ti", 6, submitted=i)
        self.d.schedule()
        self.assertEqual([self.state(f"g{i}", "t") for i in range(3)], ["running", "running", "pending"])
        self.assertIn("3080ti VRAM", self.row("g2", "t")["reason"])
        self.assertIn("18 GiB budget + 3 GiB reserve", self.row("g2", "t")["reason"])

    def test_vram_just_short_of_the_reserve_waits(self):
        self.remotes["vesper"].free = 14.9
        self.queued("g0", "3080ti", 6, submitted=0)
        self.queued("g1", "3080ti", 6, submitted=1)
        self.d.schedule()
        self.assertEqual((self.state("g0", "t"), self.state("g1", "t")), ("running", "pending"))

    def test_share_count_limit_holds(self):
        self.d.host("vesper").gpu_share_max = 2
        for i in range(3):
            self.queued(f"g{i}", "3080ti", 1, submitted=i)
        self.d.schedule()
        self.assertEqual([self.state(f"g{i}", "t") for i in range(3)], ["running", "running", "pending"])
        self.assertIn("count limit", self.row("g2", "t")["reason"])

    def test_an_xid_on_vesper_is_noted_on_vespers_lane_and_holds_nothing(self):
        self.on("v", "vesper", "3080ti")
        self.on("w", "wardian", "3070")
        self.running("cpu", "t", 1)
        self.remotes["vesper"].lines = [VESPER_XID]
        self.d.gpu.tick()
        self.assertEqual((self.state("v", "t"), self.state("w", "t"), self.state("cpu", "t")),
                         ("running", "running", "running"))
        self.assertEqual(self.d.gpu.noted_lanes(), {"vesper-3080ti"})
        self.assertEqual(self.d.gpu.holds(), {})
        self.queued("v2", "3080ti", 1)
        self.queued("w2", "3070", 1)
        self.d.schedule()
        self.assertEqual((self.state("v2", "t"), self.state("w2", "t")), ("running", "running"))
        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            cli.print_gpu_lanes(self.d.store, self.paths)
        self.assertNotIn("HELD", out.getvalue())
        self.assertIn("wardian-3070: open", out.getvalue())

    def test_an_xid_on_an_unconfigured_bus_is_noted_on_vespers_lane(self):
        self.remotes["vesper"].lines = [OTHER_BUS_XID]
        self.d.gpu.tick()
        self.assertEqual(self.d.gpu.noted_lanes(), {"vesper-3080ti"})

    def test_status_lists_the_lane_and_its_kernel_watch(self):
        self.on("v", "vesper", "3080ti", vram=2)
        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            cli.print_gpu_lanes(self.d.store, self.paths)
        text = out.getvalue()
        self.assertIn("vesper-3080ti: open; running v/t (shared 2 GiB)", text)
        self.assertIn("ssh kernel watch: watching", text)

    def test_a_sleeping_laptop_makes_lane_tasks_wait_not_fail(self):
        vesper = self.d.host("vesper")
        vesper.up = False
        self.queued("v", "3080ti", 2)
        for _ in range(3):
            self.now[0] += 60
            self.d.gpu.tick()
            self.d.schedule()
        self.assertEqual(self.state("v", "t"), "pending")
        vesper.up = True
        self.d.gpu.tick()
        self.d.schedule()
        self.assertEqual((self.state("v", "t"), self.host_of("v")), ("running", "vesper"))

    def test_an_unresolvable_host_name_makes_lane_tasks_wait_not_fail(self):
        self.remotes["vesper"].down = True     # up by the last probe, but ssh fails right now
        self.queued("v", "3080ti", 2)
        self.d.schedule()
        self.assertEqual(self.state("v", "t"), "pending")
        self.assertIn("guard probes", self.row("v", "t")["reason"])
        self.remotes["vesper"].down = False
        self.d.schedule()
        self.assertEqual(self.state("v", "t"), "running")


class WardianUnchangedTests(RemoteLaneCase):
    def test_wardians_lane_places_selects_and_budgets_as_before(self):
        # 7.5 GiB free on the 8 GB card: a 4 GiB peak fits (4 + 3 <= 7.5), a second 1 GiB does not.
        self.queued("w0", "3070", 4, submitted=0)
        self.queued("w1", "3070", 1, submitted=1)
        self.d.schedule()
        self.assertEqual((self.state("w0", "t"), self.host_of("w0")), ("running", "wardian"))
        self.assertEqual(self.state("w1", "t"), "pending")
        self.assertIn("waiting for 3070 VRAM", self.row("w1", "t")["reason"])
        spec = self.prepared_env("w0", "wardian")
        self.assertEqual(spec["env"]["MESA_VK_DEVICE_SELECT"], "10de:2484!")
        self.assertEqual(spec["env"]["CUBARIUM_GPU"], "3070")
        self.assertEqual(spec["gpu_watch_lane"], "3070")

    def test_an_xid_on_wardian_is_noted_only_on_wardian(self):
        self.on("v", "vesper", "3080ti")
        self.on("w", "wardian", "3070")
        self.remotes["wardian"].lines = [guard.XID_LINE]
        self.d.gpu.tick()
        self.assertEqual(self.d.gpu.noted_lanes(), {"wardian-3070"})
        self.assertEqual((self.state("w", "t"), self.state("v", "t")), ("running", "running"))


class SimBenchLaneTests(guard.unittest.TestCase):
    def setUp(self):
        sys.path.insert(0, str(SIM_BENCH))
        self.addCleanup(sys.path.remove, str(SIM_BENCH))
        import tomllib
        self.hosts = tomllib.loads(HOSTS_TOML.read_text())["hosts"]

    def test_hosts_toml_gives_vesper_the_lane_and_eidolon_its_amd_lane(self):
        import submit
        self.assertEqual(submit.host_lane(self.hosts, "vesper"), "3080ti")
        self.assertEqual(submit.host_lane(self.hosts, "wardian"), "3070")
        # LABD-EIDOLON-GPU (2026-12-05): eidolon's RX 5600 XT, a basic-renders lane sim-bench refuses.
        self.assertEqual(submit.host_lane(self.hosts, "eidolon"), "5600xt")
        self.assertIsNone(submit.host_lane(self.hosts, "desktop"))   # local lanes are never "remote"
        plan = submit.lane_plan("3080ti")
        self.assertEqual((plan["lane"], plan["select"]), ("3080ti", "10de:2420!"))

    def test_the_runner_accepts_only_the_lanes_card(self):
        from reduce import check_gpu_summary
        end = dict(device="NVIDIA GeForce RTX 3080 Ti Laptop GPU (Vulkan)", gpu_off=False, measured_ticks=4,
                   gpu=dict(gpu_ticks=4, cpu_ticks=0, gpu_ms=1.0), phases_ms_per_tick={"gpu.follow": 0.1})
        import submit
        check_gpu_summary("arm", end, 4, submit.lane_plan("3080ti")["device"])
        with self.assertRaisesRegex(ValueError, "expected an active"):
            check_gpu_summary("arm", dict(end, device="Intel(R) Iris(R) Xe Graphics (ADL GT2)"), 4,
                              submit.lane_plan("3080ti")["device"])
        with self.assertRaisesRegex(ValueError, "expected an active"):
            check_gpu_summary("arm", end, 4, "RTX 5090")

    def test_cpu_arms_use_the_requested_workers_and_complete_every_tick_on_cpu(self):
        from reduce import check_cpu_summary
        probe = dict(threads=8, ticks=4)
        start = dict(sim_threads=8)
        end = dict(threads=8, backend="Cpu", device=None, gpu_off=False, measured_ticks=4,
                   gpu=dict(cpu_ticks=4, gpu_ticks=0))
        check_cpu_summary("arm", start, end, probe)
        for change in (dict(measured_ticks=3), dict(backend="Gpu"), dict(device="some GPU"),
                       dict(gpu=dict(cpu_ticks=3, gpu_ticks=1)), dict(gpu={}), dict(threads=6)):
            with self.subTest(change=change), self.assertRaises(ValueError):
                check_cpu_summary("arm", start, dict(end, **change), probe)
        with self.assertRaisesRegex(ValueError, "workers"):
            check_cpu_summary("arm", dict(sim_threads=6), end, probe)

    def test_remote_report_identifies_the_measured_device_and_both_saves(self):
        card = "NVIDIA GeForce RTX 3080 Ti Laptop GPU (Vulkan)"
        end = dict(kind="summary", device=card, gpu_off=False, measured_ticks=4, ms_per_tick=3.0,
                   gpu=dict(gpu_ticks=4, cpu_ticks=0, gpu_ms=1.0, readback_wait_ms=0.3,
                            upload_ms=0.1, scatter_ms=0.1), phases_ms_per_tick={"gpu.follow": 0.3})
        arms = [dict(name=role, role=role, rain="dry", commit=role, save=save)
                for role, save in (("base", "save"), ("tip", "save-tip"))]
        plan = dict(label="pair", arms=arms, water="gpu", remote_gpu=dict(device="3080 Ti"),
                    probe=dict(threads=8, warm_ticks=1, ticks=4, window=4), overlay={},
                    save_label="first", tip_save_label="second")
        with tempfile.TemporaryDirectory() as folder:
            out = Path(folder)
            (out / "arms").mkdir()
            (out / "manifest.json").write_text(json.dumps(plan))
            (out / "host.json").write_text(json.dumps(dict(host="vesper", cpu="x", nproc=8, groups="0")))
            for arm, tick in zip(arms, (10, 20)):
                record = json.dumps(dict(kind="start", tick=tick)) + "\n" + json.dumps(end) + "\n"
                (out / "arms" / f"{arm['name']}.jsonl").write_text(record)
            done = subprocess.run([sys.executable, str(SIM_BENCH / "reduce.py"), str(out)],
                                  capture_output=True, text=True, timeout=30)
            self.assertEqual(done.returncode, 0, done.stderr)
            report = (out / "table.txt").read_text()
            self.assertIn(card, report)
            self.assertIn("first at tick 10", report)
            self.assertIn("second at tick 20", report)
            self.assertNotIn("5090", report)
            self.assertNotIn("identical bytes", report)
