#!/usr/bin/env python3
"""Run one labd task on the execution host (standalone: stdlib, no labkit imports).

    taskwrap.py LAUNCH.json

It scrubs display variables (no task can reach a compositor), applies idle priority
(the equivalent of `chrt -i 0 nice -n 19`), confines the child to its L3 group, and
writes rc.json atomically when the child ends. labd reads rc.json to reconcile, so a
daemon restart never loses a result. CPU numbers for a group come from this host's
own sysfs (run-study.py beside it) unless the launch names explicit local CPUs.

A task of several instances (instance_groups: one group index per instance) is confined to
the union of its instances' groups, and LABD_INSTANCE_CPUS tells its launcher where each
instance goes: one CPU list per instance, `;`-separated (scripts/studies/batch.py pins each
child world to one of them).

rc.json and pid.json carry `boot_id`, the host's /proc/sys/kernel/random/boot_id while the task
ran: labd's poll reads the current one, so a run killed by its host's shutdown or reboot is told
from one killed on a host that stayed up (daemon.py `shutdown_kill`).

On macOS (labkit/hostos.py) the boot id is `sysctl kern.bootsessionuuid`, the memory peak comes from
ps (RSS of the child's process group and descendants), and there is no CPU pinning or SCHED_IDLE:
the launch's group is ignored, idle is nice 19 alone, rlimit_as_gb is not applied; wrap.log says so.
"""

import importlib.util
import json
import os
from pathlib import Path
import resource
import signal
import subprocess
import sys
import threading
import time

BOOT_ID = "/proc/sys/kernel/random/boot_id"
DARWIN = sys.platform == "darwin"
PINNING = hasattr(os, "sched_setaffinity")    # Linux; macOS has no CPU affinity
DISPLAY_VARS = ("DISPLAY", "WAYLAND_SOCKET", "HYPRLAND_INSTANCE_SIGNATURE", "XAUTHORITY")


def atomic(path, text):
    temporary = path.with_name(f".{path.name}.tmp")
    temporary.write_text(text)
    temporary.replace(path)


def boot_id(path=BOOT_ID):
    if DARWIN and path == BOOT_ID:
        try:
            return subprocess.run(["sysctl", "-n", "kern.bootsessionuuid"], capture_output=True, text=True,
                                  timeout=5).stdout.strip() or None
        except (OSError, subprocess.SubprocessError):
            return None
    try:
        return Path(path).read_text().strip() or None
    except OSError:
        return None


def host_groups(spec):
    module_spec = importlib.util.spec_from_file_location("run_study", spec["run_study"])
    module = importlib.util.module_from_spec(module_spec)
    module_spec.loader.exec_module(module)
    return module.l3_groups(os.sched_getaffinity(0))


def instance_cpus(spec):
    """One CPU set per instance, or None for a single-instance task."""
    if spec.get("instance_cpus"):
        return [set(cpus) for cpus in spec["instance_cpus"]]
    if not spec.get("instance_groups"):
        return None
    groups = host_groups(spec)
    return [set(groups[index % len(groups)]) for index in spec["instance_groups"]]


def group_cpus(spec, instances=None):
    if spec.get("cpus"):
        return set(spec["cpus"])
    if instances:
        return set().union(*instances)
    if spec.get("group") is None:
        return None
    groups = host_groups(spec)
    return set(groups[spec["group"] % len(groups)])


def cpu_text(cpus):
    return ",".join(str(cpu) for cpu in sorted(cpus))


def verify(pid, cpus, log):
    time.sleep(2)
    for task in Path(f"/proc/{pid}/task").glob("*"):
        try:
            if not os.sched_getaffinity(int(task.name)) <= cpus:
                log.write(f"warning: thread {task.name} widened its affinity beyond {sorted(cpus)}\n")
        except (ProcessLookupError, OSError):
            pass
    log.flush()


def ps_tree_mem_gb(root):
    """macOS: resident memory (ps RSS, shared pages included) of the child's process group (its
    session leader's) and descendants, in GB."""
    out = subprocess.run(["ps", "-axo", "pid=,ppid=,pgid=,rss="], capture_output=True, text=True, timeout=10).stdout
    rows = [tuple(int(x) for x in line.split()) for line in out.splitlines() if len(line.split()) == 4]
    children, members = {}, {pid for pid, _, pgid, _ in rows if pgid == root}
    for pid, parent, _, _ in rows:
        children.setdefault(parent, []).append(pid)
    stack = [root]
    while stack:
        pid = stack.pop()
        members.add(pid)
        stack.extend(children.get(pid, ()))
    return sum(rss for pid, _, _, rss in rows if pid in members) / 1024**2


