"""LABD-MAC (2026-12-05): the MacBook (`space-puter`, os = "darwin") as a labd host.

Wrysk: "we should probably add space-puter.local to the cluster as well so we have a reference on
mac", then "aparently the cpu is fast and its very power efficient so i think its not wrong to put cpu
jobs there". So: ordinary CPU jobs may land there unnamed, timing / same-host jobs only by name, a
labd-built (Linux) binary never; tasks run under the darwin launcher and `caffeinate -i`; the probe
reads macOS tools; Linux hosts keep their scripts byte for byte (labkit/hostos.py).
"""

import contextlib
import io
import json
import os
from pathlib import Path
import shlex
import stat
import subprocess
import sys
import tempfile
import types
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import test_lab
from labkit import hostos, toolchain
from labkit.core import Task
from labkit.daemon import Daemon, parse_probe
from labkit.hosts import Host, Inventory, Usage, allowed, could_ever_fit, fits, launch_argv, timing_host_ok
from labkit.launch import DarwinLauncher, SetsidLauncher

SIM_BENCH = Path(__file__).resolve().parents[2] / "sim-bench"
HOSTS_TOML = Path(__file__).resolve().parents[3] / "config/lab/hosts.toml"

# What the Mac's tools print (space-puter, 2026-12-05; vm_stat cut to the lines the probe reads).
MAC_TOOLS = {
    "sysctl": {"-n hw.logicalcpu": "8", "-n vm.loadavg": "{ 11.46 13.81 13.28 }",
               "-n kern.bootsessionuuid": "EAE48CD7-5FA8-4B5B-ACAB-276273CAF89D"},
    "vm_stat": ("Mach Virtual Memory Statistics: (page size of 16384 bytes)\n"
                "Pages free:                                5364.\n"
                "Pages active:                            383235.\n"
                "Pages inactive:                          345220.\n"
                "Pages speculative:                        38409.\n"
                "Pages wired down:                        140343.\n"),
    "top": ("Processes: 612 total\nCPU usage: 43.47% user, 19.13% sys, 37.39% idle \n"
            "Processes: 612 total\nCPU usage: 38.27% user, 12.23% sys, 49.49% idle \n"),
}


class Recorder:
    """A transport that records scripts and answers each with `stdout`."""
    remote = True

    def __init__(self, stdout=""):
        self.scripts, self.stdout = [], stdout

    def run(self, script, timeout=60):
        self.scripts.append(script)
        return types.SimpleNamespace(returncode=0, stdout=self.stdout, stderr="")


def mac(**extra):
    fields = dict(name="mac", kind="ssh", os="darwin", launcher="darwin", caffeinate=True, auto_place=True,
                  timing_named_only=True, arch="aarch64", cpus=8, groups=[list(range(8))], mem_gb=16,
                  max_mem_gb=10, max_cpu_fraction=1.0, reserve_cpus=0, root="/Users/u/lab")
    fields.update(extra)
    return Host(**fields)


def linux(**extra):
    fields = dict(name="box", kind="ssh", arch="x86_64", cpus=8, groups=[list(range(8))], max_mem_gb=32,
                  max_cpu_fraction=1.0, reserve_cpus=0, launcher="setsid", root="/home/u/lab")
    fields.update(extra)
    return Host(**fields)


