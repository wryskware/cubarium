"""LAB-PORTABLE (2026-12-07). Wrysk: "STOP CONFINING JOBS TO A SINGLE MACHINE" and "we really need to
prioritize eidolon for any compute that doesnt require gpu so that the desktop gpus stay available with
cpu cores". Expectations from those words and the brief, not from the code's output:

- CPU-only work that may run anywhere goes to the card-less host (eidolon) first and to the desktop
  last; a quick CPU command too; a host running a timing is the last choice for such filler; a task with
  local inputs still goes home first;
- `lab submit` says when a job can run on one host only and why, and refuses it (the default since LAB-GATE);
- a tree job whose script runs Godot needs a host with Godot; every host's probe reports it;
- a tree job's scripts find their listed `files` as $LAB_FILES/NAME on the desktop as well as elsewhere.
"""

import contextlib
from dataclasses import replace
import io
import json
import os
from pathlib import Path
import unittest

import test_fair
import test_tree_jobs
from labkit import cli, hosts as hostmod, toolchain
from labkit.core import Task
from labkit.daemon import Daemon, parse_probe
from labkit.hosts import Host, Usage, cpu_host_order
from labkit.spread import confinement
from labkit.transfer import Recorder


def host(name, kind="ssh", lanes=(), cpus=24, mem=58):
    return Host(name=name, kind=kind, arch="x86_64", cpus=cpus, groups=[list(range(cpus))],
                max_cpu_fraction=1.0, reserve_cpus=0, max_mem_gb=mem, gpu_lanes=list(lanes))


DESKTOP = host("desktop", "local", ("5090", "5080"), 28, 64)
EIDOLON = host("eidolon", "ssh", ("5600xt",), 24, 58)
VESPER = host("vesper", "ssh", ("3080ti",), 20, 24)
WARDIAN = host("wardian", "ssh", ("3070",), 12, 14)
ALL = [DESKTOP, EIDOLON, VESPER, WARDIAN]


class HostOrderTests(unittest.TestCase):
    def order(self, task, free=None, usage=None):
        usage = usage or {h.name: Usage() for h in ALL}
        free = free or {"desktop": 28, "eidolon": 4, "vesper": 20, "wardian": 12}
        return [h.name for h in cpu_host_order(task, ALL, lambda h: free[h.name], usage)]

    def test_cpu_work_tries_eidolon_first_and_the_desktop_last_even_when_the_desktop_is_emptier(self):
        order = self.order(Task(name="suite", argv=["cargo", "check"], threads=8))
        self.assertEqual(order[0], "eidolon")
        self.assertEqual(order[-1], "desktop")

    def test_a_quick_cpu_command_that_may_run_anywhere_follows_the_same_order(self):
        self.assertEqual(self.order(Task(name="q", argv=["true"], quick=True))[0], "eidolon")

    def test_local_inputs_still_go_home_first(self):
        task = Task(name="slot", argv=["cargo", "test"], quick=True, meta=dict(local_inputs=True))
        self.assertEqual(self.order(task)[0], "desktop")

    def test_a_gpu_task_keeps_the_most_free_threads_order(self):
        self.assertEqual(self.order(Task(name="g", argv=["true"], gpu=True))[0], "desktop")

    def test_a_host_running_a_timing_is_the_last_choice_for_cpu_filler(self):
        usage = {h.name: Usage() for h in ALL}
        usage["eidolon"].add(Task(name="bench-timing", argv=["true"], threads=12, meta=dict(timing_for="bench")), -1)
        self.assertEqual(self.order(Task(name="ws", argv=["cargo", "check"]), usage=usage)[-1], "eidolon")

    def test_eidolon_takes_the_cpu_job_in_a_real_schedule_pass(self):
        case = test_fair.FairTests("test_build_priority_wins_when_room_frees")
        case.setUp()
        try:
            desktop = case.d.inv.hosts["desktop"]
            case.d.inv.hosts["eidolon"] = replace(desktop, name="eidolon", kind="ssh", gpu_lanes=["5600xt"])
            case.d.inv.hosts["desktop"] = replace(desktop, gpu_lanes=["5090", "5080"])
            case.task("cpu", "run", threads=2)
            case.d.schedule()
            self.assertEqual(case.launched, [("cpu", "run", "eidolon")])
        finally:
            case.doCleanups()


class ConfinementTests(unittest.TestCase):
    def notes(self, **fields):
        return confinement({}, [Task(name="run", argv=["true"], **fields)], ALL)

    def test_a_local_only_job_is_named_with_its_cause(self):
        notes = self.notes(local_only=True, threads=4, mem_gb=4)
        self.assertEqual(len(notes), 1)
        self.assertIn("only on desktop", notes[0])
        self.assertIn("local_only", notes[0])

    def test_a_card_named_by_its_lane_is_named(self):
        notes = self.notes(gpu="5090", gpu_share=True, vram_gb=4, gpu_fallback=False)
        self.assertIn("names the 5090 card", notes[0])

    def test_a_memory_ask_only_the_desktop_holds_is_named(self):
        notes = self.notes(threads=4, mem_gb=60)
        self.assertIn("mem_gb 60 > its 58", notes[0])

    def test_any_card_with_a_measured_ask_spreads(self):
        self.assertEqual(self.notes(gpu=True, gpu_share=True, vram_gb=4, threads=8, mem_gb=10), [])

    def test_cpu_work_spreads(self):
        self.assertEqual(self.notes(threads=8, mem_gb=12), [])

    def test_timing_tasks_are_not_judged(self):
        task = Task(name="t", argv=["true"], gpu="5090", meta=dict(timing_for="run"))
        self.assertEqual(confinement({}, [task], ALL), [])