def tree_pids(root):
    """Linux: the child's session (its session leader is `root`) and every descendant of `root`."""
    parents, members = {}, set()
    for entry in Path("/proc").iterdir():
        if not entry.name.isdigit():
            continue
        try:
            stat = (entry / "stat").read_text()
        except OSError:
            continue
        fields = stat[stat.rindex(")") + 2:].split()
        pid = int(entry.name)
        parents[pid] = int(fields[1])
        if int(fields[3]) == root:
            members.add(pid)
    children = {}
    for pid, parent in parents.items():
        children.setdefault(parent, []).append(pid)
    stack = [root]
    while stack:
        pid = stack.pop()
        members.add(pid)
        stack.extend(children.get(pid, ()))
    return members


def tree_mem_gb(root):
    """Private resident memory (RssAnon + RssShmem) of the child's session and descendants, in GB.
    Shared libraries and file cache are left out: this is what the task takes from the host."""
    if not Path("/proc").is_dir():
        return ps_tree_mem_gb(root)
    kb = 0
    for pid in tree_pids(root):
        try:
            for line in Path(f"/proc/{pid}/status").read_text().splitlines():
                if line.startswith(("RssAnon:", "RssShmem:")):
                    kb += int(line.split()[1])
        except OSError:
            pass
    return kb / 1024**2


LAB_GPU_DEVICE = ("10de", "2b85")   # PCI vendor:device of the card lab GPU work uses (RTX 5090)


def compute_gpu_present(device, root="/sys/bus/pci/devices"):
    """Whether a PCI device with this vendor:device id is in this machine."""
    try:
        for d in Path(root).iterdir():
            try:
                if ((d / "vendor").read_text().strip(), (d / "device").read_text().strip()) == \
                        (f"0x{device[0]}", f"0x{device[1]}"):
                    return True
            except OSError:
                continue
    except OSError:
        pass
    return False


def tree_cpu_s(root):
    """Linux: CPU seconds (user + system, with the reaped children each one counts) of the child's
    session and descendants, or None off Linux. A process moved into another cgroup (a
    `systemd-run --scope` inside a task) is still a descendant, so it counts here. A process that
    ended and is not yet reaped drops out until its parent reaps it: the total can dip briefly."""
    if not Path("/proc").is_dir():
        return None
    ticks = 0
    for pid in tree_pids(root):
        try:
            stat = Path(f"/proc/{pid}/stat").read_text()
            fields = stat[stat.rindex(")") + 2:].split()
            ticks += sum(int(x) for x in fields[11:15])   # utime stime cutime cstime
        except (OSError, ValueError):
            pass
    return ticks / os.sysconf("SC_CLK_TCK")


# CPU_FILE: the task's CPU time so far, written every CPU_EVERY_S while it runs, so labd's poll can
# tell a task on another host that uses no CPU (labkit/runwatch.py `idle` events): {"cpu_s", "at"}.
CPU_FILE = "cpu.json"
WAIT_FILE = "wait.json"   # labkit/snaprun.py write_wait: what the task's wrapper waits for
CPU_EVERY_S = 30.0


def sample_peak(root, peak, every=2.0, lab=None, cpu_every=CPU_EVERY_S):
    last_cpu = -cpu_every
    while True:
        try:
            peak[0] = max(peak[0], tree_mem_gb(root))
        except Exception:  # noqa: BLE001 - sampling must never take the task down
            pass
        if lab is not None and time.monotonic() - last_cpu >= cpu_every:
            last_cpu = time.monotonic()
            try:
                cpu = tree_cpu_s(root)
                if cpu is not None:
                    atomic(lab / CPU_FILE, json.dumps(dict(cpu_s=round(cpu, 2), at=time.time())))
            except Exception:  # noqa: BLE001
                pass
        time.sleep(every)