class ProbeTests(unittest.TestCase):
    def fake_mac_path(self):
        """A bin dir whose sysctl, vm_stat and top print MAC_TOOLS, so the Darwin probe script runs here."""
        bin_dir = Path(tempfile.mkdtemp(prefix=".mac-bin-", dir=test_lab.REPO))
        self.addCleanup(subprocess.run, ["rm", "-rf", str(bin_dir)])
        for name, answer in MAC_TOOLS.items():
            if isinstance(answer, dict):
                body = "case \"$*\" in\n" + "".join(f"  {shlex.quote(k)}) echo {shlex.quote(v)};;\n"
                                                    for k, v in answer.items()) + "  *) exit 1;;\nesac\n"
            else:
                body = f"cat <<'EOF'\n{answer}EOF\n"
            path = bin_dir / name
            path.write_text("#!/bin/sh\n" + body)
            path.chmod(path.stat().st_mode | stat.S_IEXEC)
        return f"{bin_dir}:{os.environ['PATH']}"

    def test_the_darwin_probe_reads_threads_memory_load_busy_and_one_group(self):
        root = tempfile.mkdtemp(prefix=".mac-root-", dir=test_lab.REPO)
        self.addCleanup(subprocess.run, ["rm", "-rf", root])
        # labd's toolchain lines run in the same script: their loop must not clobber the probe's own
        # variables (a first version printed "l3 0--1" when they reused `n`).
        script = hostos.probe_script(mac(root=root), 1, toolchain.probe_lines(root))
        self.assertNotIn("/proc", script)
        self.assertNotIn("/sys/", script)
        done = subprocess.run(["bash", "-s"], input=script, capture_output=True, text=True, timeout=30,
                              env=dict(os.environ, PATH=self.fake_mac_path()))
        self.assertEqual(done.returncode, 0, done.stderr)
        info = parse_probe(done.stdout)
        self.assertEqual(info["nproc"], 8)
        self.assertEqual(info["groups"], [list(range(8))])
        self.assertAlmostEqual(info["load"], 11.46)
        # (5364 + 345220 + 38409) pages of 16 KiB, in KiB like Linux's MemAvailable
        self.assertEqual(info["mem"], (5364 + 345220 + 38409) * 16)
        # the second top sample: 49.49 % idle of 8 cores
        self.assertAlmostEqual(info["busy"], (100 - 49.49) * 8 / 100, places=2)

    def test_daemon_probe_sends_the_darwin_script_to_a_darwin_host(self):
        sent = Recorder("home /Users/u\nnproc 8\nl3 0-7\n")
        probe = types.SimpleNamespace(transports={"mac": sent}, PROBE_CPU_S=3)
        info = Daemon.probe(probe, mac())
        self.assertEqual(info["groups"], [list(range(8))])
        self.assertIn("sysctl -n hw.logicalcpu", sent.scripts[0])
        self.assertIn("top -l 2 -n 0 -s 3", sent.scripts[0])

    def test_a_linux_probe_is_byte_for_byte_what_it_was(self):
        from labkit.daemon import disk_probe_line
        sent = Recorder("")
        probe = types.SimpleNamespace(transports={"box": sent}, PROBE_CPU_S=3)
        Daemon.probe(probe, linux())
        busy = "awk '/^cpu /{print $2+$3+$4+$7+$8+$9}' /proc/stat"
        before = ('echo "home $HOME"; echo "nproc $(nproc)"; '
                  'echo "load $(cut -d" " -f1 /proc/loadavg)"; '
                  'echo "mem $(awk \'/MemAvailable/ {print $2}\' /proc/meminfo)"; '
                  f'a=$({busy}); sleep 3; b=$({busy}); '
                  'echo "busy $((b - a)) $(getconf CLK_TCK) 3"; '
                  + toolchain.probe_lines("/home/u/lab") + disk_probe_line("/home/u/lab") +   # LAB-PRUNE: free disk
                  'for f in /sys/devices/system/cpu/cpu*/cache/index3/shared_cpu_list; do echo "l3 $(cat $f)"; done | sort -u\n')
        self.assertEqual(sent.scripts[0], before)