class GodotToolTests(unittest.TestCase):
    def test_the_probe_reports_godot_when_it_is_on_path(self):
        self.assertIn("godot", toolchain.probe_tools(parse_probe("godot /usr/bin/godot\nnextest 0.9.1\n")))
        self.assertNotIn("godot", toolchain.probe_tools(parse_probe("nextest 0.9.1\n")))

    def test_the_probe_line_exits_zero_without_godot(self):
        import subprocess
        line = toolchain.probe_lines("/nonexistent")
        done = subprocess.run(["/bin/bash", "-c", "PATH=/nonexistent; " + line], env=dict(PATH="/nonexistent"), capture_output=True,
                              text=True)
        self.assertEqual(done.returncode, 0)
        self.assertNotIn("godot", done.stdout)

    def test_a_local_host_reports_its_godot_beside_configured_tools(self):
        hostmod.local_tools.cache_clear()
        old = hostmod.shutil.which
        try:
            hostmod.shutil.which = lambda name: "/usr/bin/godot" if name == "godot" else None
            self.assertIn("godot", hostmod.host_tools(replace(DESKTOP, tools=["nextest"])))
            self.assertNotIn("godot", hostmod.host_tools(replace(VESPER, tools=[])))
        finally:
            hostmod.shutil.which = old
            hostmod.local_tools.cache_clear()


class TreeJobGodotAndFilesTests(test_tree_jobs.TreeJobCase):
    def test_a_script_running_godot_needs_godot_and_lab_files_is_set(self):
        self.capture.write_text(self.capture.read_text() + 'timeout 60 "$godot_bin" --headless --path game\n')
        run = self.submit("gd")["run"]
        self.assertIn("godot", run["needs"])
        self.assertEqual(run["env"]["LAB_FILES"], "{job}/inputs/files")

    def test_a_script_without_godot_has_no_godot_need(self):
        run = self.submit("plain")["run"]
        self.assertNotIn("godot", run.get("needs") or [])

    def test_on_the_desktop_lab_files_holds_each_listed_file_by_name(self):
        self.submit("local")
        job = self.d.job("local")
        view = job.tasks["run"]
        task = Task.from_dict(json.loads(self.row("local", "run")["spec"]))
        if not hasattr(self.d.launchers["desktop"], "python"):
            self.d.launchers["desktop"].python = "python3"   # the harness's fake launcher
        spec, _, _ = Daemon.prepare(self.d, job, view, task, self.d.host("desktop"), -1, Recorder())
        place = Path(spec["env"]["LAB_FILES"]) / self.save.name
        self.assertTrue(place.is_symlink())
        self.assertEqual((place / "meta.json").read_text(), "{}")


class SubmitGuardTests(unittest.TestCase):
    def setUp(self):
        self.case = test_fair.FairTests("test_build_priority_wins_when_room_frees")
        self.case.setUp()
        desktop = self.case.d.inv.hosts["desktop"]
        self.case.d.inv.hosts["far"] = replace(desktop, name="far", kind="ssh", gpu_lanes=[])
        self.addCleanup(self.case.doCleanups)

    def submit(self, **spec):
        path = Path(self.case.temp.name) / "spec.json"
        path.write_text(json.dumps(dict(kind="command", argv=["true"], threads=1, mem_gb=1, **spec)))
        err = io.StringIO()
        with contextlib.redirect_stderr(err), contextlib.redirect_stdout(io.StringIO()):
            try:
                cli.submit_spec(dict(json.loads(path.read_text()), _cwd=str(self.case.temp.name)), self.case.paths)
                return "ok", err.getvalue()
            except cli.SpecError as e:
                return "refused", str(e)

    def test_refuse_names_the_cause_and_is_the_default(self):
        # LAB-GATE (2026-12-07): refusing is the default; confine = "allow" with a why accepts and notes it.
        from unittest.mock import patch
        with patch("labkit.cli.Inventory.load", return_value=self.case.d.inv), \
                patch("labkit.cli.apply_spec", return_value=None):
            outcome, text = self.submit(local_only=True, confine="refuse")
            self.assertEqual(outcome, "refused")
            self.assertIn("local_only", text)
            outcome, text = self.submit(local_only=True)
            self.assertEqual(outcome, "refused")
            self.assertIn("only on desktop", text)
            outcome, text = self.submit(local_only=True, confine="allow", why="the owner's live world")
            self.assertEqual(outcome, "ok")
            self.assertIn("only on desktop", text)
            outcome, text = self.submit(confine="refuse")
            self.assertEqual((outcome, text), ("ok", ""))


if __name__ == "__main__":
    unittest.main()
