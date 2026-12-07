"""On-demand eviction using a loopback ComfyUI fake and labd's fake placements."""

from http.server import BaseHTTPRequestHandler, HTTPServer
import json
import socket
from threading import Event, Thread
from unittest.mock import Mock, patch

import pytest

from labkit import evict
from labkit.daemon import Daemon
from labkit.hosts import Inventory
from labkit.store import read_events
import test_fair


GIB = 1024**3
FREE = {"unload_models": True, "free_memory": True}


class Clock:
    now = 0

    def __call__(self):
        return self.now

    def advance(self, seconds):
        self.now += seconds


class Comfy:
    def __init__(self):
        self.queue = {"queue_running": [], "queue_pending": []}
        self.queue_status = 200
        self.release_status = 200
        self.samples = iter(())
        self.free = GIB
        self.trace = []
        self.slow = False
        self.resume = Event()
        self.entered = Event()
        comfy = self

        class Handler(BaseHTTPRequestHandler):
            def do_GET(self):
                comfy.trace.append(self.path)
                if self.path == "/queue":
                    if comfy.slow:
                        comfy.entered.set()
                        comfy.resume.wait(1)
                    self.reply(comfy.queue_status, comfy.queue)
                else:
                    assert self.path == "/system_stats"
                    comfy.free = next(comfy.samples, comfy.free)
                    self.reply(200, {"devices": [
                        dict(name="RTX 5080", vram_free=GIB, vram_total=16 * GIB),
                        dict(name="cuda:0 NVIDIA RTX 5090", vram_free=comfy.free, vram_total=32 * GIB),
                    ]})

            def do_POST(self):
                body = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
                comfy.trace.append((self.path, body))
                self.reply(comfy.release_status, b"")

            def reply(self, status, body):
                try:
                    self.send_response(status)
                    self.end_headers()
                    self.wfile.write(body if isinstance(body, bytes) else json.dumps(body).encode())
                except (BrokenPipeError, ConnectionResetError):
                    pass

            def log_message(self, *_):
                pass

        self.server = HTTPServer(("127.0.0.1", 0), Handler)
        self.url = f"http://127.0.0.1:{self.server.server_port}"
        self.thread = Thread(target=self.server.serve_forever, kwargs={"poll_interval": 0.01})
        self.thread.start()

    def close(self):
        self.resume.set()
        self.server.shutdown()
        self.thread.join(timeout=2)
        self.server.server_close()
        assert not self.thread.is_alive()

    @property
    def posts(self):
        return [item for item in self.trace if isinstance(item, tuple)]


@pytest.fixture
def comfy():
    endpoint = Comfy()
    try:
        yield endpoint
    finally:
        endpoint.close()


def config(url):
    return dict(name="comfyui", kind="comfyui", url=url, gpu="5090")


def test_idle_release_is_rate_limited_from_the_post(comfy):
    clock = Clock()
    client = evict.ComfyUI(evict.Config(**config(comfy.url)), Mock(), clock=clock)
    assert client.release(deadline=4).accepted
    clock.advance(59)
    assert not client.release(deadline=63).requested
    assert comfy.trace == ["/queue", ("/free", FREE)]
    clock.advance(1)
    assert client.release(deadline=64).accepted
    assert comfy.posts == [("/free", FREE)] * 2


@pytest.fixture
def lab(request):
    # Reuse the placement fixture's temp state and CPU fake, restoring the real
    # launch path for GPU tests while intercepting prepare and launcher.start.
    case = test_fair.FairTests(methodName="runTest")
    request.addfinalizer(case.doCleanups)
    case.setUp()
    return case


def configure(lab, url):
    clock = Clock()
    lab.log = Mock()
    lab.d.evictions = evict.Evictions(lab.d.pool, lab.d.events.emit, lab.log, clock, clock.advance)
    lab.d.host("desktop").evict = evict.parse("desktop", [config(url)])
    return clock


def schedule(lab, memory):
    with patch("labkit.daemon.mem_available_gb", return_value=memory):
        lab.d.schedule()


def reason(lab, job):
    return lab.d.store.one("SELECT reason FROM tasks WHERE job=?", job)["reason"]


def flush(lab):
    for future, _ in lab.d.evictions.pending.values():
        future.result(timeout=2)


def releases(lab):
    records, _ = read_events(lab.paths.events)
    return [record for record in records if record["event"] == "evict-release"]


def fake_start(lab, trace):
    lab.d.launch = Daemon.launch.__get__(lab.d)
    lab.d.prepare = Mock(return_value=({"cwd": str(lab.paths.state)}, {"lab": ".", "taskwrap": "fake"}, []))
    lab.d.gpu.launched = Mock()
    lab.d.launchers["desktop"].start = Mock(side_effect=lambda *args, **kw: trace.append("launch"))


