"""Independent tests: labd sweeps dead cargo-slot mirrors on remote hosts (daemon.py janitor,
sweep_mirrors, collect_mirror_sweeps, mirror_sweep_running, disk_refusal).

The sweep tool is a small bash script in a temp dir (the `[build] mirror_sweep` value). It records
its argv, pid, session and nice value, then (if a hold file exists) waits for the hold to go, then
prints a chosen output. Hosts are ssh-kind copies of the harness's desktop; the daemon clock is a
variable the test moves. Every wait is bounded and every process a test starts is killed at teardown.
"""

from dataclasses import replace
import json
import os
from pathlib import Path
import signal
import time

import pytest

import test_fair
from labkit.core import Task
from labkit.store import read_events

TOOL = r"""#!/bin/bash
# fake slot-mirror.sh: record, optionally hold, print the chosen output
dir="$(dirname "$0")"
host="${@: -1}"
stat="$(cat /proc/$$/stat)"; read -r -a f <<< "${stat##*) }"   # f[3] session, f[16] nice
printf '%s\n' "$(printf '%s ' "$@") | $$ ${f[3]} ${f[16]}" >> "$dir/calls"
if [ -e "$dir/child-$host" ]; then sleep 30 & echo $! > "$dir/childpid-$host"; fi
for _ in $(seq 400); do [ -e "$dir/hold-$host" ] || break; sleep 0.05; done
[ -e "$dir/out-$host" ] && cat "$dir/out-$host"
exit "$(cat "$dir/rc-$host" 2>/dev/null || echo 0)"
"""

T0 = 5000.0


def wait_for(predicate, what, limit=10.0):
    deadline = time.monotonic() + limit
    while not predicate():
        if time.monotonic() > deadline:
            raise AssertionError(f"timed out after {limit}s waiting for {what}")
        time.sleep(0.02)