class PlacementTests(unittest.TestCase):
    def test_an_unnamed_cpu_task_may_land_on_the_mac(self):
        task = Task(name="t", argv=["python3", "x.py"], threads=4, mem_gb=4)
        self.assertTrue(allowed(task, mac()))
        self.assertEqual(fits(task, replace_up(mac()), Usage()), -1)

    def test_auto_place_off_takes_only_specs_that_name_the_host(self):
        host = mac(auto_place=False)
        self.assertFalse(allowed(Task(name="t", argv=["true"]), host))
        self.assertFalse(allowed(Task(name="t", argv=["true"], hosts=["ssh"]), host))   # a kind is no name
        self.assertTrue(allowed(Task(name="t", argv=["true"], hosts=["mac"]), host))

    def test_memory_above_the_laptop_cap_never_fits(self):
        self.assertFalse(could_ever_fit(Task(name="t", argv=["true"], mem_gb=12), mac()))
        self.assertTrue(could_ever_fit(Task(name="t", argv=["true"], mem_gb=10, threads=8), mac()))

    def test_a_labd_built_binary_never_runs_on_the_mac(self):
        # binary:<commit>:<arch>:<name> inputs are Linux builds, even an aarch64 one from EC2.
        task = Task(name="t", argv=["{input:binary:abc:aarch64:voxel_census}"],
                    inputs=["binary:abc:aarch64:voxel_census"], hosts=["mac"])
        self.assertFalse(allowed(task, mac()))
        self.assertTrue(allowed(task, linux(arch="aarch64", name="mac")))

    def test_timing_jobs_land_on_the_reference_host_only_by_name(self):
        unnamed = Task(name="t", argv=["true"])
        named = Task(name="t", argv=["true"], hosts=["mac", "box"])
        self.assertFalse(timing_host_ok(unnamed, mac()))
        self.assertTrue(timing_host_ok(named, mac()))
        self.assertTrue(timing_host_ok(unnamed, linux()))

    def test_gpu_tasks_never_fit_a_host_without_lanes(self):
        self.assertFalse(could_ever_fit(Task(name="t", argv=["true"], gpu="3080ti", vram_gb=2, gpu_share=True),
                                        mac(gpu_lanes=[])))

    def test_cargo_on_the_mac_runs_under_the_sdk_prelude_and_linux_is_unchanged(self):
        task = Task(name="t", argv=["cargo", "build"], needs=["rust"])
        on_mac = launch_argv(task, mac(), task.argv)
        self.assertTrue(on_mac[2].startswith(hostos.DARWIN_CARGO))
        self.assertIn("RUSTUP_TOOLCHAIN=", on_mac[2])
        on_linux = launch_argv(task, linux(), task.argv)
        version = toolchain.local_toolchain()
        self.assertEqual(on_linux, ["bash", "-c", toolchain.env_script(version, toolchain.root_expr("/home/u/lab")),
                                    "labd-cargo", "cargo", "build"])

    def test_inventory_refuses_half_configured_darwin_hosts(self):
        base = dict(kind="ssh", os="darwin", launcher="darwin", cpus=8)
        Inventory(dict(hosts=dict(m=base)))
        for bad in (dict(base, launcher="setsid"), dict(base, os="windows"),
                    dict(kind="ssh", launcher="darwin", cpus=8), dict(kind="ssh", caffeinate=True, cpus=8)):
            with self.assertRaises(ValueError, msg=bad):
                Inventory(dict(hosts=dict(m=bad)))

    def test_hosts_toml_space_puter(self):
        host = Inventory.load(HOSTS_TOML).hosts["space-puter"]
        self.assertEqual((host.os, host.launcher, host.caffeinate, host.auto_place, host.timing_named_only),
                         ("darwin", "darwin", True, True, True))
        self.assertEqual((host.cpus, host.usable, host.gpu_names, host.idle_overcommit), (8, 8, [], False))
        self.assertLess(host.max_mem_gb, host.mem_gb)


def replace_up(host):
    host.up = True
    return host