def amd_free_vram(card):
    """GiB free on an amdgpu card from sysfs: card = {"path": "/sys/bus/pci/devices/...", "device":
    "1002:731f"}. The card there must still be that device (labkit/gpuguard.py amd_free_gib)."""
    path = Path(card["path"])
    found = ":".join((path / name).read_text().strip().lower().removeprefix("0x") for name in ("vendor", "device"))
    if found != card["device"]:
        raise ValueError(f"the card at {path} is {found}, not {card['device']}")
    total = int((path / "mem_info_vram_total").read_text())
    used = int((path / "mem_info_vram_used").read_text())
    if total <= 0 or not 0 <= used <= total:
        raise ValueError("invalid free VRAM reading")
    return (total - used) / 1024**3


def watch_display_vram(unit, lab, stopped, lane="5080", launcher="systemd", child=None, card=None):
    """Survives labd restarts; kills only this task's unit or its owned child session. `card` (an AMD
    lane's sysfs path and device id) reads amdgpu's sysfs instead of nvidia-smi."""
    while not stopped.is_set():
        began = time.monotonic()
        reason = None
        try:
            if card:
                free = amd_free_vram(card)
            else:
                done = subprocess.run(["nvidia-smi", "--query-gpu=memory.free", "-i", "1" if lane == "5080" else "0",
                                       "--format=csv,noheader,nounits"], capture_output=True, text=True, timeout=2)
                if done.returncode:
                    raise ValueError(done.stderr.strip() or "nvidia-smi failed")
                free = float(done.stdout.strip()) / 1024
            if not 0 <= free < float("inf"):
                raise ValueError("invalid free VRAM reading")
            if free < 1.5:
                reason = f"{lane} VRAM watchdog: {free:.2f} GiB free, below 1.5 GiB safety floor"
        except (OSError, ValueError, subprocess.TimeoutExpired) as error:
            reason = f"{lane} VRAM watchdog: cannot sample free VRAM: {error}"
        if reason:
            # The unit kill includes this wrapper. Persist the cause before killing it so the
            # daemon can report failure even when no rc.json could be written.
            atomic(lab / "gpu-failure.json", json.dumps(dict(reason=reason, at=time.time())))
            if launcher == "setsid" and child is not None:
                try:
                    os.killpg(child, signal.SIGKILL)
                except ProcessLookupError:
                    pass
                return
            try:
                killed = subprocess.run(["systemctl", "--user", "kill", "--kill-whom=all",
                                         "--signal=SIGKILL", f"{unit}.service"],
                                        capture_output=True, text=True, timeout=2)
                if killed.returncode == 0:
                    return
            except (OSError, subprocess.TimeoutExpired):
                pass  # retry, and the daemon also sees the durable failure
        stopped.wait(max(0, 2 - (time.monotonic() - began)))


