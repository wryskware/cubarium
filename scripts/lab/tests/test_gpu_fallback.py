"""The 5080 fallback (LABD-5080, Wrysk 2026-12-04): a shared 5090 task moves to the 5080 by itself when
the 5090 lacks its VRAM (LAB-UNBLOCK 2026-12-06: whoever holds it; it was "while ComfyUI holds the
5090"), as long as the Godot app is closed and the allow-5080 marker exists. Expectations come from the
briefs (/build/scratch/SIM-3X/briefs/labd-5080-fallback.md, LAB-UNBLOCK), not from the code's output.
The other lanes of the fallback: tests/test_gpu_fallback_lanes.py.

Fakes at the boundaries only: nvidia-smi free memory per card and pgrep for the app
(labkit.gpuguard's subprocess.run), a loopback ComfyUI (/queue, /system_stats, /free), and the
unit launcher. The scheduler, guard, evictions client and launch path are labd's own.
"""

import contextlib
from http.server import BaseHTTPRequestHandler, HTTPServer
import io
import json
import subprocess
from threading import Thread
from unittest.mock import Mock, patch

import test_gpu_guard as guard
from labkit import cli, evict
from labkit.core import GPU_DEVICES, Task
from labkit.daemon import Daemon
from labkit.gpuguard import apply_spec
from labkit.transfer import Recorder

GIB = 1024**3
SELECT_5090 = "10de:2b85!"
SELECT_5080 = "10de:2c02!"


class FakeComfy:
    """ComfyUI's HTTP surface: a queue, the 5090's free memory and what its own process keeps there."""

    def __init__(self):
        self.running, self.pending = 0, 0
        self.free_gb, self.held_gb = 2, 0
        comfy = self

        class Handler(BaseHTTPRequestHandler):
            def do_GET(self):
                if self.path == "/queue":
                    body = {"queue_running": [["x"]] * comfy.running, "queue_pending": [["y"]] * comfy.pending}
                else:
                    body = {"devices": [
                        dict(name="cuda:0 NVIDIA GeForce RTX 5090", vram_total=32 * GIB,
                             vram_free=int(comfy.free_gb * GIB), torch_vram_total=int(comfy.held_gb * GIB)),
                        dict(name="cuda:1 NVIDIA GeForce RTX 5080", vram_total=16 * GIB, vram_free=12 * GIB,
                             torch_vram_total=0)]}
                self.reply(body)

            def do_POST(self):
                self.rfile.read(int(self.headers["Content-Length"]))
                self.reply({})

            def reply(self, body):
                self.send_response(200)
                self.end_headers()
                self.wfile.write(json.dumps(body).encode())

            def log_message(self, *_):
                pass

        self.server = HTTPServer(("127.0.0.1", 0), Handler)
        self.url = f"http://127.0.0.1:{self.server.server_port}"
        self.thread = Thread(target=self.server.serve_forever, kwargs={"poll_interval": 0.01})
        self.thread.start()

    def close(self):
        self.server.shutdown()
        self.thread.join(timeout=2)
        self.server.server_close()


class Clock:
    def __init__(self):
        self.now = 0.0

    def __call__(self):
        return self.now

    def advance(self, seconds):
        self.now += seconds