class TestMirrorSweep:
    @pytest.fixture(autouse=True)
    def harness(self, tmp_path):
        case = test_fair.FairTests("test_build_priority_wins_when_room_frees")
        case.setUp()
        self.case, self.d, self.dir = case, case.d, tmp_path
        self.now = T0
        self.d.clock = lambda: self.now
        # Only the sweep is under test; the other janitor duties need real remotes.
        self.d.prune_trees = lambda paced=True: None
        self.d.prune_artifacts = lambda: None
        self.d.prune_remotes = lambda: None
        self.logs = []
        self.d.log = self.logs.append
        self.tool = tmp_path / "slot-mirror.sh"
        self.tool.write_text(TOOL)
        self.tool.chmod(0o755)
        self.d.inv.build.update(mirror_sweep=str(self.tool), mirror_sweep_max=7, mirror_sweep_timeout_s=10_000)
        try:
            yield
        finally:
            for (_argv, pid, _sid, _nice) in self.calls():
                for kill in (os.killpg, os.kill):
                    try:
                        kill(pid, signal.SIGKILL)
                    except OSError:
                        pass
            for child in tmp_path.glob("childpid-*"):
                try:
                    os.kill(int(child.read_text()), signal.SIGKILL)
                except (OSError, ValueError):
                    pass
            for hold in tmp_path.glob("hold-*"):
                hold.unlink()
            try:
                self.d.collect_mirror_sweeps()   # reaps the killed ones and closes their logs
            except Exception:  # noqa: BLE001 - teardown only
                pass
            case.doCleanups()

    # ---------------------------------------------------------------- helpers
    def host(self, name, **kw):
        desktop = self.d.inv.hosts["desktop"]
        host = replace(desktop, name=name, kind=kw.pop("kind", "ssh"), address="local",
                       root=str(self.dir / f"root-{name}"), disk_free_gb=None, **kw)
        self.d.inv.hosts[name] = host
        return host

    def calls(self):
        path = self.dir / "calls"
        out = []
        for line in (path.read_text().splitlines() if path.exists() else []):
            argv, _, ids = line.partition(" | ")
            pid, sid, nice = ids.split()
            out.append((argv.split(), int(pid), int(sid), int(nice)))
        return out

    def swept(self):
        return [argv[-1] for argv, *_ in self.calls()]

    def hold(self, name):
        (self.dir / f"hold-{name}").touch()

    def release(self, name):
        (self.dir / f"hold-{name}").unlink()

    def output(self, name, text, rc=0):
        (self.dir / f"out-{name}").write_text(text)
        (self.dir / f"rc-{name}").write_text(str(rc))

    def tick(self, advance=601.0):
        """One janitor tick: the clock moves past the 600 s janitor interval first."""
        self.now += advance
        self.d.janitor()

    def finish(self, name, launched):
        """Wait (bounded) until the fake tool on `name` has run and exited, then collect."""
        wait_for(lambda: len([h for h in self.swept() if h == name]) >= launched, f"sweep {name} to start")
        wait_for(lambda: not self.d.mirror_sweep_running(name), f"sweep {name} to exit")
        self.d.janitor()   # same clock: collects without a new tick

    def events(self):
        records, _ = read_events(self.d.paths.events)
        return [r for r in records if r["event"] == "mirrors-swept"]

    def running_task(self, job, host, **meta):
        self.case.task(job, "run", state="running", host=host, meta=meta)

    # ---------------------------------------------------------------- launching
    def test_janitor_launches_niced_detached_sweep_without_waiting_for_it(self):
        self.host("far")
        self.d.inv.build["mirror_hosts"] = ["far"]
        self.hold("far")
        started = time.monotonic()
        self.tick()
        assert time.monotonic() - started < 5, "janitor waited for the sweep"
        wait_for(lambda: self.calls(), "the sweep tool to record its call")
        assert self.d.mirror_sweep_running("far"), "the janitor returned only after the sweep ended"
        [(argv, pid, sid, nice)] = self.calls()
        assert argv == ["sweep", "--max", "7", "far"]
        assert nice == 19
        assert sid == pid and sid != os.getsid(0), "the sweep is not in its own session"

    def test_missing_tool_launches_nothing(self):
        self.host("far")
        self.d.inv.build.update(mirror_hosts=["far"], mirror_sweep=str(self.dir / "absent.sh"))
        self.tick()
        assert not self.d.mirror_sweep_running("far")
        assert self.d.disk_refusal(Task(name="t", argv=["true"], meta=dict(timing=True)),
                                   self.d.inv.hosts["far"]) is None

    def test_only_up_enabled_remote_mirror_hosts_not_backing_off_are_swept(self):
        self.host("far")
        self.host("elsewhere")                     # remote, but not a mirror host
        self.host("down", up=False)
        self.host("off", enabled=False)
        self.host("cloud", kind="ec2")
        self.host("flaky")
        self.d.inv.build["mirror_hosts"] = ["desktop", "down", "off", "cloud", "flaky", "ghost", "far"]
        self.now += 601
        self.d.transport_failed("flaky")           # backing off from it at the tick's time
        assert self.d.backing_off("flaky")
        self.d.janitor()
        self.finish("far", 1)
        assert self.swept() == ["far"]

    def test_timing_or_threads_hard_task_defers_only_its_own_host(self):
        for name in ("timed", "hard", "busy", "idle"):
            self.host(name)
        self.running_task("bench", "timed", timing=True)
        self.running_task("strict", "hard", threads_hard=True)
        self.running_task("sim", "busy")             # an ordinary task does not defer a sweep
        self.d.inv.build["mirror_hosts"] = ["timed", "hard", "busy", "idle"]
        self.tick()
        self.finish("busy", 1)
        self.finish("idle", 1)
        assert sorted(self.swept()) == ["busy", "idle"]

    def test_one_sweep_per_host_until_it_is_collected(self):
        self.host("far")
        self.d.inv.build["mirror_hosts"] = ["far"]
        self.hold("far")
        self.tick()
        wait_for(lambda: self.calls(), "the first sweep to start")
        self.tick()                                   # a due tick while the first still runs
        self.tick()
        assert self.swept() == ["far"]
        self.release("far")
        self.finish("far", 1)
        self.tick()                                   # the finished sweep no longer blocks the next
        self.finish("far", 2)
        assert self.swept() == ["far", "far"]

    def test_no_new_launch_between_janitor_ticks(self):
        self.host("far")
        self.d.inv.build["mirror_hosts"] = ["far"]
        self.tick()
        self.finish("far", 1)
        self.hold("far")                              # a launch now would still be running below
        self.now += 100                               # collected, but the next tick is not due
        self.d.janitor()
        assert not self.d.mirror_sweep_running("far")
        self.now += 501                               # 601 s after the first tick: due again
        self.d.janitor()
        assert self.d.mirror_sweep_running("far")

    # ---------------------------------------------------------------- placement
    def test_quiet_tasks_wait_for_a_running_sweep_ordinary_tasks_do_not(self):
        far, near = self.host("far"), self.host("near")
        self.d.inv.build["mirror_hosts"] = ["far"]
        timing = Task(name="bench", argv=["true"], meta=dict(timing=True))
        hard = Task(name="strict", argv=["true"], meta=dict(threads_hard=True))
        plain = Task(name="sim", argv=["true"])
        self.hold("far")
        self.tick()
        wait_for(lambda: self.calls(), "the sweep to start")
        assert self.d.disk_refusal(timing, far)
        assert self.d.disk_refusal(hard, far)
        assert self.d.disk_refusal(plain, far) is None
        assert self.d.disk_refusal(timing, near) is None          # no sweep there
        self.release("far")
        self.finish("far", 1)
        assert self.d.disk_refusal(timing, far) is None           # the sweep is over

    def test_ordinary_task_still_gets_the_existing_disk_check_during_a_sweep(self):
        far = self.host("far")
        far.disk_free_gb, far.min_free_gb = 2.0, 5.0
        self.d.inv.build["mirror_hosts"] = ["far"]
        self.hold("far")
        self.tick()
        wait_for(lambda: self.calls(), "the sweep to start")
        reason = self.d.disk_refusal(Task(name="sim", argv=["true"]), far)
        assert reason and "min_free_gb" in reason

    # ---------------------------------------------------------------- collection
    def test_last_summary_with_removals_emits_one_event(self):
        self.host("far")
        self.d.inv.build["mirror_hosts"] = ["far"]
        self.output("far", "sweep: far: removed 1, 30 dead left, 0 in use\n"
                           "removing /build/cubarium-worktrees/x\n"
                           "sweep: far: removed 12, 3 dead left, 2 in use\n"
                           "done\n")
        self.tick()
        self.finish("far", 1)
        [event] = self.events()
        assert (event["host"], event["removed"], event["left"], event["in_use"]) == ("far", 12, 3, 2)

    def test_nothing_removed_emits_no_event_and_frees_the_host(self):
        self.host("far")
        self.d.inv.build["mirror_hosts"] = ["far"]
        self.output("far", "sweep: far: removed 0, 5 dead left, 5 in use\n")
        self.tick()
        self.finish("far", 1)
        assert self.events() == []
        self.tick()
        self.finish("far", 2)

    def test_sweep_without_summary_is_logged_without_event(self):
        self.host("far")
        self.d.inv.build["mirror_hosts"] = ["far"]
        self.output("far", "ssh: connect to host far: No route to host\n", rc=255)
        self.tick()
        before = len(self.logs)
        self.finish("far", 1)
        assert self.events() == []
        assert any("far" in line for line in self.logs[before:]), self.logs[before:]

    def test_overdue_sweep_is_killed_with_its_process_group_then_relaunched(self):
        self.host("far")
        self.d.inv.build.update(mirror_hosts=["far"], mirror_sweep_timeout_s=50)
        (self.dir / "child-far").touch()
        self.hold("far")
        self.tick()
        wait_for(lambda: (self.dir / "childpid-far").exists() and (self.dir / "childpid-far").read_text().strip(),
                 "the sweep's child to start")
        [(_argv, pid, _sid, _nice)] = self.calls()
        child = int((self.dir / "childpid-far").read_text())
        self.now += 40                                 # under the 50 s limit: left alone
        self.d.janitor()
        assert self.d.mirror_sweep_running("far")
        self.now += 20                                 # 60 s after launch: over the limit
        self.d.janitor()
        assert not self.d.mirror_sweep_running("far")
        assert not Path(f"/proc/{pid}").exists(), "the overdue sweep was not killed and reaped"
        wait_for(lambda: gone(child), "the sweep's child (same process group) to die", limit=5)
        assert self.events() == []
        self.tick()                                    # the killed sweep no longer counts as running
        wait_for(lambda: len(self.calls()) == 2, "the next tick's sweep to start")


def gone(pid):
    try:
        state = Path(f"/proc/{pid}/stat").read_text().rsplit(")", 1)[1].split()[0]
    except (FileNotFoundError, IndexError):
        return True
    return state in ("Z", "X")
