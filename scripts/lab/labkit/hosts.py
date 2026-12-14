"""Host inventory (config/lab/hosts.toml), capacity and placement.

Capacity model, per host:
  usable  = min(floor(cpus * max_cpu_fraction), cpus - reserve_cpus)   (threads)
  group g = floor(len(g) * usable / cpus)                              (threads)
An `l3` task keeps each of its instances (Task.instances, default 1) inside one L3 group.
A single-instance task is charged to one group and gets that group's CPUs as its affinity
(run-study.py semantics: the whole group, so the scheduler can balance inside it). A task of
several equal instances (a batch's worlds) goes to one group when one has room for all of
them, else its instances are packed over the groups with room (Wrysk 2026-10-20: only single
instances need one L3); it is charged threads/instances per instance to that instance's group,
its affinity is the union of those groups, and its launcher pins each instance to its own
group (taskwrap exports LABD_INSTANCE_CPUS; scripts/studies/batch.py honours it).
A placement is -1 (floating), one group index, or a list with one group index per instance.
Other tasks float over the host and are charged to every group in proportion to its size,
as is load from processes labd does not own (loadavg minus labd's own threads, when
external_load is on). Memory is charged against max_mem_gb, and on the local host also
against live MemAvailable minus reserve_mem_gb.

Lanes: build and cargo-test tasks may use the host's build_overcommit_threads above usable,
and quick tasks (Task.quick) its quick_overcommit_threads. The two pools are separate: each
lane's overflow above usable is capped by its own pool (and by its own running threads), so a
build never takes a quick task's extra threads or the reverse. Normal tasks get neither and
still need every charged thread to fit inside usable. Memory and L3 limits apply to all.

Released instances (Wrysk 2026-10-27: a batch's finished worlds left their threads idle): a
multi-instance task's launcher may give an instance slot back once its world has exited and no
queued world will take that slot. It lists the slot's index in LABD_RELEASE_FILE (taskwrap exports
<lab_dir>/released.json; scripts/studies/batch.py writes it), and labd reads the file for its
local running tasks (`read_released`, set as Task.released): each released instance's share
(threads/instances) leaves its group's charge. A remote task's file is on its host: the remote
status poll (Launcher.poll, every remote_poll_s) prints it, and labd keeps the union of every set it
has read in the task's `live` column ("released"), so a failed or garbled read keeps the last known
set. Memory and GPU stay charged and the task's affinity is unchanged. A missing or garbled file
releases nothing.

Frozen tasks (labkit/preempt.py) stay charged in full, except that a preempting task of higher
priority sees their threads as free (Usage.release); their memory is always charged. Paused tasks
(`lab pause`, or a unit frozen from outside) give their threads back to everyone; their memory and
GPU slot stay charged.

GPU: true asks for any card: it is the 5090's here, and labkit/gpuguard.py (any_card) moves it to
  another card that can run it now; a device name requests that lane (Host.gpu_lanes). Each device
  admits one exclusive task, including paused/frozen tasks. Opt-in shared 5090 tasks
  may overlap up to Host.gpu_share_max, subject to the guard's VRAM budget. Legacy
  hosts default to a single 5090. Paused/frozen tasks retain their GPU claims.
GPU lane (Wrysk 2026-10-20: GPU stills waited hours behind CPU sims): a GPU task of at most
[lab] gpu_lane_max_threads threads whose own CPU need fits now is not held back by reservations of
CPU-only waiting tasks, provided each of them would fit beside the host's GPU tasks (this one
included) once labd's other work there has ended (`gpu_lane_ok`). GPU work therefore never
starves a reserved CPU task: it starts at the latest once the CPU work ahead of it has run,
outside load aside. A reservation held by a waiting GPU task blocks the lane as before.

Needs, not host names (Wrysk 2026-10-28: "jobs should be pinned by resource requirements, not by
hostname ... pinning to machine explicitly should be rare"). `allowed` derives what a task needs from
the task itself, every pass, so queued tasks follow the rules too:
  - tools: `cargo nextest` anywhere in argv/remote_argv (a `bash -c` string included) needs
    "nextest"; Task.needs adds names labd cannot see (a script that runs one). A host serves the
    names in its `tools` (hosts.toml); a local host without the key is probed (`local_tools`); a
    remote one without it has none. EC2 hosts have none. A remote host also serves what the probe
    finds under its root (Host.probed_tools: labkit/toolchain.py, installed by `lab bootstrap`).
  - toolchain (Wrysk 2026-10-28: eidolon's newer system rustc failed `cargo check` on a
    deprecation): a cargo task (build or cargo-test kind, an argv that runs cargo, needs "rust",
    any nextest task) needs `rust-<version>` off a local host: the version its wrapped argv pins
    (RUSTUP_TOOLCHAIN=), else the desktop's current rustc. A local host always meets it (the task
    runs the local cargo). So a remote host is barred until bootstrap and again when the desktop's
    rustc changes, until the next bootstrap. The build kind's EC2 path installs its own
    (meta toolchain = "self") and needs none. `toolchain_note` names hosts barred only by this.
  - local files: local_only, hidden (scripts/hidden.sh is local), and meta.local_inputs (the
    command kind: argv/cwd naming local paths that `files` does not stage) run on a local host only.
  - GPU, memory, threads, arch: `fits` / `could_ever_fit` as before (gpu = true fits as the 5090;
    labkit/gpuguard.py gives it the 5080 or a remote lane, core.REMOTE_GPU_LANES, when the 5090 cannot).
  - same host: a job with `timing`, or `same_host = true`, keeps its tasks on the host of its first
    placed task and, for L3 tasks, in groups of that task's L3 size class (`same_host_bind`, set by
    the scheduler as transient Task.l3_classes; Host.l3_mb, sysfs on a local host).
Host names stay a rare explicit pin; `pin_note` says when a spec names hosts its needs don't require.

Idle overcommit is a separate, per-host opt-in for short tasks (GPU ones, and CPU ones outside the
build lane; LAB-IDLE 2026-12-07) when charged CPU capacity is full, never beside a quiet task. It borrows cpus minus measured busy cores (loadavg fallback), less
new launches and a configured margin. Memory, GPU guards and L3 placement stay in
force. The scheduler requires completion before every existing reservation, and caps
runtime at the estimate; it never freezes another task to make this lane fit.
"""

