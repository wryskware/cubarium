"""LAB-GATE (2026-12-07): labd refuses jobs only one host can run, says where and when a job starts, and
`lab wait` / `lab status` can be trusted. Expectations from the brief (/build/scratch/labd-audit/brief-gate.md)
and the audits' incidents, not from the code's output:

- a non-timing job only one host can run (local_only, a literal cwd, hosts, a named card, a memory ask
  above every host but one) is refused at submit with the reason and the fix; confine = "allow" with a
  `why` accepts it, without `why` it is refused; timing jobs may name a host or card; quick jobs pass;
- judged against the host table as labd last saw it: a tool a probed host lacks warns, never refuses;
- an l3 task wider than its hosts' groups leave for outside load is refused with the size that works
  (14 threads on the desktop's 14-thread groups never started, 2026-12-02); a quick task past the quick
  lane's time cap or wider than its pool is refused;
- `lab submit` prints the job id alone on the first line, then where and when each task group starts;
  `--dry-run` prints the same and submits nothing;
- `lab wait --job` fails at once on an unknown id, takes a unique prefix, returns on a `stuck` event with
  its own exit code unless --ignore-stuck; `--any-new --no-quick` skips quick jobs;
- `lab status` prints full ids, the waited time and never a blank reason for a pending task, and `--json`
  carries each job's tasks.
"""

import contextlib
import io
import json
from pathlib import Path
import re
import tempfile
import time
import unittest

from labkit import cli
from labkit.core import Task
from labkit.store import Paths, Store

HOSTS = """
[lab]
quick_timeout_min = 15

[hosts.desktop]
kind = "local"
cpus = 32
groups = [16, 16]
max_cpu_fraction = 0.875
reserve_cpus = 4
max_mem_gb = 64
quick_overcommit_threads = 8
gpu_lanes = ["5090", "5080"]
external_load = true
tools = ["nextest"]

[hosts.far]
kind = "ssh"
address = "far.invalid"
root = "/nonexistent/lab"
cpus = 24
groups = [12, 12]
max_cpu_fraction = 1.0
reserve_cpus = 0
max_mem_gb = 58
gpu_lanes = ["3080ti"]
external_load = true
"""


class GateCase(unittest.TestCase):
    hosts_text = HOSTS

    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(prefix=".gate-test-", dir=Path(__file__).resolve().parents[3])
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)
        self.paths = Paths(self.root / "state", self.root / "cache", self.root / "runs", self.root / "hosts.toml")
        self.paths.hosts.write_text(self.hosts_text)
        self.store = Store(self.paths)
        self.addCleanup(self.store.db.close)
        # The desktop's outside load is this machine's loadavg: hold it at zero (a busy test run is not it).
        from unittest.mock import patch
        load = patch("labkit.cli.os.getloadavg", return_value=(0.0, 0.0, 0.0))
        load.start()
        self.addCleanup(load.stop)

    def args(self, *argv):
        return ["--state", str(self.paths.state), "--cache", str(self.paths.cache), "--runs", str(self.paths.runs),
                "--hosts", str(self.paths.hosts), *argv]

    def lab(self, *argv):
        out, err = io.StringIO(), io.StringIO()
        with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
            code = cli.main(self.args(*argv))
        return code, out.getvalue(), err.getvalue()

    def submit(self, dry=False, **spec):
        path = self.root / "spec.json"
        path.write_text(json.dumps(dict(dict(kind="command", argv=["true"], threads=1, mem_gb=1), **spec)))
        return self.lab("submit", *(["--dry-run"] if dry else []), str(path))

    def spooled(self):
        incoming = self.paths.state / "incoming"
        return sorted(p.stem for p in incoming.glob("*.json")) if incoming.exists() else []

    def probe(self, name, **info):
        self.store.kv_set(f"host:{name}", dict(dict(up=True, checked=time.time()), **info))

    def job(self, job_id, state="running", spec=None):
        self.store.x("INSERT INTO jobs(id,kind,name,state,spec,out,priority,submitted) VALUES(?,?,?,?,?,?,?,?)",
                     job_id, "command", job_id, state, json.dumps(spec or {}), str(self.paths.runs / job_id), 0,
                     time.time())

    def task(self, job_id, name, state="pending", host=None, group=-1, started=None, reason=None, live=None, **kw):
        seq = len(self.store.q("SELECT name FROM tasks WHERE job=?", job_id))
        spec = Task(name=name, argv=["true"], **kw).to_dict()
        self.store.x("INSERT INTO tasks(job,name,seq,state,spec,host,grp,started,reason,live) VALUES(?,?,?,?,?,?,?,?,?,?)",
                     job_id, name, seq, state, json.dumps(spec), host, group, started, reason, json.dumps(live or {}))


