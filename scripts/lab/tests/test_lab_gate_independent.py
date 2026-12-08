"""Independent tests for LAB-GATE (2026-12-07), written from /build/scratch/labd-audit/brief-gate.md items
1-6 and the shared interface in brief-common.md, not from the implementation's output.

Every test owns a throwaway state dir and a small explicit host table; the local host's outside load is
held at zero (the machine's real load is not an input). No live daemon, queue or ~/.local/state/labd.
Waits are bounded with --timeout; events "arrive while waiting" through a patched nap, never a real sleep.
"""

import contextlib
import io
import json
from pathlib import Path
import re
import subprocess
import sys
import tempfile
import threading
import time
from unittest.mock import patch

import pytest

from labkit import cli
from labkit.core import Task
from labkit.store import Paths, Store

LAB = Path(__file__).resolve().parents[1] / "lab"

# Two owned hosts, deliberately small: both have two 8-thread L3 groups, all of their threads usable.
# Only `home` has the 5090 and more than 16 GB.
HOSTS = """
[hosts.home]
kind = "local"
cpus = 16
groups = [8, 8]
max_cpu_fraction = 1.0
reserve_cpus = 0
max_mem_gb = 32
gpu_lanes = ["5090"]
external_load = true

[hosts.far]
kind = "ssh"
address = "far.invalid"
root = "/nonexistent/lab"
cpus = 16
groups = [8, 8]
max_cpu_fraction = 1.0
reserve_cpus = 0
max_mem_gb = 16
gpu_lanes = ["3080ti"]
external_load = true
"""

ID = re.compile(r"^\d{4}-\d{6}-[A-Za-z0-9_-]+-[0-9a-f]{4}$")


class Lab:
    def __init__(self, root):
        self.root = root
        self.paths = Paths(root / "state", root / "cache", root / "runs", root / "hosts.toml")
        self.paths.hosts.write_text(HOSTS)
        self.store = Store(self.paths)

    def run(self, *argv):
        out, err = io.StringIO(), io.StringIO()
        with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
            code = cli.main(["--state", str(self.paths.state), "--cache", str(self.paths.cache),
                             "--runs", str(self.paths.runs), "--hosts", str(self.paths.hosts), *argv])
        return code, out.getvalue(), err.getvalue()

    def submit(self, dry=False, **spec):
        path = self.root / "spec.json"
        path.write_text(json.dumps(dict(dict(kind="command", argv=["true"], threads=2, mem_gb=2), **spec)))
        return self.run("submit", *(["--dry-run"] if dry else []), str(path))

    def spooled(self):
        incoming = self.paths.state / "incoming"
        return sorted(p.stem for p in incoming.glob("*.json")) if incoming.exists() else []

    def job(self, job_id, state="running", spec=None, submitted=None):
        self.store.x("INSERT INTO jobs(id,kind,name,state,spec,out,priority,submitted) VALUES(?,?,?,?,?,?,?,?)",
                     job_id, "command", job_id, state, json.dumps(spec or {}), str(self.paths.runs / job_id), 0,
                     submitted or time.time())

    def task(self, job_id, name, state="pending", host=None, started=None, reason=None, live=None, **fields):
        seq = len(self.store.q("SELECT name FROM tasks WHERE job=?", job_id))
        spec = Task(name=name, argv=["true"], **fields).to_dict()
        self.store.x("INSERT INTO tasks(job,name,seq,state,spec,host,grp,started,reason,live) "
                     "VALUES(?,?,?,?,?,?,?,?,?,?)", job_id, name, seq, state, json.dumps(spec), host, -1, started,
                     reason, json.dumps(live or {}))

    def event(self, **record):
        record.setdefault("t", time.time())
        with self.paths.events.open("a") as stream:
            stream.write(json.dumps(record) + "\n")


@pytest.fixture
def lab():
    with tempfile.TemporaryDirectory(prefix=".gate-indep-", dir=Path(__file__).resolve().parents[3]) as temp:
        with patch("labkit.cli.os.getloadavg", return_value=(0.0, 0.0, 0.0)):
            instance = Lab(Path(temp))
            try:
                yield instance
            finally:
                instance.store.db.close()