from collections import Counter
from dataclasses import dataclass, field, replace
import functools
import json
import math
import os
from pathlib import Path
import re
import shutil
import tomllib

from . import hostos, toolchain
from .evict import Config as EvictConfig, parse as parse_evictors


@dataclass
class Host:
    name: str
    kind: str = "local"              # local | ssh | ec2
    arch: str = "x86_64"
    cpus: int = 1
    groups: list | None = None       # list of CPU-id lists; None = unknown (probe first)
    prefer_groups: list = field(default_factory=list)
    mem_gb: float = 8
    max_mem_gb: float = 8
    max_cpu_fraction: float = 0.9
    reserve_cpus: int = 1
    reserve_mem_gb: float = 0
    idle: bool = True
    external_load: bool = False
    idle_overcommit: bool = False   # short tasks may borrow measured idle cycles
    cpu_busy: float | None = None   # same whole-host sample used for external_load
    cpu_sample_at: float | None = None
    launcher: str = "systemd"        # systemd | setsid | auto | darwin (an os = "darwin" host)
    address: str | None = None
    root: str | None = None          # remote working root (tasks, artifacts, tools)
    python: str = "python3"
    ssh_options: list = field(default_factory=list)
    speed: float = 1.0
    enabled: bool = True
    up: bool = True
    external_threads: float = 0.0    # last measured load not owned by labd
    price_usd_h: float = 0.0
    build_overcommit_threads: int = 0
    quick_overcommit_threads: int = 0
    gpus: int | None = None          # GPU slots; None: 1 on a local host, 0 elsewhere
    gpu_reserve_threads: int = 0     # kept for this local host's GPU-lane tasks (labkit/reserve.py)
    gpu_reserve_mem_gb: float = 0

    gpu_lanes: list | None = None    # named devices; true asks the 5090 first (gpuguard any_card)
    gpu_share_max: int = 3           # maximum simultaneous shared tasks per device
    display_shared: bool = False     # runtime: the 5080 shares like the 5090 while Wrysk is away
                                     # (gpuguard.GpuGuard.desktop_idle, set each tick)
    gpu_pci_buses: dict = field(default_factory=dict)  # kernel Xid PCI addresses per named device
    tools: list | None = None        # tools tasks may need ("nextest"); None: probed locally, none remote
    probed_tools: list | None = None # labd-installed tools the remote probe found ("rust-1.98.1", "nextest")
    l3_mb: list | None = None        # L3 size per group (same order as groups); None: sysfs locally, else unknown
    evict: tuple[EvictConfig, ...] = ()
    os: str = "linux"                # linux | darwin (labkit/hostos.py: probe, launcher, no pinning, cargo env)
    caffeinate: bool = False         # darwin only: tasks run under `caffeinate -i` (no idle sleep while they run)
    auto_place: bool = True          # False: only a spec naming this host lands here
    timing_named_only: bool = False  # timing / same-host jobs (`same_host`) land here only when they name it
    # Remote disk (daemon.py prune_remotes, labkit/remote_prune.py). disk_budget_gb bounds labd's whole
    # root there (trees, shared target, artifacts...): the janitor prunes oldest first to stay under it;
    # None = trees are still kept to [build] remote_keep_trees, nothing else is pruned. A task that
    # builds in a tree there (snaprun) needs tree_disk_gb free on the root's filesystem, any other
    # min_free_gb, or the host is skipped with a reason (labd's last probe of free space).
    disk_budget_gb: float | None = None
    tree_disk_gb: float = 40
    min_free_gb: float = 5
    disk_free_gb: float | None = None   # measured: the probe's and the janitor's free space at root

    @property
    def gpu_names(self):
        return self.gpu_lanes if self.gpu_lanes is not None else (["5090"] if self.gpu_slots else [])

    @property
    def gpu_slots(self):
        if self.gpu_lanes is not None:
            return len(self.gpu_lanes)
        if self.gpus is None:
            return 1 if self.kind == "local" else 0
        return max(0, int(self.gpus))

    @property
    def usable(self):
        return max(0, min(math.floor(self.cpus * self.max_cpu_fraction), self.cpus - self.reserve_cpus))

    def group_cap(self, index):
        return math.floor(len(self.groups[index]) * self.usable / self.cpus)

    def pool(self, which):
        if which == "build":
            return max(0, self.build_overcommit_threads)
        if which == "quick":
            return max(0, self.quick_overcommit_threads)
        return 0

    def thread_limit(self, task):
        return self.usable + self.pool(lane(task))

    def threads_fit(self, task, usage, external=0):
        """Charge every running task and outside load; a lane may overflow usable only into its
        own pool, by at most its own running threads (outside load may fill an open pool)."""
        total = usage.threads + task.threads + external
        which = lane(task)
        if which is None:
            return total <= self.usable
        build = usage.build + (task.threads if which == "build" else 0)
        quick = usage.quick + (task.threads if which == "quick" else 0)
        build_pool = self.pool("build") if build else 0
        quick_pool = self.pool("quick") if quick else 0
        overflow = min(build_pool + quick_pool, min(build, build_pool) + min(quick, quick_pool) + external)
        return total <= self.usable + overflow

    def thread_label(self, used, build=None, quick=0):
        """used/usable, then threads above usable by pool; unpooled borrowing is `over`."""
        build = used - quick if build is None else build
        extra = max(0, used - self.usable)
        build_extra = min(extra, build, self.pool("build"))
        quick_extra = min(extra - build_extra, quick)
        other = extra - build_extra - quick_extra
        label = f"{min(used, self.usable):g}/{self.usable}"
        for amount, name in ((build_extra, "build"), (quick_extra, "quick"), (other, "over")):
            if amount:
                label += f" +{amount:g} {name}"
        return label

    def order(self):
        indices = list(range(len(self.groups or [])))
        preferred = [g for g in self.prefer_groups if g in indices]
        return preferred + [g for g in indices if g not in preferred]


