"""The generic job interface: Task, Kind, the kind registry and the shared Context.

A kind is one module defining a Kind subclass with a unique `name`. The core calls:

  validate(spec, ctx) -> spec        schema check, defaults filled, commits pinned (submit time)
  plan(job, ctx) -> [Task]           expand the job into tasks
  inputs(job, ctx) -> [key]          job-level artifact keys needed before preflight (optional)
  preflight(job, ctx) -> None|Abort  seconds-long, after inputs exist, before any task starts
  progress(job, task, ctx) -> None|Abort|Spawn
                                     on every task end (task set) and on a cadence (task None)
  finish(job, ctx) -> str            summary text; the core writes summary.txt and DONE

Nothing here is simulation-specific.
"""

from dataclasses import asdict, dataclass, field, fields
import importlib.util
import inspect
import json
import os
from pathlib import Path
import pkgutil
import platform
import re
import subprocess
import sys

ARCH = platform.machine()
SAFE = re.compile(r"[A-Za-z0-9][A-Za-z0-9_.-]*")


# Lane name -> MESA_VK_DEVICE_SELECT (the card's PCI vendor:device; "!" hides every other device).
GPU_DEVICES = {"5090": "10de:2b85!", "5080": "10de:2c02!", "3070": "10de:2484!", "3080ti": "10de:2420!",
               "5600xt": "1002:731f!"}
# An ssh host's own card (wardian's 3070, vesper's 3080 Ti, eidolon's RX 5600 XT): placed only where a
# spec names it and the host lists it (hosts.toml gpu_lanes), always budget-shared (vram_gb required),
# guarded by that host's free VRAM and its kernel journal over ssh (labkit/gpuguard.py, remote_tick).
# A new one is a line in GPU_DEVICES, its name here, and the host's gpu_lanes / gpu_pci_buses.
REMOTE_GPU_LANES = frozenset({"3070", "3080ti", "5600xt"})
# What a lane's task gets as CUBARIUM_GPU when the lane name is not a part of the adapter's name
# (the water and renderer pick the adapter whose lower-cased name contains it): "NVIDIA GeForce RTX
# 3080 Ti Laptop GPU"; RADV names eidolon's card "AMD Radeon RX 5600 XT (RADV NAVI10)" (the marketing
# name from libdrm's amdgpu.ids, 731F rev CA; the family name stays if that lookup ever fails).
GPU_ADAPTER_NAMES = {"3080ti": "3080 ti", "5600xt": "navi10"}
# Lanes for basic renders only (Wrysk 2026-12-05, eidolon's AMD card: "basic renders that dont need
# timing or realtime frame rates"): headless captures and render tests that need no frame rate and no
# ray tracing. A job that measures time refuses them: a `timing` phase, an A/B arm, a sim-bench run.
BASIC_GPU_LANES = frozenset({"5600xt"})
# PCI vendor id -> the vendor whose probes guard the lane (labkit/gpuguard.py): free VRAM from
# nvidia-smi or from amdgpu's sysfs files, faults from NVRM Xid or amdgpu kernel lines.
GPU_VENDORS = {"10de": "nvidia", "1002": "amd"}


def gpu_vendor(lane):
    """"nvidia" or "amd" for a GPU_DEVICES lane, from its selector's PCI vendor id."""
    return GPU_VENDORS[GPU_DEVICES[lane][:4]]


def gpu_device_id(lane):
    """(vendor, device) hex ids of a lane's card, as sysfs shows them without the 0x."""
    vendor, _, device = GPU_DEVICES[lane].rstrip("!").partition(":")
    return vendor, device


def basic_lane(lane):
    """Is `lane` for basic renders only (BASIC_GPU_LANES): never a timing?"""
    return lane in BASIC_GPU_LANES


def basic_lane_refusal(lane, what):
    """The refusal text for `what` (a timing phase, an A/B arm, a bench) naming basic lane `lane`."""
    return (f"{what} cannot use the {lane} lane: it is for basic renders only (headless captures and "
            "render tests; no timing, frame rate or ray tracing). Time on the 5090")