def test_live_memory_only_requests_for_the_task_that_does_not_fit(lab, comfy):
    configure(lab, comfy.url)
    lab.task("large", "run", mem_gb=8)
    lab.task("small", "run", mem_gb=2)
    schedule(lab, 4)
    assert lab.launched == [("small", "run", "desktop")]
    flush(lab)
    schedule(lab, 4)
    assert reason(lab, "large") == "waiting for 8 GB live memory on desktop; asked comfyui to release"
    assert comfy.posts == [("/free", FREE)]
    record, = releases(lab)
    assert (record["job"], record["trigger"], record["request"]) == ("large", "live-memory", FREE)
    schedule(lab, 14)
    assert lab.launched[-1] == ("large", "run", "desktop")


@pytest.mark.parametrize("where", ["fits", "unconfigured", "remote"])
def test_no_socket_without_local_demand(lab, comfy, where):
    if where != "unconfigured":
        configure(lab, comfy.url)
    if where == "remote":
        lab.remote(gpu_lanes=["5090"])
        lab.d.host("far").up = True
        # gpu_fallback = false: the 5090 alone, as before (gpu = true otherwise asks for any card and shares).
        lab.task("job", "run", hosts=["far"], gpu=True, gpu_fallback=False, mem_gb=8)
        schedule(lab, 4)
        assert lab.launched == [("job", "run", "far")]
    elif where == "fits":
        lab.task("job", "run", mem_gb=2)
        schedule(lab, 4)
        assert lab.launched == [("job", "run", "desktop")]
    else:
        fake_start(lab, comfy.trace)
        lab.task("large", "run", mem_gb=8)
        lab.task("small-gpu", "run", mem_gb=2, gpu=True)
        schedule(lab, 4)
        assert comfy.trace == ["launch"]
    assert not lab.d.evictions.clients
    assert not comfy.posts


@pytest.mark.parametrize(("running", "pending"), [(1, 0), (0, 2), (1, 2)])
def test_busy_queue_reported_in_memory_wait_reason(lab, comfy, running, pending):
    configure(lab, comfy.url)
    comfy.queue = {"queue_running": [0] * running, "queue_pending": [0] * pending}
    lab.task("large", "run", mem_gb=8)
    schedule(lab, 4)
    flush(lab)
    schedule(lab, 4)
    assert reason(lab, "large").endswith(f"comfyui is busy ({running} running, {pending} pending)")
    assert not comfy.posts
    assert not releases(lab)


@pytest.mark.parametrize("failure", ["closed", "slow", "http-500", "garbage", "unknown-queue"])
def test_unknown_queue_never_posts_and_an_admitted_gpu_job_launches(lab, comfy, failure):
    # A bound but non-listening socket guarantees refusal for the closed case.
    with socket.socket() as closed:
        closed.bind(("127.0.0.1", 0))
        url = comfy.url
        if failure == "closed":
            url = f"http://127.0.0.1:{closed.getsockname()[1]}"
        elif failure == "slow":
            comfy.slow = True
        elif failure == "http-500":
            comfy.queue_status = 500
        elif failure == "garbage":
            comfy.queue = b"garbage"
        else:
            comfy.queue = {"queue_running": []}
        configure(lab, url)
        fake_start(lab, comfy.trace)
        lab.task("gpu", "run", gpu=True, mem_gb=2)
        with patch.object(evict, "HTTP_S", 0.1):
            schedule(lab, 4)
        if failure == "slow":
            assert comfy.entered.is_set()
            assert not comfy.resume.is_set()
        assert comfy.trace[-1] == "launch"
        assert not comfy.posts
        assert lab.log.call_count >= 1
        assert not releases(lab)


def test_failed_post_records_one_attempt_and_does_not_block_start(lab, comfy):
    configure(lab, comfy.url)
    comfy.release_status = 500
    fake_start(lab, comfy.trace)
    lab.task("gpu", "run", gpu=True, mem_gb=2)
    schedule(lab, 4)
    assert comfy.trace == ["/system_stats", "/queue", ("/free", FREE), "launch"]
    record, = releases(lab)
    assert record["accepted"] is False
    assert record["vram_free_bytes"] == {"before": GIB, "after": None}


@pytest.mark.parametrize(("samples", "budget", "expected", "elapsed"), [
    ([1, 1, 1, 9, 14], 8, 9, 0.75),
    ([1, 5, 7, 7, 9], None, 7, 0.75),
    ([1], 8, 1, 5),
])
def test_gpu_launch_handoff_precedes_start_and_has_a_poll_cap(lab, comfy, samples, budget, expected, elapsed):
    clock = configure(lab, comfy.url)
    comfy.samples = iter(free * GIB for free in samples)
    fake_start(lab, comfy.trace)
    lab.task("gpu", "run", gpu=True, gpu_fallback=False, vram_gb=budget, mem_gb=2)   # exclusive: the launch handoff
    schedule(lab, 4)
    assert comfy.trace[:3] == ["/system_stats", "/queue", ("/free", FREE)]
    assert comfy.trace[-1] == "launch"
    assert clock.now == elapsed
    record, = releases(lab)
    assert record["trigger"] == "gpu-launch"
    assert record["vram_free_bytes"] == {"before": GIB, "after": expected * GIB}