BUILD_KINDS = ("build", "cargo-test")


def lane(task):
    """'build', 'quick' or None (normal). Accepts a Task or its dict. Build kinds keep the
    build lane even when marked quick; quick's other rules (no reservation wait, local
    first, the time cap) still apply to them."""
    meta = task.get("meta", {}) if isinstance(task, dict) else task.meta
    quick = task.get("quick", False) if isinstance(task, dict) else task.quick
    if meta.get("kind") in BUILD_KINDS:
        return "build"
    return "quick" if quick else None


def prefers_local(task):
    """Try local hosts first: tasks whose kind marked local inputs (meta.local_inputs: the command
    kind sets it when argv names files in the local checkout or home, or the spec gives a literal cwd),
    and quick GPU tasks. A quick CPU-only task that may run anywhere follows cpu_host_order (eidolon
    first; LAB-PORTABLE 2026-12-07)."""
    return bool(task.meta.get("local_inputs") or task.local_only or (task.quick and task.gpu))


def timing_task(task):
    """A task of a timing job (both phases of a `timing` spec, a timing kind): it measures, so CPU
    filler keeps off its host where it can (cpu_host_order)."""
    meta = getattr(task, "meta", None) or {}
    return bool(meta.get("timing") or meta.get("timing_for") or "timing" in str(meta.get("kind") or ""))


def quiet_task(task):
    """A task that needs a quiet machine: a timing task, or one whose threads are a hard need (meta
    threads_hard, set by the scheduler from `threads_hard`). CPU filler keeps off its host where it can
    (cpu_host_order), idle overcommit never lends threads beside it, and its threads are never learned
    down (LAB-IDLE, 2026-12-07: "Timing jobs (benches on eidolon) must keep a quiet machine")."""
    meta = getattr(task, "meta", None) or {}
    return timing_task(task) or bool(meta.get("threads_hard"))


def threads_hard(task, job_spec, hosts):
    """Why a task's threads are a hard need (booked as asked, a quiet machine), or None: its spec says
    `threads_hard = true`; it is a timing task; it is in a same-host comparison (`same_host`); or it
    asks for every thread of each host it names (a CPU bench owning eidolon). `hosts`: name -> Host."""
    if (job_spec or {}).get("threads_hard") is True:
        return "threads_hard"
    if timing_task(task):
        return "a timing"
    if same_host(task, job_spec or {}):
        return "a same-host comparison"
    named = [hosts[name] for name in task.hosts or () if name in hosts]
    if named and all(task.threads >= host.cpus for host in named):
        return "every thread of the host it names"
    return None


def card_rank(host):
    """0: an owned host with no card for labd's GPU work (eidolon: its 5600 XT is for basic renders
    only); 1: another host with a card (vesper, wardian) or EC2; 2: a local host (the desktop's cards)."""
    from .core import basic_lane
    if host.kind == "local":
        return 2
    if host.kind == "ec2" or [lane for lane in host.gpu_names if not basic_lane(lane)]:
        return 1   # EC2 (only when a spec names it) by free threads beside vesper and wardian
    return 0


def cpu_host_order(task, hosts, free, usage):
    """The order a task tries hosts in (Daemon.schedule). Wrysk, 2026-12-07: "we really need to
    prioritize eidolon for any compute that doesnt require gpu so that the desktop gpus stay available
    with cpu cores". A CPU-only task that may run anywhere tries the hosts without a card first
    (eidolon), then the other hosts with a card, then the desktop; a host running a timing task comes
    last of all, so filler never lands beside a measurement while another host has room. Within a
    rank, most free threads first. A task with local inputs (or a quick GPU task) tries local hosts
    first, and a GPU task keeps the most-free-threads order (its card decides; labkit/gpuguard.py)."""
    if prefers_local(task):
        return sorted(hosts, key=lambda h: (h.kind != "local", -free(h)))
    if task.gpu:
        return sorted(hosts, key=lambda h: -free(h))
    return sorted(hosts, key=lambda h: (usage[h.name].timing > 0, card_rank(h), -free(h)))


def quick_timeout_h(task, limit_min):
    """The effective timeout of a quick task: its own timeout_h, capped at the quick limit."""
    limit = float(limit_min) / 60
    return limit if not task.timeout_h or task.timeout_h > limit else task.timeout_h