class LauncherTests(unittest.TestCase):
    def test_the_darwin_start_detaches_under_caffeinate_without_setsid(self):
        sent = Recorder()
        DarwinLauncher(sent, "/opt/homebrew/bin/python3", caffeinate=True).start(
            "lab-j-t", "/r/jobs/j/.lab/t/launch.json", "/r/jobs/j/.lab/t", "/r/out", taskwrap="/r/tools/taskwrap.py")
        script = sent.scripts[0]
        self.assertNotIn("setsid -f", script)
        self.assertIn("os.setsid()", script)
        self.assertIn("caffeinate -i /opt/homebrew/bin/python3 /r/tools/taskwrap.py /r/jobs/j/.lab/t/launch.json", script)
        sent = Recorder()
        DarwinLauncher(sent, "python3").start("u", "/l/launch.json", "/l", "/o", taskwrap="/t.py")
        self.assertNotIn("caffeinate", sent.scripts[0])

    def test_darwin_poll_stop_and_freeze_read_ps_and_sysctl_never_proc(self):
        sent = Recorder()
        launcher = DarwinLauncher(sent)
        launcher.poll([("u", "/l")])
        launcher.stop("u", "/l")
        launcher.freeze([("u", "/l")])
        text = "\n".join(sent.scripts)
        self.assertNotIn("/proc", text)
        self.assertNotIn("pkill", text)          # macOS pkill has no -s
        self.assertIn("kern.bootsessionuuid", text)
        self.assertIn('kill -STOP -- -"$c"', text)

    def test_a_linux_ssh_launch_is_byte_for_byte_what_it_was(self):
        sent = Recorder()
        SetsidLauncher(sent, "/usr/bin/python3").start(
            "lab-j-t", "/r/jobs/j/.lab/t/launch.json", "/r/jobs/j/.lab/t", "/r/jobs/j/out", taskwrap="/r/tools/taskwrap.py")
        self.assertEqual(sent.scripts[0],
                         "mkdir -p /r/jobs/j/.lab/t && cd /r/jobs/j/out && setsid -f /usr/bin/python3 "
                         "/r/tools/taskwrap.py /r/jobs/j/.lab/t/launch.json </dev/null >>/r/jobs/j/.lab/t/wrap.log 2>&1\n")


class ToRecording(SetsidLauncher):
    """Stands in for the Mac's launcher in a scheduler run here: records starts, runs them locally."""
    name = "darwin"
    started = []

    def start(self, unit, *args, **kwargs):
        ToRecording.started.append(unit)
        return super().start(unit, *args, **kwargs)


class SchedulerTests(test_lab.LabCase):
    def setUp(self):
        super().setUp()
        self.data = self.inventory()
        self.data["hosts"]["fake"].update(max_mem_gb=1)    # the local host cannot take these jobs
        self.data["hosts"]["mac"] = dict(kind="ssh", os="darwin", launcher="darwin", caffeinate=True,
                                         auto_place=True, timing_named_only=True, address="local",
                                         arch="aarch64", cpus=2, groups=[[0, 1]], max_cpu_fraction=1.0,
                                         reserve_cpus=0, max_mem_gb=4, mem_gb=8, root=str(self.root / "mac"),
                                         python=sys.executable, idle=True, external_load=False)
        ToRecording.started = []

    def run_jobs(self, *specs):
        daemon = self.daemon(self.data)
        launcher = daemon.launchers["mac"]
        self.assertIsInstance(launcher, DarwinLauncher)
        self.assertTrue(launcher.caffeinate)
        daemon.launchers["mac"] = ToRecording(launcher.transport, sys.executable)
        # The start-up probe ran the Darwin script on this Linux box; put the Mac's own answers back.
        host = daemon.host("mac")
        host.up, host.cpus, host.groups, host.external_threads = True, 2, [[0, 1]], 0
        probes = patch.object(daemon, "probe_hosts")   # keep those answers for the whole test
        probes.start()
        self.addCleanup(probes.stop)
        return daemon, [self.submit(spec) for spec in specs]

    def test_named_and_unnamed_cpu_jobs_land_on_the_mac_but_an_unnamed_timing_job_waits(self):
        daemon, jobs = self.run_jobs(dict(kind="command", argv=["true"], mem_gb=2),
                                     dict(kind="command", argv=["true"], mem_gb=2, hosts=["mac"], same_host=True),
                                     dict(kind="command", argv=["true"], mem_gb=2, same_host=True))
        unnamed, named, timing = jobs
        for job in (unnamed, named):
            state, reason = self.finished(daemon, job, timeout=30)
            self.assertEqual(state, "done", reason)
            self.assertEqual(daemon.job(job).tasks["run"].host, "mac")
        self.assertEqual(len(ToRecording.started), 2)
        row = daemon.store.one("SELECT state, host FROM tasks WHERE job=?", timing)
        self.assertEqual((row["state"], row["host"]), ("pending", None))