def refuse_basic_timing(spec):
    """A job spec with a `timing` phase never names a basic-renders lane (ValueError). A/B arms
    refuse it in labkit/kinds/ab.py, sim-bench in scripts/sim-bench/submit.py."""
    lane = gpu_lane(spec.get("gpu"))
    if "timing" in spec and basic_lane(lane):
        raise ValueError(basic_lane_refusal(lane, "a timing job"))


def gpu_lane(value):
    """Old true specs always select the compute card, including persisted task rows."""
    return "5090" if value is True else value if isinstance(value, str) else None


def remote_lane(lane):
    """Is `lane` an ssh host's own card (REMOTE_GPU_LANES)?"""
    return lane in REMOTE_GPU_LANES


def gpu_adapter(lane):
    """CUBARIUM_GPU for a task on `lane`: a part of that card's adapter name."""
    return GPU_ADAPTER_NAMES.get(lane, lane)


def validate_gpu(value, vram_gb=None, env=None, gpu_share=False):
    import math
    if value is not None and value is not True and value is not False and value not in GPU_DEVICES:
        raise ValueError("gpu must be true, false, " + ", ".join(f'"{name}"' for name in GPU_DEVICES))
    lane = gpu_lane(value)
    if not isinstance(gpu_share, bool):
        raise ValueError('gpu_share must be true or false')
    # A shared 5080 task runs beside others only while Wrysk is away (gpuguard DESKTOP_IDLE), alone otherwise.
    if gpu_share and lane not in ("5090", "5080") and not remote_lane(lane):
        raise ValueError('gpu_share requires gpu = true, "5090", "5080" or a remote lane ('
                         + ", ".join(f'"{name}"' for name in sorted(REMOTE_GPU_LANES)) + ")")
    if (lane == "5080" or remote_lane(lane) or gpu_share) and (isinstance(vram_gb, bool) or not isinstance(vram_gb, (int, float))
                           or not math.isfinite(vram_gb) or vram_gb <= 0):
        raise ValueError('guarded GPU tasks require a positive finite vram_gb')
    selected = (env or {}).get("MESA_VK_DEVICE_SELECT")
    if lane and selected is not None and str(selected).lower().rstrip("!") != GPU_DEVICES[lane].rstrip("!"):
        raise ValueError(f"gpu {lane} conflicts with MESA_VK_DEVICE_SELECT={selected}; expected {GPU_DEVICES[lane]}")