@dataclass
class Usage:
    threads: float = 0
    floating: float = 0
    mem: float = 0
    l3: dict = field(default_factory=dict)
    build: float = 0                 # threads of running build-lane tasks
    quick: float = 0                 # threads of running quick-lane tasks
    gpu: int = 0                     # GPU slots held (running, frozen or paused GPU tasks)
    gpu_tasks: list = field(default_factory=list)   # [(task, group)] holding them (the GPU lane check)
    timing: int = 0                  # running quiet tasks: timings, hard thread asks (cpu_host_order keeps filler off)
    # Exclusive holders among gpu_tasks whose card has sat idle long enough that shared tasks may start
    # beside them (labkit/gpuguard.py idle_tick; Daemon.usage marks them each pass).
    gpu_joinable: list = field(default_factory=list)

    def add(self, task, group, mem=True):
        self._threads(task, group, 1)
        if mem and quiet_task(task):
            self.timing += 1
        if mem:
            self.mem += task.mem_gb
            if getattr(task, "gpu", False):
                self.gpu += 1
                self.gpu_tasks.append((task, group))

    def release(self, task, group):
        """A frozen or paused task gives its threads back; its memory and GPU slot stay charged."""
        self._threads(task, group, -1)

    def remove(self, task, group):
        """Undo `add` for a task projected to have ended: its threads, memory and GPU slot are free."""
        self._threads(task, group, -1)
        self.mem -= task.mem_gb
        if quiet_task(task):
            self.timing = max(0, self.timing - 1)
        if getattr(task, "gpu", False):
            for index, (held, held_group) in enumerate(self.gpu_tasks):
                if held == task and held_group == group:
                    del self.gpu_tasks[index]
                    self.gpu -= 1
                    break

    def _threads(self, task, group, sign):
        charged = charges(task, group)
        # task.threads less any released instances' shares
        total = sum(charged.values()) if released_of(task, group) else task.threads
        self.threads += sign * total
        which = lane(task)
        if which:
            setattr(self, which, getattr(self, which) + sign * total)
        for index, threads in charged.items():
            if index is None:
                self.floating += sign * threads
            else:
                self.l3[index] = self.l3.get(index, 0) + sign * threads

    def copy(self):
        return replace(self, l3=dict(self.l3), gpu_tasks=list(self.gpu_tasks), gpu_joinable=list(self.gpu_joinable))


def decode_group(group):
    """A placement as stored (the tasks.grp column holds a JSON list for a spread placement).
    Anything that is not an int or a list of ints reads as floating (None), so one odd row
    never stops a pass."""
    if isinstance(group, str):
        try:
            group = json.loads(group)
        except ValueError:
            return None
    if isinstance(group, bool):
        return None
    if isinstance(group, int):
        return group
    if isinstance(group, list) and all(isinstance(g, int) and not isinstance(g, bool) for g in group):
        return group
    return None


def spread(group):
    """The per-instance group list of a spread placement, else None."""
    group = decode_group(group)
    return list(group) if isinstance(group, list) and group else None


RELEASE_FILE = "released.json"


def released_indices(items, count):
    """The valid instance indices in a release list: ints with 0 <= index < count. Anything that
    is not such a list, or a single-instance task, releases nothing."""
    if count <= 1 or not isinstance(items, list):
        return frozenset()
    return frozenset(item for item in items
                     if isinstance(item, int) and not isinstance(item, bool) and 0 <= item < count)


def parse_released(text, count):
    """RELEASE_FILE content ({"released": [index, ...]}) -> released_indices; garbage releases nothing."""
    try:
        data = json.loads(text)
    except (TypeError, ValueError):
        return frozenset()
    return released_indices(data.get("released") if isinstance(data, dict) else None, count)


def read_released(path, count):
    """Instance indices a running task's launcher has given back (RELEASE_FILE: {"released":
    [index, ...]}), kept to 0 <= index < count. A missing, unreadable or garbled file, or a
    single-instance task, releases nothing."""
    if count <= 1:
        return frozenset()
    try:
        text = Path(path).read_text()
    except OSError:
        return frozenset()
    return parse_released(text, count)


def instance_count(task, group):
    instances = spread(group)
    return len(instances) if instances else max(1, task.instances)


def released_of(task, group):
    """The released instance indices that count for this placement (Task.released, set by labd
    from RELEASE_FILE; empty when unset)."""
    count = instance_count(task, group)
    released = getattr(task, "released", None) or ()
    return frozenset(index for index in released if 0 <= index < count) if count > 1 else frozenset()


def charges(task, group):
    """{group index or None (floating): threads} that a placement charges for the task. Each
    released instance (Task.released) drops its share, threads/instances, from its own group."""
    released = released_of(task, group)
    instances = spread(group)
    if instances:
        per = task.threads / len(instances)
        kept = Counter(index for slot, index in enumerate(instances) if slot not in released)
        return {index: count * per for index, count in kept.items()}
    share = task.threads * (1 - len(released) / instance_count(task, group))
    group = decode_group(group)
    if group is None or isinstance(group, list) or group < 0:
        return {None: share}
    return {group: share}


def group_label(group):
    """g0 / g0+g1+g1 / g-: a placement for status lines."""
    instances = spread(group)
    if instances:
        return "+".join(f"g{index}" for index in instances)
    group = decode_group(group)
    return f"g{group}" if isinstance(group, int) and group >= 0 else "g-"


def instance_groups(task, group):
    """One group index per instance for a multi-instance L3 placement (launch.json), else None."""
    instances = spread(group)
    if instances:
        return instances
    group = decode_group(group)
    if task.instances > 1 and isinstance(group, int) and group >= 0:
        return [group] * task.instances
    return None