def naps_that(actions):
    """A time.sleep stand-in: the waiter's n-th nap (main thread only) runs actions[n], so events arrive
    while it waits. Other threads (the test runner's watchdog) keep the real sleep."""
    real, done = time.sleep, []

    def nap(seconds):
        if threading.current_thread() is not threading.main_thread():
            return real(seconds)
        if len(done) < len(actions):
            actions[len(done)]()
            done.append(1)
    return nap


# ---------------------------------------------------------------- item 1: refuse by default

# Each spec can run on `home` only, for one cause, and the fix the brief names for it (item 1).
def _confined_specs(root):
    data = root / "data"
    data.mkdir(exist_ok=True)
    (data / "world.bin").write_text("x")
    return {
        "local_only": (dict(local_only=True), ("files",)),
        "literal-cwd": (dict(cwd=str(root)), ("files", "tree")),
        "stray-home-path": (dict(argv=["cat", str(data / "world.bin")]), ("files", "tree")),
        "hosts-local": (dict(hosts=["home"]), ("hosts",)),
        "named-card": (dict(gpu="5090", gpu_share=True, vram_gb=4, gpu_fallback=False), ("any card",)),
        "memory": (dict(mem_gb=24), ("mem_gb",)),
    }


CAUSES = ["local_only", "literal-cwd", "stray-home-path", "hosts-local", "named-card", "memory"]


@pytest.mark.parametrize("cause", CAUSES)
def test_a_one_host_spec_is_refused_with_a_fix_and_nothing_is_spooled(lab, cause, monkeypatch):
    # "stray local paths": an existing file under $HOME named in argv; HOME is the test's own dir.
    monkeypatch.setenv("HOME", str(lab.root))
    spec, fix_words = _confined_specs(lab.root)[cause]
    code, out, err = lab.submit(**spec)
    assert code != 0, (out, err)
    assert out.strip() == "", "a refused job must print no job id on stdout"
    assert lab.spooled() == []
    assert any(word in err for word in fix_words), err


@pytest.mark.parametrize("cause", CAUSES)
def test_the_same_spec_with_confine_allow_and_why_is_accepted(lab, cause, monkeypatch):
    monkeypatch.setenv("HOME", str(lab.root))
    spec, _ = _confined_specs(lab.root)[cause]
    code, out, err = lab.submit(confine="allow", why="reads the owner's live world", **spec)
    assert code == 0, err
    assert lab.spooled() == [out.splitlines()[0]]


def test_confine_allow_without_why_is_refused_and_nothing_spooled(lab):
    code, out, err = lab.submit(hosts=["home"], confine="allow")
    assert code != 0
    assert "why" in err
    assert out.strip() == "" and lab.spooled() == []


def test_a_hosts_list_two_hosts_can_serve_is_judged_not_refused(lab):
    # `hosts` is no longer an exemption from the check, and it is not a refusal by itself either.
    code, out, err = lab.submit(hosts=["home", "far"])
    assert code == 0, err
    assert len(lab.spooled()) == 1


@pytest.mark.parametrize("spec", [
    dict(timing=["true"], gpu=True, vram_gb=4, hosts=["home"]),   # a timing job may name its host
    dict(same_host=True, hosts=["far"]),                            # a same_host comparison too
], ids=["timing-hosts", "same_host-hosts"])
def test_timing_jobs_may_name_a_host(lab, spec):
    code, _, err = lab.submit(**spec)
    assert code == 0, err
    assert len(lab.spooled()) == 1


def test_lab_quick_in_the_callers_own_tree_is_accepted(lab, monkeypatch):
    tree = lab.root / "tree"
    tree.mkdir()
    monkeypatch.chdir(tree)   # lab quick runs in the caller's cwd: a literal local path by design
    code, out, err = lab.run("quick", "--", "true")
    assert code == 0, err
    assert out.splitlines()[0] in lab.spooled()


# ---------------------------------------------------------------- item 3: l3 sizing trap