class SimBenchTests(unittest.TestCase):
    def setUp(self):
        sys.path.insert(0, str(SIM_BENCH))
        self.addCleanup(sys.path.remove, str(SIM_BENCH))

    def test_gpu_water_on_the_mac_is_refused(self):
        import submit
        import tomllib
        hosts = {"hosts": dict(tomllib.loads(HOSTS_TOML.read_text())["hosts"])}
        err = io.StringIO()
        argv = ["submit.py", "--base", "HEAD", "--tip", "HEAD", "--water", "gpu", "--host", "space-puter", "--no-submit"]
        with patch.object(sys, "argv", argv), patch("tomllib.loads", return_value=hosts), \
                contextlib.redirect_stderr(err), self.assertRaises(SystemExit) as stop:
            submit.main()
        self.assertEqual(stop.exception.code, 2)
        self.assertIn("macOS host", err.getvalue())
        self.assertIn("Metal", err.getvalue())

    def test_an_unpinned_arm_runs_without_run_study(self):
        from run import arm_command
        arm = dict(name="dry_base1", rain="dry")
        pinned = arm_command("/b/run-study.py", "/w/probe", "/i/save", arm, dict(threads=8))
        free = arm_command("/b/run-study.py", "/w/probe", "/i/save", arm, dict(threads=8), pin=False)
        self.assertEqual(pinned[:5], ["python3", "/b/run-study.py", "--slot", "0", "--"])
        self.assertEqual(free, pinned[5:])

    def test_run_study_runs_unpinned_where_there_is_no_affinity(self):
        run_study = SIM_BENCH.parent / "run-study.py"
        code = ("import os, runpy, sys\ndel os.sched_setaffinity\n"
                f"sys.argv = ['run-study.py', '--slot', '3', '--', 'echo', 'ran']\nrunpy.run_path({str(run_study)!r}, run_name='__main__')")
        done = subprocess.run([sys.executable, "-c", code], capture_output=True, text=True, timeout=30)
        self.assertEqual((done.returncode, done.stdout), (0, "ran\n"), done.stderr)
        self.assertIn("no CPU pinning (macOS)", done.stderr)

    def test_the_table_header_says_no_cpu_pinning(self):
        out = Path(tempfile.mkdtemp(prefix=".mac-bench-", dir=test_lab.REPO))
        self.addCleanup(subprocess.run, ["rm", "-rf", str(out)])
        (out / "arms").mkdir()
        end = dict(kind="summary", tick=10, measured_ticks=4, ms_per_tick=1.0, ticks_per_s=1000.0,
                   backend="Cpu", threads=8, device=None, gpu=dict(cpu_ticks=4, gpu_ticks=0),
                   tick_ms=dict(mean=1, p50=1, p95=1, p99=1, max=1),
                   phase_order=[], phases_ms_per_tick={}, overrides=[])
        (out / "arms" / "dry_base1.jsonl").write_text(json.dumps(dict(kind="start", tick=10, sim_threads=8)) + "\n"
                                                    + json.dumps(end) + "\n")
        (out / "manifest.json").write_text(json.dumps(dict(
            label="x", arms=[dict(name="dry_base1", commit="a" * 40, rain="dry", role="base")], water="cpu",
            pin=False, probe=dict(threads=8, warm_ticks=1, ticks=4, window=4), save_label="s", overlay={})))
        (out / "host.json").write_text(json.dumps(dict(host="space-puter", cpu="Apple M3", nproc=8,
                                                       groups="none: no CPU pinning (macOS)")))
        done = subprocess.run([sys.executable, str(SIM_BENCH / "reduce.py"), str(out)], capture_output=True, text=True,
                              timeout=60)
        self.assertEqual(done.returncode, 0, done.stderr)
        table = (out / "table.txt").read_text()
        self.assertIn("no CPU pinning (macOS)", table.split("\n\n")[0])


if __name__ == "__main__":
    unittest.main()