def placement_cpus(host, group):
    """The task's affinity on a host with known groups: its group, or the union of its instances'
    groups (each instance is pinned inside its own by the task's launcher). None: floating."""
    instances = spread(group)
    if instances:
        return sorted({cpu for index in set(instances) for cpu in host.groups[index]})
    group = decode_group(group)
    return host.groups[group] if isinstance(group, int) and group >= 0 else None


def event_group(group):
    """A placement for events: one index, the per-instance list, or None (floating)."""
    instances = spread(group)
    if instances:
        return instances
    group = decode_group(group)
    return group if isinstance(group, int) and group >= 0 else None


def mem_available_gb():
    try:
        for line in Path("/proc/meminfo").read_text().splitlines():
            if line.startswith("MemAvailable:"):
                return int(line.split()[1]) / 1024**2
    except OSError:
        pass
    return math.inf


NEXTEST = re.compile(r"\bcargo[\s-]+nextest\b")
# A command word `cargo` (a path ending in /cargo included), not `.cargo/` or `cargo-foo`.
CARGO = re.compile(r"(?:^|[\s;&|(/])cargo(?=\s|$)")
PINNED = re.compile(r"RUSTUP_TOOLCHAIN=(\d+\.\d+\.\d+)\b")


@functools.lru_cache(maxsize=1)
def local_tools():
    """Tools this machine has, for a local host whose `tools` hosts.toml leaves out."""
    found = []
    if shutil.which("cargo-nextest") or Path("~/.cargo/bin/cargo-nextest").expanduser().exists():
        found.append("nextest")
    if shutil.which("godot") or shutil.which("godot4"):
        found.append(toolchain.GODOT_TOOL)
    return tuple(found)


# Tools a local host always reports from what it has, even when hosts.toml lists its `tools`: Godot
# (LAB-PORTABLE 2026-12-07), which the remote probe reports the same way (toolchain.probe_lines).
DETECTED_TOOLS = frozenset({toolchain.GODOT_TOOL})


def host_tools(host):
    if host.tools is not None:
        tools = set(host.tools)
        if host.kind == "local":
            tools |= set(local_tools()) & DETECTED_TOOLS
    else:
        tools = set(local_tools()) if host.kind == "local" else set()
    return tools | set(host.probed_tools or ())


def task_text(task):
    return " ".join([*task.argv, *(task.remote_argv or ())])


def task_toolchain(task):
    """The rust version a cargo task needs off a local host, or None when it needs none."""
    if task.meta.get("toolchain") == "self":
        return None
    text = task_text(task)
    needs = set(task.needs or ())
    if not ({"rust", "nextest"} & needs or task.meta.get("kind") in BUILD_KINDS
            or CARGO.search(text) or NEXTEST.search(text)):
        return None
    pinned = PINNED.search(text)
    return pinned.group(1) if pinned else toolchain.local_toolchain()


def launch_argv(task, host, argv):
    """argv as `host` launches it: a cargo task off a local host runs under labd's toolchain there, at
    the desktop's version at launch (toolchain.env_script), never the host's own rustc."""
    version = task_toolchain(task) if host.kind != "local" and host.root else None
    if version and not toolchain.wrapped(argv):
        return toolchain.wrap(argv, version, homes=toolchain.root_expr(host.root),
                              prelude=hostos.cargo_prelude(host))
    return argv


def task_tools(task):
    """Tool names the task needs: its own `needs` plus what its command shows (cargo nextest) and
    its rust toolchain (`rust-<version>`; a local host always has it, `needs_met`)."""
    tools = set(task.needs or ()) - {"rust"}
    if NEXTEST.search(task_text(task)):
        tools.add("nextest")
    version = task_toolchain(task)
    if version:
        tools.add(toolchain.rust_tool(version))
    return tools


def missing_tools(task, host):
    """Needed tools the host lacks. A local host always has the rust (the task runs the local cargo)."""
    need = task_tools(task)
    if host.kind == "local":
        need = {t for t in need if not t.startswith(toolchain.RUST_PREFIX)}
    return need - host_tools(host)


def unprobed_benefit(task, host):
    """For plan-time checks only (Daemon.placeable): an ssh host not probed since labd started is
    assumed to have the labd toolchain the task needs, so a job pinned there survives planning before
    the first probe. It is placed only once the host is up, and so probed."""
    if host.kind != "ssh" or host.up or host.probed_tools is not None:
        return host
    return replace(host, probed_tools=sorted(t for t in task_tools(task) if toolchain.is_toolchain_tool(t)))


def local_need(task):
    """Why the task can only run on a local host, or None."""
    if task.local_only:
        return "local_only"
    if task.hidden:
        return "a hidden window (scripts/hidden.sh)"
    if task.meta.get("local_inputs"):
        return "local files its argv or cwd names"
    return None


def needs_met(task, host):
    """Does the host have what the task needs (tools, a local tree or files)?"""
    if local_need(task) and host.kind != "local":
        return False
    return not missing_tools(task, host)


def needs_label(task):
    """The task's derived needs for messages: "nextest, local files ...", or ""."""
    parts = sorted(toolchain.tool_label(t) for t in task_tools(task))
    if local_need(task):
        parts.append(local_need(task))
    return ", ".join(parts)


def allowed(task, host):
    """Static constraints only (arch, names, needs)."""
    if not host.enabled:
        return False
    if task.arch and task.arch != host.arch:
        return False
    if not needs_met(task, host):
        return False
    if host.os != hostos.LINUX and linux_binaries(task):
        return False
    names = task.hosts
    if names is None:
        return host.kind != "ec2" and host.auto_place     # EC2 costs money: a job opts in by naming it
    return host.name in names or (host.kind in names and host.auto_place)