@dataclass
class Task:
    name: str
    argv: list
    threads: int = 1
    mem_gb: float = 1.0
    l3: bool = False                 # each instance must run inside one shared-L3 group
    instances: int = 1               # independent processes sharing `threads` equally (batch worlds);
                                     # with l3, each instance gets a group, possibly different ones
    arch: str | None = None          # None: any; else x86_64 / aarch64
    hosts: list | None = None        # allowed host names (None: non-EC2 hosts; "ec2" opts in). A rare
                                     # explicit pin: placement follows needs (labkit/hosts.py, allowed)
    needs: list = field(default_factory=list)       # tools labd can't see in argv, e.g. ["nextest"]
                                     # (hosts.toml `tools`); `cargo nextest` in argv is found by itself
    local_only: bool = False
    inputs: list = field(default_factory=list)      # artifact keys; argv may use {input:KEY}
    files: dict = field(default_factory=dict)       # local file/dir -> execution-host path (placeholders allowed)
    remote_argv: list | None = None                 # optional command for source-archive execution
    outputs: str | None = None       # dir; default <job>/<name>; argv may use {out}
    done_marker: str | None = None   # relative to outputs; required for success when set
    fail_marker: str | None = None   # relative to outputs; its presence fails an exit-0 task (first line = reason)
    deps: list = field(default_factory=list)        # task names in the same job
    priority: int = 0
    quick: bool = False              # quick lane: own overcommit pool, skips reservations, local first,
                                     # timeout capped at [lab] quick_timeout_min (a job spec's quick sets all)
    gpu: bool | str = False          # true = any card (labkit/gpuguard.py any_card: the 5090 when it is
                                     # free, else another); a GPU_DEVICES name (5090/5080/3070/3080ti/5600xt) is that card
                                     # a small task may pass CPU-only reservations (labkit/hosts.py)
    gpu_share: bool = False          # opt-in on 5090; always enabled on a remote lane (3070, 3080ti, 5600xt)
    vram_gb: float | None = None     # peak budget required for shared tasks and guarded lanes
    gpu_fallback: bool = True        # gpu = true may get another card, a shared "5090" task may move
                                     # (labkit/gpuguard.py, GpuGuard.fallback); false pins the 5090
    cwd: str | None = None
    env: dict = field(default_factory=dict)
    stdout: str | None = None        # default {out}/stdout.log
    stderr: str | None = None        # default {out}/stderr.log
    hidden: bool = False             # wrap in scripts/hidden.sh (private Xvfb)
    liveness: dict | None = None     # {"stall_min": N, "paths": [globs]} or {"minute_file": ...}
    timeout_h: float | None = None
    est_h: float | None = None       # wall estimate for ETAs and EC2 planning
    resume_argv: list | None = None  # used when the task is retried after host loss
    retries: int = 0
    produces: dict = field(default_factory=dict)    # artifact key -> path relative to outputs
    rlimit_as_gb: float | None = None
    fetch_checkpoints: object = False  # EC2 only: checkpoints home too. False: results only (S3 keeps
                                       # resume); "newest": each run's newest at the end; True/"all": every
                                       # one, as mirrored; a list: these checkpoint dirs (relative to outputs)
    meta: dict = field(default_factory=dict)

    def __post_init__(self):
        validate_gpu(self.gpu, self.vram_gb, self.env, self.gpu_share)
        if not isinstance(self.gpu_fallback, bool):
            raise ValueError(f"task {self.name}: gpu_fallback must be true or false")
        if remote_lane(gpu_lane(self.gpu)):
            self.gpu_share = True
        if not SAFE.fullmatch(self.name):
            raise ValueError(f"task name {self.name!r} is not a safe identifier")
        if not self.argv or not all(isinstance(a, str) for a in self.argv):
            raise ValueError(f"task {self.name}: argv must be a nonempty list of strings")
        if self.threads < 1 or self.mem_gb < 0:
            raise ValueError(f"task {self.name}: threads >= 1 and mem_gb >= 0")
        if not isinstance(self.needs, list) or not all(isinstance(n, str) and n for n in self.needs):
            raise ValueError(f"task {self.name}: needs must be a list of tool names")
        if self.instances < 1 or self.threads % self.instances:
            raise ValueError(f"task {self.name}: instances >= 1 and threads a multiple of instances")

    def to_dict(self):
        return asdict(self)

    @classmethod
    def from_dict(cls, data):
        known = {f.name for f in fields(cls)}
        return cls(**{k: v for k, v in data.items() if k in known})


def asked_threads(task):
    """The threads a task asked for, whatever labd booked it at: the scheduler books a task whose
    measured use is far below its ask at that use (labkit/learn.py booked_threads; Task.threads is then
    the booking) and keeps the ask in meta threads_asked. Learned keys and history rows use the ask."""
    asked = task.meta.get("threads_asked") if isinstance(getattr(task, "meta", None), dict) else None
    return asked if isinstance(asked, int) and not isinstance(asked, bool) and asked > 0 else task.threads


@dataclass
class Abort:
    reason: str


@dataclass
class Spawn:
    tasks: list


class SpecError(ValueError):
    pass