class RefuseByDefaultTests(GateCase):
    def test_local_only_is_refused_with_the_cause_and_the_fix(self):
        code, out, err = self.submit(local_only=True)
        self.assertEqual(code, 1)
        self.assertIn("local_only", err)
        self.assertIn("files", err)          # the change that fixes it
        self.assertIn("why", err)            # and the explicit escape
        self.assertEqual(self.spooled(), [])

    def test_a_literal_cwd_is_refused(self):
        code, _, err = self.submit(cwd=str(self.root))
        self.assertEqual(code, 1)
        self.assertIn("local files", err)

    def test_a_hosts_pin_to_one_host_is_judged_and_refused(self):
        code, _, err = self.submit(hosts=["far"])
        self.assertEqual(code, 1)
        self.assertIn("hosts", err)

    def test_a_named_card_outside_a_timing_is_refused_with_any_card_as_the_fix(self):
        code, _, err = self.submit(gpu="5090", gpu_share=True, vram_gb=4, gpu_fallback=False)
        self.assertEqual(code, 1)
        self.assertIn("any card", err)

    def test_a_memory_ask_above_every_host_but_one_is_refused_with_the_size_that_reaches_another(self):
        code, _, err = self.submit(mem_gb=60)
        self.assertEqual(code, 1)
        self.assertIn("mem_gb to 58", err)

    def test_allow_with_why_is_accepted_and_noted(self):
        code, out, err = self.submit(local_only=True, confine="allow", why="reads the owner's live world")
        self.assertEqual(code, 0, err)
        self.assertEqual(len(self.spooled()), 1)
        self.assertIn("reads the owner's live world", err)

    def test_allow_without_why_is_refused(self):
        code, _, err = self.submit(local_only=True, confine="allow")
        self.assertEqual(code, 1)
        self.assertIn("why", err)
        code, _, err = self.submit(local_only=True, confine="allow", why="  ")
        self.assertEqual(code, 1)

    def test_a_portable_job_is_accepted_without_a_note(self):
        code, out, err = self.submit(threads=4, mem_gb=8)
        self.assertEqual(code, 0, err)
        self.assertEqual(err, "")

    def test_a_timing_job_may_name_its_card(self):
        code, _, err = self.submit(gpu="5090", vram_gb=4, timing=["true"], threads=4)
        self.assertEqual(code, 0, err)

    def test_a_quick_job_in_its_own_tree_is_accepted(self):
        code, _, err = self.submit(quick=True, cwd=str(self.root), local_only=True)
        self.assertEqual(code, 0, err)

    def test_one_owned_host_confines_nothing(self):
        self.paths.hosts.write_text(HOSTS.split("[hosts.far]")[0])
        code, _, err = self.submit(local_only=True)
        self.assertEqual(code, 0, err)


class HostTableTests(GateCase):
    def test_a_tool_a_probed_host_lacks_warns_and_does_not_refuse(self):
        self.probe("far", toolchains=[], nextest=False)
        code, out, err = self.submit(needs=["nextest"])
        self.assertEqual(code, 0, err)
        self.assertIn("warning", err)
        self.assertIn("far: no nextest", err)

    def test_a_host_never_probed_is_assumed_to_have_the_tools(self):
        code, _, err = self.submit(needs=["nextest"])
        self.assertEqual(code, 0, err)
        self.assertNotIn("warning", err)


