"""Independent tests for LAB-TIMING-GATE (2026-12-07), written from /build/scratch/LAB-TIMING-GATE/brief.md
("The case", "Decided by Wrysk", "Deliverable") and the README paragraph, not from the implementation's output.

Decided: `lab submit` refuses a whole-machine timing when every host it may run on is held by running jobs
for more than [lab] timing_wait_max_h, and says how long the wait is and by what. wait = "allow" accepts with a
note; an unknown end or an unreadable store never refuses; jobs that are not timings are unchanged.

The fixture sets timing_wait_max_h = 2 (not the shipped 1), so a 1.5 h wait separates "reads the key" from
"uses the default". Time is frozen at NOW; running tasks started 30 min before it with est_h = left + 0.5, so
each holder has exactly `left` hours to go (end = started + est_h, nothing learned: no history in the store).
Hosts: three 24-thread ssh hosts (eid, far, alt) and an 8-thread desktop that can never take a 24-thread task.
"""

import contextlib
import io
import json
import os
from pathlib import Path
import re
import tempfile
import time
from unittest.mock import patch

import pytest

from labkit import cli
from labkit.core import Task
from labkit.store import Paths, Store

LIMIT_H = 2   # the fixture's [lab] timing_wait_max_h; deliberately not the shipped default

HOSTS = f"""
[lab]
timing_wait_max_h = {LIMIT_H}

[hosts.home]
kind = "local"
cpus = 8
groups = [8]
max_cpu_fraction = 1.0
reserve_cpus = 0
max_mem_gb = 32
external_load = true
""" + "".join(f"""
[hosts.{name}]
kind = "ssh"
address = "{name}.invalid"
root = "/nonexistent/lab"
cpus = 24
groups = [12, 12]
max_cpu_fraction = 1.0
reserve_cpus = 0
max_mem_gb = 58
external_load = true
""" for name in ("eid", "far", "alt"))

NOW = time.mktime((2026, 12, 7, 14, 12, 0, 0, 0, -1))   # a fixed wall clock for every submit

# A whole-host bench: every thread of the one host it names (the incident's 24 threads on eidolon). Not
# flagged `timing`, so it also needs the one-host gate's escape; the timing wait gate must still judge it.
BENCH = dict(threads=24, hosts=["eid"], confine="allow", why="a whole-machine bench")


class Lab:
    def __init__(self, root):
        self.root = root
        self.paths = Paths(root / "state", root / "cache", root / "runs", root / "hosts.toml")
        self.paths.hosts.write_text(HOSTS)
        self.store = Store(self.paths)
        for name in ("eid", "far", "alt"):
            self.store.kv_set(f"host:{name}", dict(up=True, checked=NOW))

    def submit(self, dry=False, **spec):
        path = self.root / "spec.json"
        path.write_text(json.dumps(dict(dict(kind="command", argv=["true"], threads=1, mem_gb=2), **spec)))
        out, err = io.StringIO(), io.StringIO()
        with patch("time.time", return_value=NOW), contextlib.redirect_stdout(out), \
                contextlib.redirect_stderr(err):
            code = cli.main(["--state", str(self.paths.state), "--cache", str(self.paths.cache),
                             "--runs", str(self.paths.runs), "--hosts", str(self.paths.hosts),
                             "submit", *(["--dry-run"] if dry else []), str(path)])
        return code, out.getvalue(), err.getvalue()

    def spooled(self):
        incoming = self.paths.state / "incoming"
        return sorted(p.stem for p in incoming.glob("*.json")) if incoming.exists() else []

    def hold(self, host, left_h, threads=6, name="long-bench"):
        """A running job named `name` on `host`, `threads` wide, with `left_h` hours to go (None: no estimate)."""
        job_id = f"1207-140000-{name}-{len(self.store.q('SELECT id FROM jobs')):04x}"
        self.store.x("INSERT INTO jobs(id,kind,name,state,spec,out,priority,submitted) VALUES(?,?,?,?,?,?,?,?)",
                     job_id, "command", name, "running", "{}", str(self.paths.runs / job_id), 0, NOW - 1800)
        est = None if left_h is None else left_h + 0.5
        spec = Task(name="run", argv=["true"], threads=threads, mem_gb=2, est_h=est).to_dict()
        self.store.x("INSERT INTO tasks(job,name,seq,state,spec,host,grp,started,reason,live) "
                     "VALUES(?,?,?,?,?,?,?,?,?,?)", job_id, "run", 0, "running", json.dumps(spec), host, -1,
                     NOW - 1800, None, "{}")
        return job_id


@pytest.fixture
def lab():
    with tempfile.TemporaryDirectory(prefix=".timing-indep-", dir=Path(__file__).resolve().parents[3]) as temp:
        # The desktop's outside load is this machine's loadavg: held at zero, it is not an input here.
        with patch("labkit.cli.os.getloadavg", return_value=(0.0, 0.0, 0.0)):
            instance = Lab(Path(temp))
            try:
                yield instance
            finally:
                instance.store.db.close()


def refusal_of(err):
    """The refusal itself, without the notes the earlier gates printed to stderr before it."""
    assert "refused" in err, err
    return err[err.index("refused"):]


# ---------------------------------------------------------------- refused: held past the limit


def test_whole_host_bench_held_past_the_limit_is_refused_with_the_wait_and_the_holder(lab):
    lab.hold("eid", left_h=3.0, threads=6, name="long-bench")
    code, out, err = lab.submit(**BENCH)
    assert code != 0, out + err
    assert lab.spooled() == []
    # The brief's own wording: "eidolon is held about 5.9 h by bellwing-long (6 threads)".
    assert re.search(r"eid is held about 3\.0 h by long-bench \(6 threads\)", err), err
    assert "later" in err                  # choice 1: submit later
    assert 'wait = "allow"' in err         # choice 3: accept the wait