def linux_binaries(task):
    """Does the task run a binary labd built (a `binary:` input)? Those are Linux builds (the desktop's,
    or EC2's), so a Darwin host never takes them, whatever their arch."""
    return any(str(key).startswith("binary:") for key in task.inputs or ())


def timing_host_ok(task, host):
    """May a timing / same-host task (`same_host`) run on `host`? A reference host (hosts.toml
    timing_named_only: the MacBook) takes one only when the spec names it; others always."""
    return not host.timing_named_only or bool(task.hosts and host.name in task.hosts)


def fits(task, host, usage, live_mem=None):
    """Return the placement (-1 floating, one L3 group index, or one index per instance) or None
    when the task must wait."""
    if not host.up or not allowed(task, host):
        return None
    if usage.mem + task.mem_gb > host.max_mem_gb:
        return None
    if live_mem is not None and task.mem_gb > live_mem - host.reserve_mem_gb:
        return None
    if task.gpu and gpu_waiting(task, host, usage):
        return None
    # Whole threads only: a fraction of a thread of outside noise (ssh, monitors) takes no core, and
    # counting it kept a task that fills an L3 group off an idle host (eidolon at load 0.07, 2026-10-23).
    external = math.floor(host.external_threads) if host.external_load else 0
    # Charge every running task: each pool is shared across its lane on the host, not per task.
    if not host.threads_fit(task, usage, external):
        return None
    if not task.l3:
        return -1
    if not host.groups:
        return None
    return place_l3(task, host, usage, external)


HOST_FULL = "host full"
GROUP_ROOM = "no room in one L3 group"


def misfit(task, host, usage, live_mem=None):
    """Why `fits` refused, for a wait reason only (no decision reads it): None when it fits,
    GROUP_ROOM when it would fit as a floating task (an L3 task whose groups all lack room),
    else HOST_FULL (threads, memory or the GPU slot on the host as a whole)."""
    if fits(task, host, usage, live_mem) is not None:
        return None
    if task.l3 and host.groups and fits(replace(task, l3=False), host, usage, live_mem) is not None:
        return GROUP_ROOM
    return HOST_FULL


def group_room(host, usage, index, threads, external=0):
    """Does `threads` more fit L3 group `index`: its running charge plus its share of floating and
    outside load, within the group's share of usable threads."""
    share = (usage.floating + external) * len(host.groups[index]) / host.cpus
    return usage.l3.get(index, 0) + threads + share <= host.group_cap(index)


def group_class(host, index):
    """A group's L3 class: its size when known, else the group itself (comparable only with itself)."""
    sizes = host.l3_mb
    if sizes and index < len(sizes) and sizes[index]:
        return float(sizes[index])
    return ("group", index)


def l3_order(task, host):
    """host.order(), kept to the task's L3 classes when the scheduler bound them (same_host_bind)."""
    classes = getattr(task, "l3_classes", None)
    order = host.order()
    return order if classes is None else [g for g in order if group_class(host, g) in classes]


def same_host(task, job_spec):
    """Must the job's tasks share one host and L3 class? A job with `timing` (its numbers must come
    from one machine) or an explicit same_host = true (a CPU comparison labd can't recognise)."""
    return bool(job_spec.get("same_host") or "timing" in job_spec or task.meta.get("same_host"))


def same_host_bind(task, placed, hosts):
    """Bind a same-host task to where its job already runs. `placed`: (host name, stored group) of
    the job's other tasks that run or ran (running, done, staging). Returns the host name to keep
    it on, or None when nothing is placed yet; sets task.l3_classes to the L3 classes of the placed
    tasks' groups on that host (None when they floated), which `place_l3` honours."""
    if not placed:
        task.l3_classes = None
        return None
    name = placed[0][0]
    host = hosts.get(name)
    classes = set()
    for other, group in placed:
        if other != name or host is None or not host.groups:
            continue
        group = decode_group(group)
        indices = group if isinstance(group, list) else [group] if isinstance(group, int) and group >= 0 else []
        classes.update(group_class(host, index) for index in indices if index < len(host.groups))
    task.l3_classes = classes or None
    return name


def place_l3(task, host, usage, external=0):
    """One group with room for the whole task (today's rule, and the only one for a single
    instance); else, for several instances, first-fit over the groups in preference order, as many
    instances per group as its room takes (exact for equal instances). None when they do not fit."""
    order = l3_order(task, host)
    for index in order:
        if group_room(host, usage, index, task.threads, external):
            return index
    if task.instances <= 1:
        return None
    per = task.threads // task.instances
    placed = []
    for index in order:
        count = 0
        while len(placed) + count < task.instances and group_room(host, usage, index, (count + 1) * per, external):
            count += 1
        placed += [index] * count
        if len(placed) == task.instances:
            return placed
    return None


def placements(task, host, usage, group):
    """Where a task that `fits` at `group` could start now: that placement first, then, for a task
    placed in one L3 group, every other group with room for all of it (host preference order). A
    backfill may take another group so a reserved task keeps the one it needs."""
    group = decode_group(group)
    if not task.l3 or not isinstance(group, int) or group < 0:
        return [group]
    external = math.floor(host.external_threads) if host.external_load else 0
    return [group] + [index for index in l3_order(task, host)
                      if index != group and group_room(host, usage, index, task.threads, external)]