def main():
    spec = json.loads(Path(sys.argv[1]).read_text())
    lab = Path(spec["lab_dir"])
    lab.mkdir(parents=True, exist_ok=True)
    rc_path = lab / "rc.json"
    rc_path.unlink(missing_ok=True)
    boot = boot_id()
    (lab / "gpu-failure.json").unlink(missing_ok=True)
    (lab / "released.json").unlink(missing_ok=True)   # hosts.RELEASE_FILE: a new attempt starts with none
    for name in (CPU_FILE, WAIT_FILE):
        (lab / name).unlink(missing_ok=True)   # the last attempt's readings are not this one's
    log = (lab / "wrap.log").open("a")
    env = os.environ.copy()
    for name in DISPLAY_VARS + tuple(spec.get("env_unset", [])):
        env.pop(name, None)
    # An unset WAYLAND_DISPLAY falls back to wayland-0, which may be the live compositor.
    env["WAYLAND_DISPLAY"] = "labd-no-display"
    env["CLAUDECODE"] = "1"        # cubarium refuses windows unless hidden.sh launched it
    env["LABD_TASK"] = "1"
    # Lab cargo builds stay at 4 jobs even if labd inherited a shell that exports more (a spec's env may still set it).
    env["CARGO_BUILD_JOBS"] = "4"
    # Default to the compute RTX 5090. labd supplies a validated, explicit selector for
    # named GPU tasks, including admitted 5080 work; its launch env overrides this fallback.
    if compute_gpu_present(LAB_GPU_DEVICE):
        env["MESA_VK_DEVICE_SELECT"] = f"{LAB_GPU_DEVICE[0]}:{LAB_GPU_DEVICE[1]}!"
    env.update({k: str(v) for k, v in spec.get("env", {}).items()})
    argv = list(spec["argv"])
    if spec.get("hidden_script"):
        argv = [spec["hidden_script"], *argv]
    if PINNING:
        instances = instance_cpus(spec)
        cpus = group_cpus(spec, instances)
    else:
        instances = cpus = None
        log.write("no CPU pinning on this OS (macOS): the launch's group is not applied; idle = nice 19 only\n")
    rlimit_as_gb = spec.get("rlimit_as_gb")
    if rlimit_as_gb and DARWIN:
        log.write(f"rlimit_as_gb {rlimit_as_gb} not applied on macOS\n")
        rlimit_as_gb = None
    # snaprun.py writes what it waits for here (a shared target another job holds); labd's poll reads it.
    env["LABD_WAIT_FILE"] = str(lab / WAIT_FILE)
    if instances:
        env["LABD_INSTANCE_CPUS"] = ";".join(cpu_text(group) for group in instances)
        # The launcher lists instances it gives back here (hosts.py header: released instances).
        env["LABD_RELEASE_FILE"] = str(lab / "released.json")

    def prepare():
        if cpus:
            os.sched_setaffinity(0, cpus)
        if spec.get("idle"):
            os.setpriority(os.PRIO_PROCESS, 0, 19)
            if hasattr(os, "SCHED_IDLE"):
                os.sched_setscheduler(0, os.SCHED_IDLE, os.sched_param(0))
        if rlimit_as_gb:
            limit = int(float(rlimit_as_gb) * 1024**3)
            resource.setrlimit(resource.RLIMIT_AS, (limit, limit))

    for key in ("stdout", "stderr"):
        Path(spec[key]).parent.mkdir(parents=True, exist_ok=True)
    cancelled = []
    with open(spec["stdout"], "ab") as out, open(spec["stderr"], "ab") as err:
        try:
            child = subprocess.Popen(argv, cwd=spec.get("cwd") or None, env=env, stdin=subprocess.DEVNULL,
                                     stdout=out, stderr=err, preexec_fn=prepare, start_new_session=True)
        except OSError as error:
            err.write(f"labd: cannot start {argv[0]}: {error}\n".encode())
            atomic(rc_path, json.dumps(dict(rc=127, ended=time.time(), error=str(error), boot_id=boot)))
            return 127
        atomic(lab / "pid.json", json.dumps(dict(wrapper=os.getpid(), child=child.pid, boot_id=boot)))
        log.write(f"started pid {child.pid} cpus={sorted(cpus) if cpus else 'inherited'} idle={bool(spec.get('idle'))}\n")
        log.flush()

        def forward(signum, _frame):
            cancelled.append(signum)
            try:
                os.killpg(child.pid, signal.SIGTERM)
            except ProcessLookupError:
                pass

        for signum in (signal.SIGTERM, signal.SIGINT, signal.SIGHUP):
            signal.signal(signum, forward)
        if cpus:
            threading.Thread(target=verify, args=(child.pid, cpus, log), daemon=True).start()
        peak = [0.0]
        threading.Thread(target=sample_peak, args=(child.pid, peak), kwargs=dict(lab=lab), daemon=True).start()
        watchdog_stop = threading.Event()
        if spec.get("gpu_watch_unit"):
            threading.Thread(target=watch_display_vram,
                             args=(spec["gpu_watch_unit"], lab, watchdog_stop, spec.get("gpu_watch_lane", "5080"),
                                   spec.get("gpu_watch_launcher", "systemd"), child.pid,
                                   spec.get("gpu_watch_card")), daemon=True).start()
        while True:
            try:
                rc = child.wait()
                break
            except InterruptedError:
                continue
    watchdog_stop.set()
    usage = resource.getrusage(resource.RUSAGE_CHILDREN)   # the child and every descendant it reaped
    atomic(rc_path, json.dumps(dict(rc=rc, ended=time.time(), cancelled=bool(cancelled),
                                    mem_peak_gb=round(peak[0], 2),
                                    cpu_s=round(usage.ru_utime + usage.ru_stime, 2), boot_id=boot)))
    log.write(f"ended rc={rc} mem_peak_gb={peak[0]:.2f}\n")
    log.close()
    return 0 if rc == 0 else min(abs(rc), 255) or 1


if __name__ == "__main__":
    sys.exit(main())