def test_dry_run_of_a_same_host_job_shows_the_refusal_and_queues_nothing(lab):
    # same_host is a timing job by the gate's existing test; with no host named it may run on eid, far or
    # alt, and all three are held past the limit (the shortest hold, 2.5 h, still exceeds 2 h).
    lab.hold("eid", left_h=3.0, threads=6)
    lab.hold("far", left_h=2.5, threads=6)
    lab.hold("alt", left_h=4.0, threads=6)
    code, out, err = lab.submit(dry=True, threads=24, same_host=True)
    assert code != 0, out + err
    assert "far is held about 2.5 h" in err, err
    assert lab.spooled() == []


@pytest.mark.parametrize("left_h, refused", [(1.5, False), (2.0, False), (2.25, True)],
                         ids=["under-limit-but-over-default", "at-limit", "just-past-limit"])
def test_the_limit_is_the_configured_hours_and_a_wait_at_it_is_accepted(lab, left_h, refused):
    # "more than an hour left" with the key at 2: refuse only strictly past 2 h. 1.5 h tells the config key
    # from the shipped default (1 h would refuse it).
    lab.hold("eid", left_h=left_h)
    code, out, err = lab.submit(**BENCH)
    if refused:
        assert code != 0 and lab.spooled() == [], out + err
    else:
        assert code == 0, err
        assert len(lab.spooled()) == 1
        assert "waits on eid" in out, out


def test_another_timing_host_free_now_is_named_and_a_held_one_is_not(lab):
    lab.hold("eid", left_h=3.0)
    lab.hold("far", left_h=3.0, threads=20, name="other-run")
    code, out, err = lab.submit(**BENCH)
    assert code != 0, out + err
    refusal = refusal_of(err)               # the one-host gate's note above it names every host
    choices = refusal.split("later", 1)[-1]
    assert "alt" in choices, refusal         # free and could take all 24 threads now
    assert "far" not in refusal, refusal     # held: not a choice
    assert "home" not in choices, refusal    # 8 threads: can never run it


def test_the_incident_load_beyond_the_holders_ask_does_not_hide_the_wait(lab):
    # The case: eidolon measured busy 9.3 under a 6-thread run. The extra 3.3 is that run's, not a
    # permanent outside load, so the bench is still refused (not accepted as "start time unknown").
    lab.store.kv_set("host:eid", dict(up=True, checked=NOW, busy=9.3))
    lab.hold("eid", left_h=8.5, threads=6, name="bellwing-long")
    code, out, err = lab.submit(**BENCH)
    assert code != 0, out + err
    assert "eid is held about 8.5 h by bellwing-long (6 threads)" in err, err


# ---------------------------------------------------------------- accepted


def test_wait_allow_accepts_and_notes_the_wait(lab):
    lab.hold("eid", left_h=3.0)
    code, out, err = lab.submit(wait="allow", **BENCH)
    assert code == 0, err
    assert len(lab.spooled()) == 1
    assert "3.0 h" in err and "long-bench" in err, err   # the wait is still said, as a note


def test_an_invalid_wait_value_is_refused_even_with_no_wait_ahead(lab):
    code, out, err = lab.submit(wait="yes", **BENCH)
    assert code != 0, out + err
    assert "wait" in err and '"allow"' in err, err
    assert lab.spooled() == []


def test_a_free_second_host_the_job_may_use_means_it_starts_now(lab):
    lab.hold("eid", left_h=3.0)
    code, out, err = lab.submit(threads=24, hosts=["eid", "far"], same_host=True)
    assert code == 0, err
    assert len(lab.spooled()) == 1
    assert "starts now on far" in out, out


def test_an_unknown_end_on_the_only_host_is_accepted_with_start_time_unknown(lab):
    lab.hold("eid", left_h=None)
    code, out, err = lab.submit(**BENCH)
    assert code == 0, err
    assert len(lab.spooled()) == 1
    assert "start time unknown" in out, out


def test_a_held_host_with_an_unknown_end_among_known_long_holds_is_accepted(lab):
    # eid and alt are known to be held past the limit; far's holder has no estimate, so "every host held
    # longer than the limit" is not known: accept.
    lab.hold("eid", left_h=3.0)
    lab.hold("alt", left_h=5.0)
    lab.hold("far", left_h=None, name="no-estimate")
    code, out, err = lab.submit(threads=24, same_host=True)
    assert code == 0, err
    assert len(lab.spooled()) == 1


def test_a_job_that_is_not_a_timing_waits_behind_the_same_holder_unrefused(lab):
    # 8 of eid's 24 threads, behind a 20-thread holder for 3 h: it waits, but it is not a whole-machine timing.
    lab.hold("eid", left_h=3.0, threads=20)
    code, out, err = lab.submit(threads=8, hosts=["eid"], confine="allow", why="pinned on purpose")
    assert code == 0, err
    assert len(lab.spooled()) == 1
    assert "waits on eid" in out, out


@pytest.mark.skipif(hasattr(os, "geteuid") and os.geteuid() == 0, reason="root reads a mode-000 file")
def test_an_unreadable_store_never_blocks_a_timing(lab):
    lab.hold("eid", left_h=3.0)   # would be refused if the store could be read
    lab.store.db.close()
    db = lab.paths.db
    lab.store = Store.__new__(Store)   # the fixture's close() must not touch the real handle again
    lab.store.db = type("Closed", (), {"close": lambda self: None})()
    mode = db.stat().st_mode
    db.chmod(0)
    try:
        code, out, err = lab.submit(**BENCH)
    finally:
        db.chmod(mode)
    assert code == 0, out + err
    assert len(lab.spooled()) == 1