class SizingTests(GateCase):
    def test_an_l3_ask_equal_to_the_only_hosts_group_cap_is_refused_with_the_size_that_works(self):
        # desktop: 28 usable of 32, so each 16-thread group holds 14; a timing on its 5090 can go nowhere else
        code, _, err = self.submit(gpu="5090", vram_gb=4, timing=["true"], threads=14, l3=True)
        self.assertEqual(code, 1)
        self.assertIn("threads = 12", err)

    def test_an_l3_ask_another_host_leaves_room_for_is_accepted(self):
        self.paths.hosts.write_text(HOSTS.replace("groups = [12, 12]", "groups = [24]"))
        code, _, err = self.submit(threads=14, l3=True)
        self.assertEqual(code, 0, err)

    def test_a_quick_task_longer_than_the_quick_lane_is_refused(self):
        code, _, err = self.submit(quick=True, est_h=2)
        self.assertEqual(code, 1)
        self.assertIn("drop quick", err)

    def test_a_quick_task_wider_than_the_quick_pool_is_refused(self):
        code, _, err = self.submit(quick=True, threads=24)
        self.assertEqual(code, 1)
        self.assertIn("quick pool", err)

    def test_a_small_quick_task_is_accepted(self):
        code, _, err = self.submit(quick=True, threads=4, est_h=0.1)
        self.assertEqual(code, 0, err)


class PlacementTests(GateCase):
    def test_the_id_is_the_first_line_alone_then_where_it_starts(self):
        self.probe("far")
        code, out, err = self.submit(threads=4)
        self.assertEqual(code, 0, err)
        lines = out.splitlines()
        self.assertEqual(lines[0], self.spooled()[0])
        self.assertRegex(lines[1], r"^run: starts now on far$")   # CPU work tries the card-less host first

    def test_a_down_host_is_skipped_and_named(self):
        self.probe("far", up=False)
        code, out, _ = self.submit(threads=4)
        self.assertIn("starts now on desktop", out)

    def test_a_full_host_names_the_job_ahead_and_its_end(self):
        self.probe("far", up=False)
        started = time.time() - 600
        self.job("1207-000000-big-aaaa")
        self.task("1207-000000-big-aaaa", "run", state="running", host="desktop", started=started, threads=28,
                  est_h=1.0)
        code, out, err = self.submit(threads=8)
        self.assertEqual(code, 0, err)
        expected = time.strftime("%H:%M", time.localtime(started + 3600))
        self.assertIn("behind 1207-000000-big-aaaa", out)
        self.assertIn(f"about {expected}", out)

    def test_no_estimate_says_start_time_unknown_and_why(self):
        self.probe("far", up=False)
        self.job("1207-000000-big-bbbb")
        self.task("1207-000000-big-bbbb", "run", state="running", host="desktop", started=time.time(), threads=28)
        _, out, _ = self.submit(threads=8)
        self.assertIn("start time unknown", out)
        self.assertIn("no estimate", out)

    def test_dry_run_prints_the_answer_and_submits_nothing(self):
        self.probe("far")
        code, out, err = self.submit(dry=True, threads=4)
        self.assertEqual(code, 0, err)
        self.assertIn("starts now on", out)
        self.assertEqual(self.spooled(), [])

    def test_dry_run_of_a_refused_spec_still_refuses(self):
        code, _, err = self.submit(dry=True, local_only=True)
        self.assertEqual(code, 1)
        self.assertIn("local_only", err)