def late_reservations(reserved, span_h, now):
    """EASY backfill's first rule: the (deadline, task) of each reservation a backfill of `span_h`
    hours started `now` would still be running at (an unknown span or start is always late)."""
    return [(deadline, other) for _, deadline, other in reserved
            if deadline is None or span_h is None or span_h <= 0 or now + span_h * 3600 > deadline]


def refits(task, host, usage, group, external=0):
    """Could a frozen task resume where it was placed: its threads (plus `external` load) inside
    the host's limit and its own L3 group(s). Its memory is still held, so memory is not checked."""
    if not host.threads_fit(task, usage, external):
        return False
    for index, threads in charges(task, group).items():
        if index is None or not host.groups or index >= len(host.groups):
            continue
        if not group_room(host, usage, index, threads, external):
            return False
    return True


def shares_lane(host, lane):
    """May shared tasks run on `lane` of `host`: a local host's lane, or an ssh host's own card
    (core.REMOTE_GPU_LANES: wardian's 3070, vesper's 3080 Ti)."""
    from .core import remote_lane
    return host.kind == "local" or (host.kind == "ssh" and remote_lane(lane))


def gpu_waiting(task, host, usage):
    """Is a GPU task kept off this host by its GPU slots alone being taken? An exclusive holder blocks
    every other task on its card, except that shared tasks may join one whose card sits idle
    (Usage.gpu_joinable, labkit/gpuguard.py idle_tick); it counts toward gpu_share_max then."""
    from .core import gpu_lane, remote_lane
    name = gpu_lane(task.gpu)
    if not task.gpu:
        return False
    held = [t for t, _ in usage.gpu_tasks if gpu_lane(t.gpu) == name]
    if name not in host.gpu_names:
        return True
    if task.gpu_share and (name == "5090" or remote_lane(name) or (name == "5080" and host.display_shared)):
        return (not shares_lane(host, name)
                or len(held) >= host.gpu_share_max
                or any(not t.gpu_share and t not in usage.gpu_joinable for t in held))
    return bool(held)


def gpu_lane_ok(task, host, group, usage, blockers, max_threads):
    """May GPU task `task`, which fits `host` now at `group`, pass the reservations of the waiting
    tasks `blockers`? Only a small GPU task, only past CPU-only reservations, and only when each
    reserved task would fit beside every GPU task on the host (this one included) with labd's other
    work gone, by labd's capacity alone. So GPU work can never starve a reserved task: it starts at
    the latest once the CPU work ahead of it has run (outside load aside)."""
    if not task.gpu or task.threads > max_threads or any(other.gpu for other in blockers):
        return False
    beside = Usage()
    for held, held_group in usage.gpu_tasks:
        beside.add(held, held_group)
    beside.add(task, group)
    bare = replace(host, external_load=False)
    return all(fits(other, bare, beside) is not None for other in blockers)


def idle_overcommit_fit(task, host, usage, live_mem, *, max_threads, max_h, margin,
                        now, max_age, unmeasured=0, hours=None):
    """Borrow measured idle CPU, never memory, GPU slots or L3 room. The caller keeps
    reservations and debits tasks launched/staged since the sample began. A whole-host
    sample cannot establish idle room inside a particular L3 group.
    `hours`: the length admission uses (Daemon.idle_h: est_h, or a learned bound); default est_h.
    Returns (placement, admission/wait reason); None reason means not in this lane.
    """
    hours = task.est_h if hours is None else hours
    # Any short task may borrow (LAB-IDLE 2026-12-07: hosts showed "N idle threads measured, 0 borrowed
    # threads" while CPU work queued; only GPU tasks could). Build-lane CPU work keeps its own overcommit
    # pool (its length hinges on cache state); a quiet task neither borrows nor has borrowers beside it.
    if (not host.idle_overcommit or task.threads > max_threads or (not task.gpu and lane(task) == "build")
            or quiet_task(task) or not hours or not math.isfinite(hours) or not 0 < hours <= max_h):
        return None, None
    prefix = "idle overcommit"
    if usage.timing:
        return None, f"{prefix}: never beside a timing or hard-thread task"
    if (host.cpu_busy is None or not math.isfinite(host.cpu_busy) or host.cpu_busy < 0
            or host.cpu_sample_at is None or not 0 <= now - host.cpu_sample_at <= max_age):
        return None, f"{prefix}: waiting for a fresh CPU sample"
    room = host.cpus - host.cpu_busy - unmeasured
    margin = max(0.0, margin)
    if room < task.threads + margin:
        return None, f"{prefix}: {room:.1f} idle threads; need {task.threads:g} + {margin:g} margin"
    # Reuse all static, live-memory and GPU occupancy checks, with CPU charges removed.
    empty_cpu = Usage(mem=usage.mem, gpu=usage.gpu, gpu_tasks=usage.gpu_tasks, gpu_joinable=usage.gpu_joinable)
    group = fits(task, replace(host, external_load=False), empty_cpu, live_mem)
    if group is None:
        return None, f"{prefix}: memory, GPU slot or host constraint"
    if task.l3:
        external = math.floor(host.external_threads) if host.external_load else 0
        group = place_l3(task, host, usage, external)
        if group is None:
            return None, f"{prefix}: waiting for L3 group room"
    return group, f"{prefix}: {room:.1f} idle threads, {task.threads:g} borrowed, {margin:g} margin"


