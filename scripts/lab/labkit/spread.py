"""Which owned hosts could ever run a job's tasks, and why the others cannot (LAB-PORTABLE).

Wrysk, 2026-12-07: "THIS IS A REALLY BIG PROBLEM AND I KEEP ASKING AND MAKING RULES LIEK STOP CONFINING
JOBS TO A SINGLE MACHINE". `lab submit` warns when a task that is not a timing can run on one host only
and names the cause per other host (a memory or thread ask larger than the host, `local_only`, local
paths its scripts name, a named card, a card's memory, a tool the host lacks); a spec saying
`confine = "refuse"` is refused instead (the merge checks, the capture template). `lab status` shows the
note beside the job. Placement itself is labd's (labkit/hosts.py, gpuguard.py): this only reads the
same static rules, with the whole host free.

Assumed at submit, where the daemon's probes are not to hand: an ssh host has labd's toolchain, nextest
and Godot (it is bootstrapped; labd still places by what its probe finds). Not counted: EC2 (paid,
opt-in by name), disabled hosts, hosts that take only jobs naming them, a timing job's tasks and a tree
job's `home` step (the desktop by design).
"""

from dataclasses import replace

from . import toolchain
from .core import gpu_lane
from .gpuguard import FALLBACK_FROM, FALLBACK_LANES, LANE_VRAM_GB, DEFAULT_VRAM_GB, any_card, in_timing_job
from .hosts import allowed, could_ever_fit, host_tools, local_need, missing_tools, shares_lane, task_tools

ASSUMED_REMOTE = (toolchain.NEXTEST_TOOL, toolchain.GODOT_TOOL)
ANY_CARD_LANES = (FALLBACK_FROM, *FALLBACK_LANES)   # the order labd tries (gpuguard any_card)
RESERVE_GB = 3   # labd keeps this free on a card beside the declared peaks


def owned(hosts):
    return [h for h in hosts if h.kind != "ec2" and h.enabled and h.auto_place]


def assume_tools(task, host):
    """An ssh host as labd will see it once probed: with labd's toolchain, nextest and Godot."""
    if host.kind != "ssh":
        return host
    have = {t for t in task_tools(task) if toolchain.is_toolchain_tool(t) or t in ASSUMED_REMOTE}
    return replace(host, probed_tools=sorted(set(host.probed_tools or ()) | have))


def card_lanes(task, host):
    """The lanes of `host` the task could be given: its named lane, or for an any-card task every card
    labd may give it (gpuguard any_card) whose memory holds its declared peak and the reserve."""
    if not task.gpu:
        return [None]
    if not any_card(task):
        return [gpu_lane(task.gpu)] if gpu_lane(task.gpu) in host.gpu_names else []
    lanes = []
    for lane in ANY_CARD_LANES:
        if lane not in host.gpu_names:
            continue
        size = LANE_VRAM_GB.get(lane)
        vram = task.vram_gb if task.vram_gb else (None if lane == "5090" else DEFAULT_VRAM_GB)
        if size is not None and vram is not None and vram + RESERVE_GB > size:
            continue
        if task.gpu_share and not shares_lane(host, lane) and lane != "5080":
            continue
        lanes.append(lane)
    return lanes


def fits(task, host):
    host = assume_tools(task, host)
    for lane in card_lanes(task, host):
        probe = task if lane is None else replace(task, gpu=lane, gpu_share=task.gpu_share and lane != "5080")
        if could_ever_fit(probe, host):
            return True
    return False


def why_not(task, host):
    """One short reason the task can never run on `host` (the whole host free)."""
    host = assume_tools(task, host)
    if task.hosts and not allowed(task, host):
        return "the spec's hosts leave it out"
    need = local_need(task)
    if need and host.kind != "local":
        stray = (task.meta.get("portable") or {}).get("stray") or []
        return need + (f" ({', '.join(stray[:3])})" if stray and need.startswith("local files") else "")
    if task.arch and task.arch != host.arch:
        return f"arch {task.arch}"
    gap = missing_tools(task, host)
    if gap:
        return "no " + ", ".join(toolchain.tool_label(t) for t in sorted(gap))
    if task.mem_gb > host.max_mem_gb:
        return f"mem_gb {task.mem_gb:g} > its {host.max_mem_gb:g}"
    if task.threads > host.thread_limit(task):
        return f"threads {task.threads:g} > its {host.thread_limit(task)}"
    if task.gpu:
        if not host.gpu_names:
            return "no card"
        if not any_card(task):
            return f"names the {gpu_lane(task.gpu)} card"
        if not card_lanes(task, host):
            vram = task.vram_gb or DEFAULT_VRAM_GB
            return f"vram_gb {vram:g} + {RESERVE_GB} reserve > its card"
    return "no room in one L3 group" if task.l3 else "does not fit"


def confinement(spec, tasks, hosts):
    """Notes for tasks that can run on one owned host only (or none): "TASK can run only on HOST
    (other: reason; ...)". Empty when every task has at least two hosts."""
    pool = owned(hosts)
    notes = []
    for task in tasks:
        if in_timing_job(task, spec) or task.meta.get("home_for"):
            continue
        free = replace(task, meta=dict(task.meta))
        able = [h.name for h in pool if fits(free, h)]
        if len(able) > 1:
            continue
        others = "; ".join(f"{h.name}: {why_not(free, h)}" for h in pool if h.name not in able)
        where = f"only on {able[0]}" if able else "on no host"
        notes.append(f"{task.name} can run {where} ({others})")
    return notes