class WaitTests(GateCase):
    def event(self, **record):
        record.setdefault("t", time.time())
        with self.paths.events.open("a") as stream:
            stream.write(json.dumps(record) + "\n")

    def test_an_unknown_job_fails_at_once(self):
        start = time.monotonic()
        code, _, err = self.lab("wait", "--job", "1207-999999-nothing", "--interval", "0.01", "--timeout", "5")
        self.assertEqual(code, 1)
        self.assertIn("no job", err)
        self.assertLess(time.monotonic() - start, 4)

    def test_a_unique_prefix_is_the_job_and_its_full_id_is_printed(self):
        self.job("1207-062134-bellwing-life-fix2-evide-dc52", state="done")
        code, out, err = self.lab("wait", "--job", "1207-062134-bellwing-life-fix2-evi")
        self.assertEqual(code, 0)
        self.assertIn("1207-062134-bellwing-life-fix2-evide-dc52", err)
        self.assertEqual(json.loads(out)["job"], "1207-062134-bellwing-life-fix2-evide-dc52")

    def test_an_ambiguous_prefix_fails_naming_the_jobs(self):
        self.job("1207-000000-a-1111")
        self.job("1207-000000-a-2222")
        code, _, err = self.lab("wait", "--job", "1207-000000-a-")
        self.assertEqual(code, 1)
        self.assertIn("1207-000000-a-1111", err)

    def test_a_stuck_event_wakes_the_waiter_with_its_own_exit_code(self):
        self.job("1207-000000-sim-cccc")
        self.event(event="stuck", job="1207-000000-sim-cccc", task="run", waited_s=1800, level=1,
                   reason="host full", could_run_on=["far"], blocked_by="x", t=time.time() + 1)
        code, out, _ = self.lab("wait", "--job", "1207-000000-sim-cccc", "--interval", "0.01", "--timeout", "2")
        self.assertNotIn(code, (0, 2, 124, 1))
        self.assertEqual(json.loads(out)["event"], "stuck")
        self.assertIn("host full", out)

    def test_ignore_stuck_waits_on(self):
        self.job("1207-000000-sim-dddd")
        self.event(event="stuck", job="1207-000000-sim-dddd", task="run", level=1, reason="r", t=time.time() + 1)
        code, _, _ = self.lab("wait", "--job", "1207-000000-sim-dddd", "--ignore-stuck", "--interval", "0.01",
                              "--timeout", "0.2")
        self.assertEqual(code, 124)

    def test_no_quick_skips_quick_jobs(self):
        self.job("1207-000000-slot-eeee", spec=dict(quick=True))
        self.job("1207-000000-sim-ffff", spec={})
        self.paths.events.write_text("")
        from unittest.mock import patch
        written = []

        def sleep(_):   # the waiter's first nap: both jobs end while it sleeps (it reads from the end)
            if not written:
                written.append(1)
                self.event(event="done", job="1207-000000-slot-eeee")
                self.event(event="done", job="1207-000000-sim-ffff")

        with patch("labkit.cli.time.sleep", side_effect=sleep):
            code, out, _ = self.lab("wait", "--any-new", "--no-quick", "--interval", "0.05", "--timeout", "5")
        self.assertEqual(code, 0)
        self.assertEqual(json.loads(out)["job"], "1207-000000-sim-ffff")


class StatusTests(GateCase):
    LONG = "1207-062134-bellwing-life-fix2-evidence-long-name-dc52"

    def test_full_ids_waited_time_and_never_a_blank_reason(self):
        self.job(self.LONG)
        self.task(self.LONG, "run", live=dict(waiting_since=time.time() - 3600, stuck_level=1))
        self.task(self.LONG, "home", deps=["run"])
        code, out, err = self.lab("status")
        self.assertEqual(code, 0, err)
        self.assertIn(self.LONG, out.splitlines()[1])
        waiting = out.split("waiting tasks:")[1]
        self.assertRegex(waiting, rf"{re.escape(self.LONG)}/run \(waited (60m|1\.0h)")
        self.assertIn("no reason recorded", waiting)
        self.assertIn(f"{self.LONG}/home", waiting)
        self.assertIn("after run", waiting)

    def test_json_carries_each_jobs_tasks(self):
        self.job(self.LONG)
        since = time.time() - 120
        self.task(self.LONG, "run", reason="host full", live=dict(waiting_since=since, stuck_level=0))
        code, out, _ = self.lab("status", "--json")
        row = json.loads(out)[0]
        self.assertEqual(row["id"], self.LONG)
        task = row["tasks"][0]
        # LAB-OVERRUN added a running task's run watch marks (labkit/runwatch.py).
        self.assertEqual(set(task), {"name", "state", "host", "reason", "waiting_since", "waited_s", "stuck_level",
                                     "confined", "ran_s", "overrun_level", "idle_s", "idle_what", "test_failed",
                                     "wrapper_wait"})
        self.assertEqual((task["name"], task["reason"], task["waiting_since"], task["stuck_level"]),
                         ("run", "host full", since, 0))
        self.assertGreaterEqual(task["waited_s"], 119)

    def test_json_before_labd_wrote_the_wait_clock(self):
        self.job(self.LONG)
        self.task(self.LONG, "run")
        _, out, _ = self.lab("status", "--json")
        task = json.loads(out)[0]["tasks"][0]
        self.assertEqual((task["waiting_since"], task["waited_s"], task["stuck_level"]), (None, None, None))


if __name__ == "__main__":
    unittest.main()