def could_ever_fit(task, host):
    """Would the task fit on this host with nothing else running? (plan-time check)"""
    if not allowed(task, host) or task.mem_gb > host.max_mem_gb or task.threads > host.thread_limit(task):
        return False
    from .core import gpu_lane
    if task.gpu and gpu_lane(task.gpu) not in host.gpu_names:
        return False
    if task.gpu_share and (not shares_lane(host, gpu_lane(task.gpu)) or host.gpu_share_max < 1):
        return False
    if task.l3 and host.groups is not None:
        if any(task.threads <= host.group_cap(g) for g in range(len(host.groups))):
            return True
        per = task.threads // task.instances
        return task.instances > 1 and sum(host.group_cap(g) // per for g in range(len(host.groups))) >= task.instances
    return True


def toolchain_note(task, hosts):
    """Remote hosts that could take the task but for labd's toolchain there: "eidolon lacks labd
    rust 1.98.1, nextest (lab bootstrap eidolon)", joined by "; ", or None. Up, enabled ssh hosts only."""
    parts = []
    for host in hosts:
        if host.kind != "ssh" or not host.enabled or not host.up:
            continue
        gap = missing_tools(task, host)
        if not gap or not all(toolchain.is_toolchain_tool(t) for t in gap):
            continue
        if could_ever_fit(task, replace(host, probed_tools=sorted(set(host.probed_tools or ()) | gap))):
            labels = ", ".join(toolchain.tool_label(t) for t in sorted(gap))
            parts.append(f"{host.name} lacks labd {labels} (lab bootstrap {host.name})")
    return "; ".join(parts) or None


def pin_note(spec, tasks, hosts):
    """A one-line note when a spec names hosts its needs don't require, else None. `tasks`: the
    job's planned tasks; `hosts`: the owned (non-EC2) inventory hosts. EC2 is opt-in by name, so
    naming it is never a habit; only the owned hosts a pin leaves out count."""
    names = spec.get("hosts")
    if not names or not tasks:
        return None
    owned = [h for h in hosts if h.kind != "ec2" and h.enabled]
    pinned = {h.name for h in owned if h.name in names or h.kind in names}
    if not pinned and "ec2" in names:
        return None
    fit = None   # hosts that could take every task: a prebuild follows its GPU phase, so intersect
    for task in tasks:
        free = replace(task, hosts=None, meta=dict(task.meta))
        here = {h.name for h in owned if could_ever_fit(free, h)}
        fit = here if fit is None else fit & here
    extra = sorted(fit - pinned)
    if not extra:
        return None
    shown = ", ".join(str(n) for n in names)
    need = sorted({needs_label(t) for t in tasks} - {""})
    if need:
        why = f"its needs ({'; '.join(need)}) are met on {', '.join(extra)} too"
    else:
        why = f"nothing in this job needs {' or '.join(sorted(pinned)) or 'it'}; {', '.join(extra)} fits too"
    return (f"hosts = {shown}: {why}. labd places by needs; drop `hosts` unless the pin is meant "
            "(scripts/lab/README.md, Needs, not hosts)")


def local_l3_mb(groups):
    """Each local group's L3 size in MB from sysfs (its first CPU's index3), None when unreadable."""
    sizes = []
    for group in groups:
        try:
            text = Path(f"/sys/devices/system/cpu/cpu{group[0]}/cache/index3/size").read_text().strip()
            value = float(text.rstrip("KkMm"))
            sizes.append(value / 1024 if text[-1:] in "Kk" else value)
        except (OSError, ValueError, IndexError):
            return None
    return sizes


def local_groups(run_study):
    import importlib.util
    spec = importlib.util.spec_from_file_location("lab_run_study", run_study)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return [list(g) for g in module.l3_groups(os.sched_getaffinity(0))]


class Inventory:
    def __init__(self, data, run_study=None):
        self.data = data
        self.lab = data.get("lab", {})
        self.build = data.get("build", {})
        self.ec2 = data.get("ec2", {})
        self.hosts = {}
        for name, item in data.get("hosts", {}).items():
            item = dict(item)
            groups = item.pop("groups", None)
            item["evict"] = parse_evictors(name, item.get("evict", []))
            host = Host(name=name, **{k: v for k, v in item.items() if k in Host.__dataclass_fields__})
            if host.kind == "local" and run_study and groups in (None, "auto", "live"):
                host.groups = local_groups(run_study)
            elif isinstance(groups, list):
                host.groups = [list(range(g)) if isinstance(g, int) else list(g) for g in groups]
            if host.kind == "local" and host.groups and item.get("cpus") is None:
                host.cpus = sum(map(len, host.groups))
            if host.kind == "local" and host.groups and host.l3_mb is None and groups in (None, "auto", "live"):
                host.l3_mb = local_l3_mb(host.groups)
            if host.kind != "local":
                host.up = False       # until a probe says otherwise
            if host.os not in hostos.OSES:
                raise ValueError(f"hosts.{name}.os: {host.os!r} is not one of {', '.join(hostos.OSES)}")
            if host.os == hostos.DARWIN and (host.kind != "ssh" or host.launcher != "darwin"):
                raise ValueError(f"hosts.{name}: an os = \"darwin\" host is kind \"ssh\" with launcher \"darwin\"")
            if host.launcher == "darwin" and host.os != hostos.DARWIN:
                raise ValueError(f"hosts.{name}.launcher: \"darwin\" needs os = \"darwin\"")
            if host.caffeinate and host.os != hostos.DARWIN:
                raise ValueError(f"hosts.{name}.caffeinate: only a darwin host has caffeinate")
            self.hosts[name] = host

    @classmethod
    def load(cls, path, run_study=None):
        with open(path, "rb") as stream:
            return cls(tomllib.load(stream), run_study)

    def get(self, key, default):
        return self.lab.get(key, default)

    def instance_type(self, name):
        return dict(self.ec2.get("instance_types", {}).get(name, {}))
