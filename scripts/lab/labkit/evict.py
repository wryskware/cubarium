"""Best-effort memory release from idle services on the local host."""

from concurrent.futures import TimeoutError
from dataclasses import dataclass
from http.client import HTTPException
import json
import time
from urllib.error import HTTPError, URLError
from urllib.parse import urlsplit
from urllib.request import HTTPRedirectHandler, ProxyHandler, Request, build_opener


HTTP_S = 2
RELEASE_INTERVAL_S = 60
GPU_HANDOFF_S = 7
GPU_POLL_S = 5
GPU_STEP_S = 0.25
SEEN_MAX_S = 90   # how long a queue/memory reading may stand for ComfyUI's state (labd's 5080 move)
FREE = {"unload_models": True, "free_memory": True}


@dataclass(frozen=True)
class Config:
    name: str
    kind: str
    url: str
    gpu: str | None = None


def parse(host, items):
    prefix = f"hosts.{host}.evict"
    if not isinstance(items, list):
        raise ValueError(f"{prefix} must be a list of tables")
    configs = []
    names = set()
    for index, item in enumerate(items):
        where = f"{prefix}[{index}]"
        if not isinstance(item, dict):
            raise ValueError(f"{where} must be a table")
        kind = item.get("kind")
        if not isinstance(kind, str) or kind not in KINDS:
            raise ValueError(f"{where}.kind is unsupported: {kind!r}")
        for key in ("name", "url"):
            if not isinstance(item.get(key), str) or not item[key].strip():
                raise ValueError(f"{where}.{key} must be a nonempty string")
        try:
            url = urlsplit(item["url"])
            if not url.hostname or url.scheme not in ("http", "https") or url.query or url.fragment:
                raise ValueError("expected an HTTP(S) base URL")
            _ = url.port
        except ValueError as error:
            raise ValueError(f"{where}.url: {error}") from error
        gpu = item.get("gpu")
        if gpu is not None and (not isinstance(gpu, str) or not gpu.strip()):
            raise ValueError(f"{where}.gpu must be a nonempty lane name")
        name = item["name"]
        if name in names:
            raise ValueError(f"{where}.name duplicates {name!r}")
        names.add(name)
        configs.append(Config(name, kind, item["url"], gpu))
    return tuple(configs)


@dataclass
class Result:
    note: str = ""
    requested: bool = False
    accepted: bool = False
    before: int | None = None
    after: int | None = None
    seen: dict | None = None     # what this call read: at, running, pending, held (bytes ComfyUI keeps on its card)


class NoRedirect(HTTPRedirectHandler):
    def redirect_request(self, req, fp, code, msg, headers, newurl):
        return None


class ComfyUI:
    def __init__(self, config, log, clock=time.monotonic, sleep=time.sleep):
        self.config = config
        self.log = log
        self.clock = clock
        self.sleep = sleep
        self.http = build_opener(ProxyHandler({}), NoRedirect())
        self.errors = {}
        self.retry_at = float("-inf")
        self.settle_until = float("-inf")
        self.last_release = Result()
        self.held = None

    def _state(self, path, error=None):
        old = self.errors.pop(path, None)
        if error is not None:
            self.errors[path] = error
            if error != old:
                self.log(f"evict {self.config.name} {path}: {error}")
        elif old is not None:
            self.log(f"evict {self.config.name} {path}: available")

    def _request(self, path, timeout, decode, body=None):
        try:
            data = json.dumps(body).encode() if body is not None else None
            headers = {"Content-Type": "application/json"} if data is not None else {}
            req = Request(self.config.url.rstrip("/") + path, data=data, headers=headers)
            with self.http.open(req, timeout=timeout) as response:
                if response.status != 200:
                    raise ValueError(f"HTTP {response.status}")
                value = decode(response)
        except (OSError, HTTPException, ValueError, KeyError, TypeError, RecursionError) as error:
            if isinstance(error, HTTPError):
                error.close()
            elif isinstance(error, URLError):
                error = error.reason
            self._state(path, str(error))
            return None
        self._state(path)
        return value

    @staticmethod
    def _queue(response):
        queue = json.load(response)
        running, pending = queue["queue_running"], queue["queue_pending"]
        if not isinstance(running, list) or not isinstance(pending, list):
            raise ValueError("queue_running and queue_pending must be lists")
        return len(running), len(pending)

    def _vram(self, response):
        for device in json.load(response)["devices"]:
            if f"RTX {self.config.gpu}" in device["name"]:
                # torch_vram_total: what ComfyUI's own process holds reserved on this card.
                held = device.get("torch_vram_total")
                self.held = held if type(held) is int and 0 <= held <= device["vram_total"] else None
                free = device["vram_free"]
                if type(free) is int and 0 <= free <= device["vram_total"]:
                    return free
                raise ValueError("invalid VRAM reading")
        raise ValueError(f"no VRAM reading for RTX {self.config.gpu}")

    def _get(self, path, deadline, decode):
        remaining = deadline - self.clock()
        if remaining > 0:
            return self._request(path, min(HTTP_S, remaining), decode)
        return None

    def _poll(self, deadline, before, budget):
        previous = before
        after = None
        rising = False
        while (remaining := deadline - self.clock()) > 0:
            self.sleep(min(GPU_STEP_S, remaining))
            free = self._get("/system_stats", deadline, self._vram)
            if free is None:
                break
            after = free
            if budget is not None and free >= budget:
                break
            if previous is not None:
                if free < previous or (rising and free == previous):
                    break
                rising = free > previous
            previous = free
        return after

    def release(self, deadline, gpu=False, vram_gb=None):
        budget = vram_gb * 1024**3 if type(vram_gb) in (int, float) and vram_gb > 0 else None
        if self.clock() < self.retry_at:
            if gpu and self.clock() < self.settle_until:
                # The RAM path may have posted just before this GPU launch.
                self._poll(min(deadline, self.settle_until), None, budget)
                self.settle_until = float("-inf")
            return Result(note=self.last_release.note)
        name = self.config.name
        self.held = None
        before = self._get("/system_stats", deadline, self._vram) if gpu else None
        # Check the queue immediately before posting, including after a VRAM probe.
        counts = self._get("/queue", deadline, self._queue)
        if counts is None:
            return Result(note=f"{name} unavailable")
        running, pending = counts
        seen = dict(at=self.clock(), running=running, pending=pending, held=self.held)
        if running or pending:
            return Result(note=f"{name} is busy ({running} running, {pending} pending)", seen=seen)
        now = self.clock()
        if now >= deadline:
            return Result()
        self.retry_at = now + RELEASE_INTERVAL_S
        ok = self._request("/free", min(HTTP_S, deadline - now), lambda _: True, FREE)
        note = f"asked {name} to release"
        if not ok:
            note += " (request failed)"
        after = None
        if ok:
            if gpu:
                after = self._poll(min(deadline, self.clock() + GPU_POLL_S), before, budget)
            else:
                self.settle_until = self.clock() + GPU_POLL_S
        # After a release poll, what ComfyUI still holds is the last reading's.
        seen = dict(seen, held=self.held if after is not None else (None if ok else seen["held"]))
        self.last_release = Result(note, requested=True, accepted=bool(ok), before=before, after=after, seen=seen)
        return self.last_release


