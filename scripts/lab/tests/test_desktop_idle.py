"""The 5080 while the desktop is idle (Wrysk 2026-12-13: "if my pc is idle then the 5080 is always free").
Expectations come from the brief, not from the code's output:

- idle means hypridle's idle file ([lab] desktop_idle_file) exists AND a process named hypridle runs
  (/proc/*/comm): a stale file alone never opens the card; GpuGuard.desktop_idle() caches its reading
  for 5 s of the daemon clock, read_desktop_idle() does not;
- GpuGuard.tick() sets Host.display_shared to that state and emits desktop-idle / desktop-active on change;
- while idle the 5080 needs no allow marker, the Godot app does not close it, and shared tasks moved
  there stay shared (up to gpu_share_max, each within free VRAM minus the peers' peaks and 3 GiB);
  the owner's own compute (in_use) still closes it, a timing never moves there, an exclusive holder
  still blocks it;
- coming back stops nothing; new work follows the old rules (marker, app, one task at a time).

Built on FallbackTests (tests/test_gpu_fallback.py: nvidia-smi and pgrep faked at labkit.gpuguard's
subprocess.run, a loopback ComfyUI, the real scheduler and launch path). The idle file is a temp file;
hypridle is faked at the /proc boundary: Path("/proc").glob reads a temp directory of <pid>/comm files.
"""

import os
import pathlib
from unittest.mock import patch

import test_gpu_fallback as fb
from test_any_card import DESKTOP_GPUS, pmon

REAL_GLOB = pathlib.Path.glob