def test_an_l3_task_as_wide_as_a_group_is_refused_with_the_largest_size_that_is_then_accepted(lab):
    # Both hosts' groups have 8 threads: an 8-thread l3 task only starts on a group with no outside load.
    code, out, err = lab.submit(threads=8, l3=True)
    assert code != 0 and lab.spooled() == [], (out, err)
    sizes = re.findall(r"threads\s*=\s*(\d+)", err)
    assert sizes, f"the refusal must name the size that works: {err}"
    size = int(sizes[-1])
    assert 1 <= size < 8
    code, _, err = lab.submit(threads=size, l3=True)
    assert code == 0, f"the named size {size} must be accepted: {err}"
    code, _, _ = lab.submit(threads=size + 1, l3=True)
    assert code != 0, f"{size} was named the largest size that works, yet {size + 1} was accepted"


# ---------------------------------------------------------------- item 4: the placement answer

def test_dry_run_gives_the_same_answer_as_submit_and_spools_nothing_and_submit_puts_the_id_first(lab):
    code, dry_out, err = lab.submit(dry=True, threads=4)
    assert code == 0, err
    assert lab.spooled() == []
    code, out, err = lab.submit(threads=4)
    assert code == 0, err
    lines = out.splitlines()
    assert ID.match(lines[0]) and lines[0] == lab.spooled()[0], lines
    assert len(lines) >= 2 and "starts now on" in lines[1], lines
    assert dry_out.splitlines()[-(len(lines) - 1):] == lines[1:], (dry_out, out)


def test_all_hosts_busy_names_them_and_the_earliest_end(lab):
    lab.store.kv_set("host:far", dict(up=True, checked=time.time()))
    started = time.time() - 600
    lab.job("1207-000000-wide-home-aaaa")
    lab.task("1207-000000-wide-home-aaaa", "run", state="running", host="home", started=started, threads=16,
             est_h=2.0)
    lab.job("1207-000000-wide-far-bbbb")
    lab.task("1207-000000-wide-far-bbbb", "run", state="running", host="far", started=started, threads=16, est_h=1.0)
    code, out, err = lab.submit(threads=4)
    assert code == 0, err
    answer = out.splitlines()[1]
    hosts = re.search(r"can run on: ([^;]+);", answer)
    assert hosts and set(h.strip() for h in hosts.group(1).split(",")) == {"home", "far"}, answer
    assert "all busy" in answer
    earliest = time.strftime("%H:%M", time.localtime(started + 3600))   # far's task ends first
    assert re.search(rf"earliest about (\d\d-\d\d )?{earliest}", answer), answer


# ---------------------------------------------------------------- item 5: lab wait

def test_wait_on_an_unknown_job_exits_at_once_with_an_error_in_a_real_process(lab):
    # No --timeout: an id that names nothing must not wait at all (a cut-off id waited forever).
    result = subprocess.run([sys.executable, str(LAB), "--state", str(lab.paths.state), "--cache",
                             str(lab.paths.cache), "--runs", str(lab.paths.runs), "--hosts", str(lab.paths.hosts),
                             "wait", "--job", "1207-999999-nothing-here"],
                            capture_output=True, text=True, timeout=60)
    assert result.returncode not in (0, 124), result
    assert result.stderr.strip(), "the error must say why"


def test_wait_takes_a_prefix_of_a_job_still_in_the_spool(lab):
    # The agent waits right after submit, before labd has taken the job in: that job exists.
    code, out, _ = lab.submit()
    job = out.splitlines()[0]
    code, out, err = lab.run("wait", "--job", job[:-2], "--interval", "0.01", "--timeout", "0.2")
    assert code not in (0, 1), (code, out, err)   # still waiting, not "no such job"
    assert job in out + err


def _end_codes(lab):
    lab.job("1207-000000-ended-ok-1111", state="done")
    lab.job("1207-000000-ended-bad-2222", state="failed")
    done = lab.run("wait", "--job", "1207-000000-ended-ok-1111", "--timeout", "1")[0]
    failed = lab.run("wait", "--job", "1207-000000-ended-bad-2222", "--timeout", "1")[0]
    lab.job("1207-000000-open-3333")
    timeout = lab.run("wait", "--job", "1207-000000-open-3333", "--interval", "0.01", "--timeout", "0.05")[0]
    return done, failed, timeout