class FallbackTests(guard.GuardCase):
    def setUp(self):
        super().setUp()
        host = self.d.host("desktop")
        host.gpu_lanes = ["5090", "5080"]
        self.paths.hosts.write_text('[hosts.desktop]\ncpus = 8\ngroups = [[0,1,2,3],[4,5,6,7]]\n'
                                    'gpu_lanes = ["5090", "5080"]\n')
        # The cards as nvidia-smi reports them (GiB free) and whether the Godot app runs.
        self.free = {"5090": 2.0, "5080": 12.0}
        self.game = False
        # The 5080 is open to agents (the allow marker cargo-slot.sh checks exists).
        self.allow = self.paths.state / "allow-5080"
        self.allow.touch()
        self.d.inv.lab["gpu_5080_allow_file"] = str(self.allow)
        probe = patch("labkit.gpuguard.subprocess.run", side_effect=self.probe)
        probe.start()
        self.addCleanup(probe.stop)
        self.comfy = FakeComfy()
        self.addCleanup(self.comfy.close)
        self.clock = Clock()
        self.d.evictions = evict.Evictions(self.d.pool, self.d.events.emit, Mock(), self.clock, self.clock.advance)
        host.evict = evict.parse("desktop", [dict(name="comfyui", kind="comfyui", url=self.comfy.url, gpu="5090")])
        # The real launch path down to the unit start: what was handed to prepare, and the started units.
        self.prepared = []
        self.d.launch = Daemon.launch.__get__(self.d)
        self.d.prepare = self.fake_prepare
        self.d.gpu.launched = Mock()
        self.freezer.start = Mock()
        self.freezer.python = "python3"

    def probe(self, argv, **kw):
        if argv[0] == "nvidia-smi":
            lane = {"0": "5090", "1": "5080"}[argv[argv.index("-i") + 1]]
            return subprocess.CompletedProcess(argv, 0, str(int(self.free[lane] * 1024)), "")
        self.assertEqual(argv[:2], ["pgrep", "-f"])
        return subprocess.CompletedProcess(argv, 0 if self.game else 1, "42" if self.game else "", "")

    def fake_prepare(self, job, view, task, host, group, transport):
        self.prepared.append((job.id, task))
        return {"cwd": str(self.paths.state)}, {"lab": str(self.paths.state), "taskwrap": "fake"}, []

    # ------------------------------------------------------------------ helpers
    def shared(self, job, vram=4, **kw):
        kw.setdefault("env", {"MESA_VK_DEVICE_SELECT": SELECT_5090})
        return self.pending(job, "t", 2, preempt=False, l3=False, gpu=kw.pop("gpu", "5090"),
                            gpu_share=kw.pop("gpu_share", True), vram_gb=vram, **kw)

    def passes(self, n=2):
        """labd's passes: the first asks ComfyUI (the HTTP runs on the pool), the next reads the answer."""
        for _ in range(n):
            self.d.schedule()
            for future, _ in list(self.d.evictions.pending.values()):
                future.result(timeout=5)

    def spec(self, job, name="t"):
        return json.loads(self.row(job, name)["spec"])

    def assert_stays(self, job):
        self.assertEqual(self.state(job, "t"), "pending")
        self.assertEqual(self.prepared, [])
        spec = self.spec(job)
        self.assertNotEqual(spec["gpu"], "5080")
        self.assertNotIn("gpu_moved", spec["meta"])
        self.assertEqual(self.events("gpu-moved"), [])

    # ------------------------------------------------------------------ the move
    def test_busy_comfyui_moves_a_refused_shared_task_to_the_5080_with_the_5080_contract(self):
        self.comfy.running, self.comfy.pending = 1, 3
        self.shared("mc-render")
        self.passes()
        self.assertEqual(self.state("mc-render", "t"), "running")
        (job, task), = self.prepared
        self.assertEqual((job, task.gpu, task.gpu_share), ("mc-render", "5080", False))
        self.assertEqual(task.env["MESA_VK_DEVICE_SELECT"], SELECT_5080)
        # The running row says 5080 from now on, so the 5080's guards read it as theirs.
        spec = self.spec("mc-render")
        self.assertEqual((spec["gpu"], spec["gpu_share"]), ("5080", False))
        reason = self.row("mc-render", "t")["reason"]
        self.assertIn("moved from the 5090 to the 5080", reason)
        moved, = self.events("gpu-moved")
        self.assertEqual((moved["job"], moved["lane"]), ("mc-render", "5080"))
        self.assertIn("5090", moved["why"])

    def test_a_5090_short_of_vram_moves_the_task_whoever_holds_the_memory(self):
        # LAB-UNBLOCK (2026-12-06): the 5090 lacking the VRAM is the trigger; who holds it is only the note.
        # 2 GiB free; 4 GiB + 3 GiB reserve needed.
        for holder in ("comfyui-idle-holding", "nothing-known", "no-comfyui"):
            with self.subTest(holder=holder):
                self.comfy.held_gb = 20 if holder == "comfyui-idle-holding" else 0
                if holder == "no-comfyui":
                    self.d.host("desktop").evict = ()
                self.shared("godot")
                self.passes(1)
                self.assertEqual(self.state("godot", "t"), "running")
                self.assertEqual(self.spec("godot")["gpu"], "5080")
                self.assertIn("the 5090 lacks the VRAM", self.row("godot", "t")["reason"])
                self.d.store.x("DELETE FROM tasks")
                self.d.store.x("DELETE FROM jobs")
                self.prepared.clear()

    def test_moved_task_opens_the_5080_and_keeps_the_5090_lanes_water(self):
        self.comfy.running = 1
        spec = dict(kind="command", argv=["true"], gpu="5090", gpu_share=True, vram_gb=4,
                    env={"MESA_VK_DEVICE_SELECT": SELECT_5090})
        apply_spec(spec, self.d.ctx)
        self.job("water", **spec)
        self.d.add_tasks(self.d.job("water"), self.d.kinds["command"].plan(self.d.job("water"), self.d.ctx))
        name = self.d.store.one("SELECT name FROM tasks WHERE job='water'")["name"]
        self.passes()
        self.assertEqual(self.state("water", name), "running")
        job = self.d.job("water")
        view = job.tasks[name]
        launch, _, _ = Daemon.prepare(self.d, job, view, view.task, self.d.host("desktop"), -1, Recorder())
        env = launch["env"]
        self.assertEqual(env["MESA_VK_DEVICE_SELECT"], GPU_DEVICES["5080"])
        self.assertEqual(env["CUBARIUM_GPU"], "5080")
        self.assertNotEqual(env.get("CUBARIUM_WATER_GPU"), "off")
        self.assertTrue(launch["gpu_watch_unit"])   # the 5080's task-local watchdog

    def test_a_moved_task_is_under_the_5080_watchdog(self):
        self.comfy.running = 1
        self.shared("render")
        self.passes()
        self.assertEqual(self.state("render", "t"), "running")
        self.free["5080"] = 1.4   # under the 1.5 GiB floor
        self.d.gpu.tick()
        self.assertEqual(self.kills(), [("kill", [self.row("render", "t")["unit"]], 10.0)])
        self.assertEqual(self.state("render", "t"), "pending")   # LAB-REQUEUE: requeued by itself
        self.assertIn("5080 VRAM watchdog", self.row("render", "t")["reason"])

    def test_the_5080_lane_stays_one_task_at_a_time(self):
        self.comfy.running = 1
        self.shared("first", submitted=1)
        self.shared("second", submitted=2)
        self.passes()
        self.assertEqual([j for j, _ in self.prepared], ["first"])
        self.assertEqual(self.state("second", "t"), "pending")
        self.assertNotEqual(self.spec("second")["gpu"], "5080")

    def test_a_requeued_moved_task_asks_for_the_5090_again(self):
        self.comfy.running = 1
        self.shared("retry")
        self.passes()
        self.assertEqual(self.spec("retry")["gpu"], "5080")
        self.d.store.update("tasks", dict(job="retry", name="t"), state="pending", reason="requeued")
        self.comfy.running, self.free["5090"] = 0, 24
        self.prepared.clear()
        self.passes(1)
        (_, task), = self.prepared
        self.assertEqual((task.gpu, task.gpu_share, task.env["MESA_VK_DEVICE_SELECT"]), ("5090", True, SELECT_5090))

    def test_gpu_status_says_the_task_was_moved_and_why(self):
        self.comfy.running = 1
        self.shared("shown")
        self.passes()
        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            cli.print_gpu_lanes(self.d.store, self.paths)
        line = next(l for l in out.getvalue().splitlines() if l.startswith("desktop-5080"))
        self.assertIn("shown/t", line)
        self.assertIn("moved from the 5090: the 5090 lacks the VRAM", line)

    # ------------------------------------------------------------------ no move
    def test_without_the_allow_marker_the_5080_is_never_used_and_the_reason_says_so(self):
        self.allow.unlink()
        self.comfy.running = 1
        self.shared("waits")
        self.passes()
        self.assert_stays("waits")
        reason = self.row("waits", "t")["reason"]
        self.assertIn("waiting for 5090 VRAM", reason)
        self.assertIn("5080: closed to agents (no allow-5080 marker)", reason)
        self.allow.touch()
        self.passes(1)
        self.assertEqual(self.spec("waits")["gpu"], "5080")

    def test_running_app_keeps_the_task_waiting_and_says_why(self):
        self.comfy.running, self.game = 1, True
        self.shared("waits")
        self.passes()
        self.assert_stays("waits")
        self.assertIn("Godot app", self.row("waits", "t")["reason"])
        self.game = False
        self.passes(1)
        self.assertEqual(self.state("waits", "t"), "running")

    def test_the_5080_needs_the_declared_memory_plus_3_gib(self):
        self.comfy.running = 1
        self.free["5080"] = 6.9   # 4 + 3 = 7 needed
        self.shared("waits")
        self.passes()
        self.assert_stays("waits")
        self.assertIn("5080 VRAM", self.row("waits", "t")["reason"])
        self.free["5080"] = 7.0
        self.passes(1)
        self.assertEqual(self.state("waits", "t"), "running")

    def test_a_busy_5080_lane_blocks_the_move(self):
        self.comfy.running = 1
        self.running("display", "t", 1, gpu="5080", vram_gb=2)
        self.shared("waits")
        self.passes()
        self.assert_stays("waits")

    def test_never_moved_exclusive_timing_and_opted_out_tasks(self):
        self.comfy.running = 1
        cases = {
            "exclusive": dict(gpu_share=False),
            "work-before-timing": dict(meta=dict(timing="run-timing")),
            "timing-phase": dict(gpu_share=True, meta=dict(timing_for="run")),
            "timing-job": dict(spec=dict(timing=["measure"])),
            "pinned": dict(gpu_fallback=False),
        }
        for job, kw in cases.items():
            with self.subTest(job=job):
                if job == "exclusive":
                    self.free["5090"] = 2   # an exclusive 5090 task is admitted by slot, not VRAM: fill the slot
                    self.running("holder", "t", 1, gpu="5090")
                if job == "timing-phase":
                    self.running(job, "run", 1)   # its work phase ran here
                    self.end(job, "run")
                self.shared(job, **kw)
                self.passes()
                self.assert_stays(job)
                self.d.store.x("DELETE FROM tasks")
                self.d.store.x("DELETE FROM jobs")

    def test_a_5090_refusal_that_is_not_memory_never_moves(self):
        # The share count is full (3 shared tasks running): ComfyUI's state does not matter.
        self.comfy.running = 1
        self.free["5090"] = 30
        for index in range(3):
            self.running(f"peer{index}", "t", 1, gpu="5090", gpu_share=True, vram_gb=1)
        self.shared("waits")
        self.passes()
        self.assert_stays("waits")

    def test_a_task_that_names_the_5080_behaves_as_before(self):
        self.comfy.running = 1
        self.pending("named", "t", 1, preempt=False, l3=False, gpu="5080", vram_gb=2,
                     env={"MESA_VK_DEVICE_SELECT": SELECT_5080})
        self.passes()
        (_, task), = self.prepared
        self.assertEqual(task.gpu, "5080")
        self.assertNotIn("gpu_moved", task.meta)
        self.assertEqual(self.events("gpu-moved"), [])

    def test_gpu_fallback_must_be_a_boolean(self):
        with self.assertRaises(ValueError):
            Task(name="t", argv=["true"], gpu="5090", gpu_share=True, vram_gb=1, gpu_fallback="no")