class Kind:
    name = None
    description = ""

    def validate(self, spec, ctx):
        return spec

    def plan(self, job, ctx):
        return []

    def inputs(self, job, ctx):
        return []

    def preflight(self, job, ctx):
        return None

    def progress(self, job, task, ctx):
        if task is not None and task.state not in ("done",):
            return Abort(f"task {task.name} {task.state}: {task.reason or 'exit ' + str(task.rc)}")
        return None

    def census_runs(self, job, ctx):
        """Declare expected runs, including ones whose census has not arrived yet."""
        from .stops import CensusRun
        if not job.tasks:
            if job.spec.get("outputs") and "{" not in job.spec["outputs"]:
                return [CensusRun("", job.spec.get("task", "run"), [Path(job.spec["outputs"]) / "census.csv"])]
            return [CensusRun("", str(path.relative_to(job.out)), [path])
                    for path in job.out.rglob("census.csv")]
        return [CensusRun(str(v.task.meta.get("arm", "")), str(v.task.meta.get("seed", v.name)),
                          [v.out / "census.csv"]) for v in job.tasks.values()]

    def finish(self, job, ctx):
        counts = {}
        for task in job.tasks.values():
            counts[task.state] = counts.get(task.state, 0) + 1
        return "tasks: " + (", ".join(f"{n} {s}" for s, n in sorted(counts.items())) or "none")


_REGISTRY = {}


def register(cls):
    """Register a Kind subclass (decorator). Discovery calls this for every kind module."""
    if not (inspect.isclass(cls) and issubclass(cls, Kind) and cls.name):
        raise TypeError("register needs a Kind subclass with a name")
    _REGISTRY[cls.name] = cls
    return cls


def _scan(module):
    for value in vars(module).values():
        if inspect.isclass(value) and issubclass(value, Kind) and value is not Kind and value.name \
                and value.__module__ == module.__name__:
            register(value)


def load_kinds(extra_paths=()):
    """Built-in kinds (labkit/kinds/*.py) plus every *.py in extra plugin directories."""
    from . import kinds as package
    for info in pkgutil.iter_modules(package.__path__):
        _scan(importlib.import_module(f"{package.__name__}.{info.name}"))
    paths = list(extra_paths) + [p for p in os.environ.get("LAB_KIND_PATH", "").split(os.pathsep) if p]
    for directory in paths:
        for file in sorted(Path(directory).expanduser().glob("*.py")):
            spec = importlib.util.spec_from_file_location(f"lab_kind_{file.stem}", file)
            module = importlib.util.module_from_spec(spec)
            sys.modules[spec.name] = module
            spec.loader.exec_module(module)
            _scan(module)
    return {name: cls() for name, cls in _REGISTRY.items()}


class TaskView:
    def __init__(self, row, job_out):
        self.name = row["name"]
        self.task = Task.from_dict(json.loads(row["spec"]))
        self.state = row["state"]
        self.rc = row["rc"]
        self.reason = row["reason"]
        self.host = row["host"]
        self.started = row["started"]
        self.finished = row["finished"]
        self.attempts = row["attempts"]
        self.out = Path(self.task.outputs) if self.task.outputs else Path(job_out) / self.name


class Job:
    """What a kind sees: id, spec, out dir, kind-private persistent state, tasks."""

    def __init__(self, row, task_rows, inputs=None):
        self.id = row["id"]
        self.kind = row["kind"]
        self.name = row["name"]
        self.status = row["state"]
        self.spec = json.loads(row["spec"])
        self.state = json.loads(row["kstate"] or "{}")
        self.out = Path(row["out"])
        self.reason = row["reason"]
        self.tasks = {r["name"]: TaskView(r, self.out) for r in task_rows}
        self.inputs = inputs or {}


def git(tree, *args, timeout=20):
    return subprocess.run(["git", "-C", str(tree), *args], capture_output=True, text=True,
                          timeout=timeout, check=True, stdin=subprocess.DEVNULL).stdout.strip()


def resolve_commit(tree, ref=None):
    """Pin a tree to an exact commit. A dirty tree becomes a `git stash create` commit:
    that writes an object without touching the shared stash stack. A ref under
    refs/labd/snap keeps it from garbage collection. Untracked files are not included."""
    top = Path(git(tree, "rev-parse", "--show-toplevel")).resolve()
    if ref:
        return dict(tree=str(top), commit=git(top, "rev-parse", "--verify", f"{ref}^{{commit}}"), dirty=False)
    head = git(top, "rev-parse", "HEAD")
    if not git(top, "status", "--porcelain", "--untracked-files=no"):
        return dict(tree=str(top), commit=head, dirty=False)
    snapshot = git(top, "stash", "create", "labd snapshot")
    if not snapshot:
        return dict(tree=str(top), commit=head, dirty=False)
    git(top, "update-ref", f"refs/labd/snap/{snapshot}", snapshot)
    return dict(tree=str(top), commit=snapshot, dirty=True, base=head)


