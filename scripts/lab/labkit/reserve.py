"""Desktop GPU reserve: CPU-only work leaves the desktop's GPU lanes room (LABD-PLACE).

Wrysk, 2026-12-05: "we could also make labd dynamically reallocate to push jobs that dont require
gpu to another machine thats free when gpu runs are requests". Agreed scope: placement time only.
A running task is never stopped or moved.

A local host with `gpu_reserve_threads` / `gpu_reserve_mem_gb` (hosts.toml) keeps that block for
its GPU tasks: a task on one of the host's own GPU lanes, or the CPU prebuild of one (the GPU phase
runs where its prebuild built). Every other task is a CPU task here.

- A CPU task that can also run elsewhere (its candidate hosts, after every pin, need and binding,
  include another up host that could ever take it) tries the other hosts first: the reserve host is
  the desktop, and CPU work belongs on idle machines (Wrysk, 2026-12-05: "spread them better around
  the cluster"). It falls back to the reserve host only when no other host takes it now. A quick
  task keeps local-first order unless the reserve host is busy (a GPU task waits or runs there, or
  it would dip into the reserve).
- While a GPU task waits for the host (its deps done, its GPU slot free, able to fit there), no such
  mobile CPU task may start there unless the reserve still fits beside it, and none takes a
  reservation there: it is held with that reason instead. When no GPU task waits, it may use the
  reserve.
- A task that can run only on the reserve host (local_only, local files, a pin, a timing or same-host
  binding, or no other host that could ever take it) is never held by the reserve: it competes by
  priority under the ordinary reservation rules (EASY backfill), as a waiting GPU task does. So a
  waiting GPU task that cannot start (no room in one L3 group, memory) never holds the desktop-only
  queue, and a higher-priority desktop-only job goes first (2026-12-05: the app extension rebuild,
  priority 20, waited 40 minutes behind a priority-10 Godot prebuild that could not start).

The reserve is a normal-lane probe (threads, memory), checked with `fits` against the host's usage
with the CPU task added: build and quick pools above usable do not count toward it, outside load
does. When a waiting GPU task needs one L3 group, the probe needs one too, so the room kept is room
that task can use, not threads spread over both groups.
"""

from dataclasses import replace

from .core import Task, gpu_lane
from .hosts import could_ever_fit, fits


def reserve_of(host):
    """(threads, mem_gb) the host keeps for its own GPU lanes, or None."""
    if host.kind != "local":
        return None
    threads = max(0, int(host.gpu_reserve_threads or 0))
    mem = max(0.0, float(host.gpu_reserve_mem_gb or 0))
    return (threads, mem) if threads or mem else None


def reserve_label(host):
    threads, mem = reserve_of(host)
    return f"{threads} threads, {mem:g} GB"


def gpu_task_of(task, host, gpu_for=None):
    """Is `task` a GPU task of this host's lanes: on one itself, or the prebuild of one
    (`gpu_for`: the gpu value of the task its prebuild serves)?"""
    lanes = host.gpu_names
    return any(lane is not None and lane in lanes for lane in (gpu_lane(task.gpu), gpu_lane(gpu_for)))


def keeps_reserve(task, host, usage, group, live_mem=None, l3=False):
    """Would the host's reserve still fit beside `task` placed at `group`? `l3`: a waiting GPU task
    needs one L3 group, so the reserve must be whole inside one group."""
    reserve = reserve_of(host)
    if reserve is None:
        return True
    threads, mem = reserve
    probe = Task(name="gpu-reserve", argv=["true"], threads=max(1, threads), mem_gb=mem,
                 l3=bool(l3 and host.groups))
    after = usage.copy()
    after.add(task, group)
    memory = None if live_mem is None else live_mem - task.mem_gb
    return fits(probe, replace(host, enabled=True, up=True), after, memory) is not None


def can_leave(task, host, candidates):
    """Another up host among the task's candidates could ever take it."""
    return any(other.name != host.name and other.up and could_ever_fit(task, other) for other in candidates)


def busy_reason(task, host, usage, live_mem, waiting, running, l3=False):
    """Why a mobile CPU task tries other hosts before the reserve host: always, but for a quick task
    on a desktop that is not busy (None)."""
    if waiting:
        return f"{host.name} kept for {len(waiting)} waiting GPU task{'s' if len(waiting) > 1 else ''}"
    if running:
        return f"{host.name} reserve ({reserve_label(host)}) kept for its running GPU jobs"
    group = fits(task, host, usage, live_mem)
    if group is None or not keeps_reserve(task, host, usage, group, live_mem, l3):
        return f"{host.name} reserve ({reserve_label(host)}) kept for GPU jobs"
    if task.quick:
        return None   # a quick task keeps local-first order on an idle desktop (seconds-long, no upload)
    return f"{host.name} kept for GPU and interactive work: CPU work tries idle hosts first"


def hold_reason(host, owners):
    """The wait reason of a CPU task held off a reserve host: `owners` are the waiting GPU tasks."""
    first = owners[0] if owners else "?"
    more = f" (+{len(owners) - 1} more)" if len(owners) > 1 else ""
    return (f"held off {host.name}: its reserve ({reserve_label(host)}) is kept for waiting GPU task "
            f"{first}{more}")


def running_gpu(host, usage):
    """GPU tasks of the host's own lanes running there now."""
    return [t for t, _ in usage.gpu_tasks if gpu_task_of(t, host)]


__all__ = ["busy_reason", "can_leave", "gpu_task_of", "hold_reason", "keeps_reserve",
           "reserve_label", "reserve_of", "running_gpu"]