def test_gpu_launch_samples_after_a_ram_request_without_posting_again(lab, comfy):
    clock = configure(lab, comfy.url)
    comfy.samples = iter([GIB, 9 * GIB])
    fake_start(lab, comfy.trace)
    lab.task("large", "run", mem_gb=8, submitted=0)
    lab.task("gpu", "run", gpu=True, vram_gb=8, mem_gb=2)
    schedule(lab, 4)
    assert comfy.trace == ["/queue", ("/free", FREE), "/system_stats", "/system_stats", "launch"]
    assert clock.now == 0.5
    record, = releases(lab)
    assert record["trigger"] == "live-memory"


def test_gpu_launch_budget_is_shared_across_the_pass(lab, comfy):
    clock = configure(lab, comfy.url)
    host = lab.d.host("desktop")
    host.gpu_lanes = ["5090", "5080"]
    host.evict += (evict.Config("display-comfy", "comfyui", comfy.url, "5080"),)
    fake_start(lab, comfy.trace)
    lab.d.gpu.admission = Mock(return_value=None)
    lab.task("first", "run", gpu=True, mem_gb=2)
    lab.task("second", "run", gpu="5080", vram_gb=2, mem_gb=2)
    http = evict.ComfyUI._request

    def request(client, path, timeout, *args):
        if path in ("/queue", "/free"):
            clock.advance(1.25)
        return http(client, path, timeout, *args)

    with patch.object(evict.ComfyUI, "_request", request):
        schedule(lab, 8)
    assert clock.now == 7
    assert comfy.posts == [("/free", FREE)]
    assert comfy.trace[-2:] == ["launch", "launch"]


def test_http_failure_is_logged_once_until_the_state_changes(comfy):
    clock = Clock()
    log = Mock()
    client = evict.ComfyUI(evict.Config(**config(comfy.url)), log, clock=clock)
    comfy.queue_status = 500
    assert not client.release(deadline=4).requested
    assert not client.release(deadline=4).requested
    assert log.call_count == 1
    comfy.queue_status = 200
    comfy.queue = {"queue_running": [], "queue_pending": [0]}
    assert not client.release(deadline=4).requested
    assert [args[0] for args, _ in log.call_args_list] == [
        "evict comfyui /queue: HTTP Error 500: Internal Server Error",
        "evict comfyui /queue: available",
    ]


@pytest.mark.parametrize("blocked_by", ["slot", "vram", "cpu", "memory"])
def test_gpu_wait_handoff_runs_only_when_the_gpu_is_the_blocker(lab, comfy, blocked_by):
    configure(lab, comfy.url)
    live = 4 if blocked_by != "memory" else 1
    if blocked_by in ("slot", "cpu"):
        lab.task("running", "run", gpu=blocked_by == "slot", threads=8 if blocked_by == "cpu" else 1,
                 mem_gb=1, state="running")
    if blocked_by in ("vram", "cpu", "memory"):
        lab.d.gpu.host_free_vram = Mock(return_value=1)
    lab.task("waiter", "run", gpu=True, gpu_share=blocked_by != "slot",
             vram_gb=2, mem_gb=2)
    schedule(lab, live)
    flush(lab)
    schedule(lab, live)
    assert not lab.launched
    # LAB-SCHED: live memory short as well (an idle ComfyUI holds RAM beside the card) still asks:
    # the unload is what frees both. Threads (cpu) can never be helped by it.
    if blocked_by in ("slot", "vram", "memory"):
        assert reason(lab, "waiter").endswith("; asked comfyui to release")
        assert comfy.posts == [("/free", FREE)]
        record, = releases(lab)
        assert record["trigger"] == "gpu-wait"
    else:
        assert not comfy.trace


def test_hosts_toml_parses_and_preserves_evictor(lab, comfy):
    config_text = (
        '[hosts.desktop]\n'
        f'evict = [{{ name = "comfyui", kind = "comfyui", url = "{comfy.url}", gpu = "5090" }}]\n'
        '[hosts.eidolon]\nkind = "ssh"\n'
    )
    lab.paths.hosts.write_text(config_text)
    inv = Inventory.load(lab.paths.hosts)
    assert inv.data["hosts"]["desktop"]["evict"] == [config(comfy.url)]
    assert inv.hosts["desktop"].evict == (evict.Config(**config(comfy.url)),)
    assert inv.hosts["eidolon"].evict == ()
    for bad_config, field in (
        (config_text.replace('kind = "comfyui"', 'kind = "unknown"'), "kind"),
        (config_text.replace(f'url = "{comfy.url}", ', ""), "url"),
    ):
        lab.paths.hosts.write_text(bad_config)
        with pytest.raises(ValueError, match=rf"hosts\.desktop\.evict\[0\]\.{field}"):
            Inventory.load(lab.paths.hosts)