def needs_pin(binary):
    """Whether a spec's `binary` table still has to be pinned to an exact commit. A copied spec
    can say pinned with a short sha: its build lands under the full sha and the job then waits
    on a key nothing provides (1021-223052-mem3-wide-timing-three-9da0)."""
    commit = str(binary.get("commit") or "")
    return not binary.get("pinned") or len(commit) != 40 or any(c not in "0123456789abcdef" for c in commit)


def binary_key(commit, arch, name, features=None):
    # Features change the binary, so they name a different artifact (a featureless build of the same
    # commit must never stand in for it).
    return f"binary:{commit}:{arch}:" + "+".join([name, *sorted(features or [])])


class Context:
    """Shared services every kind gets. Thread-safe for preflight (store is locked)."""

    def __init__(self, paths, store=None, events=None, inventory=None):
        self.paths = paths
        self.repo = paths.repo
        self.store = store
        self.events = events
        self.inventory = inventory
        self.arch = ARCH
        self.python = sys.executable
        self.lab_dir = Path(__file__).resolve().parent
        self.run_study = self.repo / "scripts/run-study.py"

    # ---- paths and specs
    def path(self, spec, value):
        """Resolve a spec path: absolute stays, relative is from the submitter's cwd."""
        value = Path(str(value)).expanduser()
        return value if value.is_absolute() else Path(spec.get("_cwd") or self.repo) / value

    def require(self, spec, key, kind=None):
        if key not in spec:
            raise SpecError(f"missing required field {key!r}")
        if kind and not isinstance(spec[key], kind):
            raise SpecError(f"field {key!r} must be {kind}")
        return spec[key]

    # ---- trees, commits, artifacts
    def resolve_commit(self, tree, ref=None):
        return resolve_commit(tree, ref)

    def binary(self, tree, commit, name="voxel_census", arch=None, package=None, example=None,
               bin=None, features=None, dirty=False):
        """Key for a cached build of (commit, arch, name); records how to build it."""
        arch = arch or self.arch
        key = binary_key(commit, arch, name, features)
        recipe = dict(provider="binary", repo=str(tree), commit=commit, arch=arch, name=name,
                      package=package, example=example, bin=bin, features=features or [], dirty=dirty)
        if self.store:
            self.store.x("INSERT INTO recipes(key, spec) VALUES(?, ?) ON CONFLICT(key) DO NOTHING",
                         key, json.dumps(recipe))
        return key

    def artifact(self, key):
        if not self.store:
            return None
        row = self.store.one("SELECT path FROM artifacts WHERE key=?", key)
        return Path(row["path"]) if row and Path(row["path"]).exists() else None

    # ---- events and placement helpers
    def event(self, name, **fields):
        if self.events:
            return self.events.emit(name, **fields)

    def probe_prefix(self, slot=0):
        """Seconds-long in-daemon probes: run-study slot plus idle priority."""
        return [self.python, str(self.run_study), "--slot", str(slot), "--",
                "chrt", "-i", "0", "nice", "-n", "19"]

    def l3_groups(self):
        spec = importlib.util.spec_from_file_location("lab_run_study", self.run_study)
        module = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(module)
        return module.l3_groups(os.sched_getaffinity(0))

    @staticmethod
    def output_signature(paths):
        """(file count, total bytes, newest mtime) over globs: liveness by output growth."""
        count = size = newest = 0
        for pattern in paths:
            for file in Path("/").glob(str(pattern).lstrip("/")) if str(pattern).startswith("/") else Path().glob(pattern):
                try:
                    stat = file.stat()
                except OSError:
                    continue
                count += 1
                size += stat.st_size
                newest = max(newest, stat.st_mtime)
        return [count, size, round(newest, 3)]