def test_a_stuck_event_for_the_job_wakes_the_waiter_with_its_own_code_and_text(lab):
    done, failed, timeout = _end_codes(lab)
    assert done != failed
    job, other = "1207-000000-sim-cccc", "1207-000000-sim-dddd"
    lab.job(job)
    lab.job(other)
    nap = naps_that([
        lambda: lab.event(event="stuck", job=other, task="run", waited_s=1800, level=1, reason="other job's wait",
                          could_run_on=[], blocked_by="x"),
        lambda: lab.event(event="stuck", job=job, task="run", waited_s=1800, level=1,
                          reason="no room on home behind a long build", could_run_on=["far"], blocked_by="pin"),
    ])
    with patch("labkit.cli.time.sleep", side_effect=nap):
        code, out, err = lab.run("wait", "--job", job, "--interval", "0.01", "--timeout", "5")
    assert code not in (done, failed, timeout, 1), (code, out, err)
    assert "no room on home behind a long build" in out + err
    assert "other job's wait" not in out + err


def test_ignore_stuck_waits_through_the_stuck_event_until_the_job_ends(lab):
    done, _, _ = _end_codes(lab)
    job = "1207-000000-sim-eeee"
    lab.job(job)
    nap = naps_that([
        lambda: lab.event(event="stuck", job=job, task="run", waited_s=1800, level=1, reason="r",
                          could_run_on=[], blocked_by="x"),
        lambda: lab.event(event="done", job=job),
    ])
    with patch("labkit.cli.time.sleep", side_effect=nap):
        code, out, err = lab.run("wait", "--job", job, "--ignore-stuck", "--interval", "0.01", "--timeout", "5")
    assert code == done, (code, out, err)


# ---------------------------------------------------------------- item 6: lab status

LONG = "1207-062134-bellwing-life-fix2-evidence-long-name-dc52"   # 54 characters


def test_status_prints_whole_ids_of_jobs_and_spooled_jobs(lab):
    lab.job(LONG)
    lab.task(LONG, "run")
    code, out, _ = lab.submit(name="a-name-of-twenty-four-ch")
    spooled = out.splitlines()[0]
    assert len(spooled) > 34
    code, out, err = lab.run("status")
    assert code == 0, err
    words = set(out.split())
    assert LONG in words and spooled in words, out
    assert f"{LONG}/run" in out


def test_a_pending_task_never_shows_a_blank_reason(lab):
    lab.job(LONG)
    lab.task(LONG, "empty", reason="")
    lab.task(LONG, "null", reason=None)
    code, out, err = lab.run("status")
    assert code == 0, err
    for name in ("empty", "null"):
        line = next(text for text in out.splitlines() if f"{LONG}/{name}" in text)
        _, colon, reason = line.partition(":")
        assert colon and reason.strip(), f"blank reason: {line!r}"
    _, out, _ = lab.run("status", "--json")
    reasons = {t["name"]: t["reason"] for t in json.loads(out)[0]["tasks"]}
    assert all(isinstance(r, str) and r.strip() for r in reasons.values()), reasons


def test_status_json_gives_each_job_its_own_tasks_with_the_wait_clock(lab):
    now = time.time()
    lab.job(LONG, submitted=now - 7200)
    lab.task(LONG, "run", reason="host full", live=dict(waiting_since=now - 5400, stuck_level=2))
    lab.task(LONG, "home", state="running", host="far", started=now - 60)
    lab.job("1207-000000-short-ffff", submitted=now - 60)
    lab.task("1207-000000-short-ffff", "probe")
    code, out, err = lab.run("status", "--json")
    assert code == 0, err
    rows = {row["id"]: row for row in json.loads(out)}
    assert set(rows) == {LONG, "1207-000000-short-ffff"}
    tasks = {t["name"]: t for t in rows[LONG]["tasks"]}
    assert set(tasks) == {"run", "home"}
    assert [t["name"] for t in rows["1207-000000-short-ffff"]["tasks"]] == ["probe"]
    fields = {"name", "state", "host", "reason", "waiting_since", "waited_s", "stuck_level", "confined"}
    assert all(fields <= set(t) for t in tasks.values())
    run = tasks["run"]
    assert (run["state"], run["reason"], run["stuck_level"]) == ("pending", "host full", 2)
    assert run["waiting_since"] == pytest.approx(now - 5400)
    assert 5400 <= run["waited_s"] <= 5400 + 120   # bounded by how long this test takes
    assert (tasks["home"]["state"], tasks["home"]["host"]) == ("running", "far")