KINDS = {"comfyui": ComfyUI}


class Evictions:
    """Keep HTTP on the daemon's pool and consume results on its store-owning thread."""

    def __init__(self, pool, emit, log, clock=time.monotonic, sleep=time.sleep):
        self.pool = pool
        self.emit = emit
        self.log = log
        self.clock = clock
        self.sleep = sleep
        self.clients = {}
        self.pending = {}
        self.notes = {}
        self.seen = {}
        self.launch_deadline = None

    def begin(self):
        self.launch_deadline = None
        for key, (future, _) in list(self.pending.items()):
            if future.done():
                self.collect(key)

    def collect(self, key, timeout=0):
        future, fields = self.pending[key]
        try:
            result = future.result(timeout=timeout)
        except TimeoutError:
            return
        del self.pending[key]
        self.notes[key] = result.note
        if result.seen is not None:
            self.seen[key] = result.seen
        if result.requested:
            vram = dict(before=result.before, after=result.after) if fields["gpu"] else None
            self.emit("evict-release", **fields, request=FREE, accepted=result.accepted, vram_free_bytes=vram)

    def ask(self, host, job, task, trigger, lane=None, vram_gb=None):
        if host.kind != "local":
            return ""
        configs = [c for c in host.evict if lane is None or c.gpu == lane]
        if not configs:
            return ""
        now = self.clock()
        launch = trigger == "gpu-launch"
        if launch and self.launch_deadline is None:
            self.launch_deadline = now + GPU_HANDOFF_S
        deadline = self.launch_deadline if launch else now + (GPU_HANDOFF_S if lane else 2 * HTTP_S)
        keys = []
        for config in configs:
            key = (host.name, config)
            keys.append(key)
            if key in self.pending:
                self.collect(key)
            if key not in self.clients:
                self.clients[key] = KINDS[config.kind](config, self.log, self.clock, self.sleep)
            client = self.clients[key]
            if key not in self.pending and now < deadline and now >= client.retry_at:
                self.submit(key, job, task, trigger, lane, vram_gb, deadline)
        if launch:
            for key in keys:
                if key in self.pending:
                    self.collect(key, max(0, deadline - self.clock()))
                if key not in self.pending and self.clock() < min(deadline, self.clients[key].settle_until):
                    self.submit(key, job, task, trigger, lane, vram_gb, deadline)
                    self.collect(key, max(0, deadline - self.clock()))
        return "".join(f"; {self.notes.get(key) or f'checking {key[1].name}'}" for key in keys)

    def holder(self, host_name, lane, shortfall_gb):
        """Why an evictor on `lane` is what keeps a task off it, from its latest fresh reading, or None:
        its queue is busy, or it holds at least the missing memory on that card. Nothing read: None."""
        now = self.clock()
        for (name, config), seen in self.seen.items():
            if name != host_name or config.gpu != lane or not 0 <= now - seen["at"] <= SEEN_MAX_S:
                continue
            if seen["running"] or seen["pending"]:
                return f"{config.name} is busy ({seen['running']} running, {seen['pending']} pending)"
            if seen["held"] is not None and seen["held"] / 1024**3 >= shortfall_gb:
                return f"{config.name} holds {seen['held'] / 1024**3:.1f} GiB of the {lane}"
        return None

    def submit(self, key, job, task, trigger, lane, vram_gb, deadline):
        host, config = key
        fields = dict(host=host, job=job, task=task, evictor=config.name,
                      kind=config.kind, trigger=trigger, gpu=lane)
        future = self.pool.submit(self.clients[key].release, deadline, lane is not None, vram_gb)
        self.pending[key] = future, fields