class DesktopIdleTests(fb.FallbackTests):
    def setUp(self):
        super().setUp()
        self.desktop = self.d.host("desktop")
        self.allow.unlink()   # the marker is absent unless a test says otherwise
        self.idle_file = self.paths.state / "desktop-idle"
        self.d.inv.lab["desktop_idle_file"] = str(self.idle_file)
        # A fake /proc: other processes always run; hypridle only when a test starts it.
        self.proc = self.root / "proc"
        for pid, comm in (("1", "systemd"), ("77", "Hyprland"), ("91", "hypridle-ish")):
            (self.proc / pid).mkdir(parents=True)
            (self.proc / pid / "comm").write_text(comm + "\n")
        proc = self.proc

        def glob(path, pattern, *args, **kw):
            return REAL_GLOB(proc if str(path) == "/proc" else path, pattern, *args, **kw)
        scan = patch.object(pathlib.Path, "glob", glob)
        scan.start()
        self.addCleanup(scan.stop)
        self.comfy.running = 1   # the 5090 is refused for VRAM (2 GiB free): shared tasks look for the 5080

    # ------------------------------------------------------------------ helpers
    def hypridle(self, running):
        comm = self.proc / "4242" / "comm"
        if running:
            comm.parent.mkdir(exist_ok=True)
            comm.write_text("hypridle\n")
        elif comm.exists():
            comm.unlink()

    def away(self):
        """Wrysk leaves: hypridle runs and has touched its file; labd ticks."""
        self.hypridle(True)
        self.idle_file.touch()
        self.later(6)
        self.d.gpu.tick()

    def back(self):
        """Wrysk returns: hypridle removes the file on input; labd ticks past the 5 s cache."""
        self.idle_file.unlink()
        self.later(6)
        self.d.gpu.tick()

    def later(self, seconds):
        self.now[0] += seconds

    def reason(self, job):
        return self.row(job, "t")["reason"] or ""

    # ------------------------------------------------------------------ what counts as idle
    def test_idle_needs_both_the_file_and_a_running_hypridle(self):
        for has_file, running, idle in ((True, False, False), (False, True, False), (True, True, True)):
            with self.subTest(file=has_file, hypridle=running):
                self.idle_file.unlink(missing_ok=True)
                if has_file:
                    self.idle_file.touch()
                self.hypridle(running)
                self.assertIs(bool(self.d.gpu.read_desktop_idle()), idle)

    def test_a_stale_idle_file_without_hypridle_never_opens_the_5080(self):
        self.idle_file.touch()   # left behind by a hypridle that crashed
        self.later(6)
        self.d.gpu.tick()
        self.assertFalse(self.desktop.display_shared)
        self.assertEqual(self.events("desktop-idle"), [])
        self.shared("waits")
        self.passes()
        self.assert_stays("waits")
        self.assertIn("5080: closed to agents", self.reason("waits"))

    def test_the_default_idle_file_is_under_xdg_runtime_dir(self):
        del self.d.inv.lab["desktop_idle_file"]
        run = self.root / "run"
        run.mkdir()
        self.hypridle(True)
        with patch.dict(os.environ, {"XDG_RUNTIME_DIR": str(run)}):
            self.assertFalse(self.d.gpu.read_desktop_idle())
            (run / "desktop-idle").touch()
            self.assertTrue(self.d.gpu.read_desktop_idle())

    def test_the_idle_reading_is_cached_for_5_seconds_of_the_daemon_clock(self):
        self.hypridle(True)
        self.idle_file.touch()
        self.assertTrue(self.d.gpu.desktop_idle())
        self.idle_file.unlink()
        self.later(4)
        self.assertTrue(self.d.gpu.desktop_idle())        # within 5 s: the cached reading
        self.assertFalse(self.d.gpu.read_desktop_idle())  # the uncached read sees the change
        self.later(2)
        self.assertFalse(self.d.gpu.desktop_idle())       # 6 s on: read again
        self.idle_file.touch()
        self.later(4)
        self.assertFalse(self.d.gpu.desktop_idle())       # a cached "not idle" holds as well
        self.later(2)
        self.assertTrue(self.d.gpu.desktop_idle())

    # ------------------------------------------------------------------ while idle
    def test_idle_opens_the_5080_without_the_marker_and_says_so_once(self):
        self.away()
        self.later(6)
        self.d.gpu.tick()   # still idle: no second event
        self.assertTrue(self.desktop.display_shared)
        idle, = self.events("desktop-idle")
        self.assertEqual(idle["host"], "desktop")
        self.assertTrue(self.d.gpu.allow_5080())
        self.shared("render")
        self.passes()
        self.assertEqual(self.state("render", "t"), "running")
        self.assertEqual(self.spec("render")["gpu"], "5080")

    def test_idle_the_running_app_does_not_close_the_5080(self):
        self.allow.touch()   # only the app could close it
        self.game = True
        self.away()
        self.shared("render")
        self.passes()
        self.assertEqual(self.state("render", "t"), "running")
        self.assertEqual(self.spec("render")["gpu"], "5080")
        self.assertNotIn("Godot app", self.reason("render"))

    def test_idle_shared_tasks_share_the_5080_up_to_the_share_count(self):
        self.desktop.gpu_share_max = 2
        self.away()
        for index, job in enumerate(("a", "b", "c")):
            self.shared(job, vram=1, submitted=index + 1)   # 3 x (1 GiB) + 3 GiB fits the 12 GiB free
        self.passes()
        self.assertEqual([j for j, _ in self.prepared], ["a", "b"])
        for job in ("a", "b"):
            spec = self.spec(job)
            self.assertEqual((spec["gpu"], spec["gpu_share"]), ("5080", True))
        self.assertEqual(self.state("c", "t"), "pending")
        self.assertNotEqual(self.spec("c")["gpu"], "5080")

    def test_idle_each_shared_task_needs_the_peers_peaks_plus_its_own_plus_3_gib(self):
        self.free["5080"] = 10.9   # first: 4 + 3 fits; second: 4 + 4 + 3 = 11 does not
        self.away()
        self.shared("first", submitted=1)
        self.shared("second", submitted=2)
        self.passes()
        self.assertEqual([j for j, _ in self.prepared], ["first"])
        self.assertEqual(self.state("second", "t"), "pending")
        self.assertIn("5080 VRAM", self.reason("second"))
        self.free["5080"] = 11.0
        self.passes(1)
        self.assertEqual(self.state("second", "t"), "running")
        self.assertEqual(self.spec("second")["gpu"], "5080")

    def test_idle_the_owners_own_compute_still_closes_the_5080(self):
        self.desktop.gpu_pci_buses = {"5090": "0000:01:00", "5080": "0000:03:00"}
        self.d.inv.lab["gpu_in_use_hold_s"] = 120
        self.away()
        self.d.gpu.record_use(self.desktop, dict(gpus=DESKTOP_GPUS, pmon=pmon((1, 31, 90, 6000, "blender")),
                                                 ours=[]), self.now[0])
        self.shared("waits")
        self.passes()
        self.assert_stays("waits")
        self.assertIn("in use by", self.reason("waits"))

    def test_idle_a_timing_task_never_moves_to_the_5080(self):
        self.away()
        self.shared("timed", meta=dict(timing="run-timing"))
        self.passes()
        self.assert_stays("timed")

    def test_idle_an_exclusive_5080_holder_still_keeps_shared_tasks_off(self):
        self.away()
        self.running("display", "t", 1, gpu="5080", vram_gb=2)   # not shared
        self.shared("waits")
        self.passes()
        self.assert_stays("waits")

    # ------------------------------------------------------------------ coming back
    def test_coming_back_stops_nothing_and_the_5080_takes_one_task_at_a_time_again(self):
        self.allow.touch()   # the marker stays: only the one-task rule can refuse the second
        self.away()
        self.shared("first", submitted=1)
        self.passes()
        self.assertEqual((self.state("first", "t"), self.spec("first")["gpu"]), ("running", "5080"))
        self.back()
        self.assertFalse(self.desktop.display_shared)
        active, = self.events("desktop-active")
        self.assertEqual(active["host"], "desktop")
        self.assertEqual(self.state("first", "t"), "running")
        self.assertEqual(self.kills(), [])
        self.prepared.clear()   # what starts from here on
        self.shared("second", submitted=2)
        self.passes()
        self.assertEqual(self.state("second", "t"), "pending")
        self.assertEqual(self.prepared, [])
        self.assertNotEqual(self.spec("second")["gpu"], "5080")
        self.assertEqual([e["job"] for e in self.events("gpu-moved")], ["first"])

    def test_coming_back_the_marker_and_the_app_close_the_5080_again(self):
        for case in ("no-marker", "app-running"):
            with self.subTest(case=case):
                if case == "app-running":
                    self.allow.touch()
                    self.game = True
                self.away()
                self.back()
                self.shared(case)
                self.passes()
                self.assert_stays(case)
                self.assertIn("closed to agents" if case == "no-marker" else "Godot app", self.reason(case))


# DesktopIdleTests reuses FallbackTests' fixture; its own tests run in tests/test_gpu_fallback.py, not here.
for _name in [n for n in dir(fb.FallbackTests) if n.startswith("test_") and n not in DesktopIdleTests.__dict__]:
    setattr(DesktopIdleTests, _name, None)
