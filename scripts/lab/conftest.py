"""pytest setup for the labd suite (scripts/lab/test_lab.py and scripts/lab/tests/).

- Puts scripts/lab, scripts/lab/tests and scripts/studies on sys.path so any test file runs alone.
- Test state dirs are throwaway: sqlite skips fsync there (LABD_TEST_SQLITE_SYNC, read by
  labkit.store; inherited by daemon/CLI subprocesses the tests start). The live daemon never sets it.
- LABD_GPU_WATCH=off: test daemons never follow the real kernel log (labkit/gpuguard.py), and
  LABD_GPU_IN_USE=off: they never sample the real cards for outside use.
- Runs the collected tests in parallel worker processes (no pytest-xdist needed). Each worker is a
  plain pytest over whole test classes; it streams its reports back and the parent replays them,
  so the usual summary, failures and --durations come out as if the run were serial. Every test
  already owns a unique temp dir, so workers share nothing. `--lab-jobs 1` (or LABD_TEST_JOBS=1)
  runs serially in-process.
"""

import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import threading
import time

import pytest

HERE = Path(__file__).resolve().parent
for path in (HERE.parent / "studies", HERE, HERE / "tests"):
    if str(path) not in sys.path:
        sys.path.insert(0, str(path))

os.environ.setdefault("LABD_TEST_SQLITE_SYNC", "OFF")
# No test daemon follows the real kernel log (journalctl); GPU guard tests inject a fake source.
os.environ.setdefault("LABD_GPU_WATCH", "off")
# ... nor samples the real cards for the owner's own use (GpuGuard.in_use_tick); tests feed readings.
os.environ.setdefault("LABD_GPU_IN_USE", "off")

WORKER = "LABD_TEST_WORKER"      # set in a worker: path of the file its reports go to
PARENT = "LABD_TEST_PARENT"      # set in a worker: the parent's pid (a worker exits when it goes)


def pytest_addoption(parser):
    parser.addoption("--lab-jobs", type=int, default=None,
                     help="labd suite: parallel worker processes (default LABD_TEST_JOBS or 8; 1 = serial)")


# ----------------------------------------------------------------------------- worker side

def pytest_configure(config):
    if os.environ.get(WORKER):
        config._lab_reports = open(os.environ[WORKER], "a")
        parent = int(os.environ.get(PARENT, "0"))

        def orphan_watch():
            while True:
                time.sleep(1)
                if os.getppid() != parent:
                    os._exit(3)

        if parent:
            threading.Thread(target=orphan_watch, daemon=True).start()


def _send(config, report):
    stream = getattr(config, "_lab_reports", None)
    if stream is not None:
        data = config.hook.pytest_report_to_serializable(config=config, report=report)
        stream.write(json.dumps(data, default=str) + "\n")
        stream.flush()


@pytest.hookimpl(trylast=True)
def pytest_collectreport(report):
    if report.failed and os.environ.get(WORKER):
        _send(_CONFIG[0], report)


_CONFIG = []


@pytest.hookimpl(tryfirst=True)
def pytest_sessionstart(session):
    _CONFIG[:] = [session.config]


@pytest.hookimpl(hookwrapper=True)
def pytest_runtest_logreport(report):
    yield
    if os.environ.get(WORKER) and _CONFIG:
        _send(_CONFIG[0], report)


# ----------------------------------------------------------------------------- parent side

def _groups(items):
    """Whole classes (or whole modules for module-level tests), biggest first."""
    groups = {}
    for item in items:
        parent = item.getparent(pytest.Class) or item.getparent(pytest.Module)
        groups.setdefault(parent.nodeid, []).append(item.nodeid)
    return sorted(groups.values(), key=len, reverse=True)


def _jobs(config):
    jobs = config.getoption("--lab-jobs")
    if jobs is None:
        jobs = int(os.environ.get("LABD_TEST_JOBS", "8"))
    return max(1, jobs)


def _chunks(groups, jobs):
    """Split into about 3 chunks per worker, longest-first, so a slow class doesn't end last alone."""
    count = min(len(groups), jobs * 3)
    chunks = [[] for _ in range(count)]
    for group in groups:
        min(chunks, key=len).extend(group)
    return sorted((c for c in chunks if c), key=len, reverse=True)


@pytest.hookimpl(tryfirst=True)
def pytest_runtestloop(session):
    config = session.config
    if (os.environ.get(WORKER) or config.option.collectonly or session.testsfailed
            or not session.items or _jobs(config) == 1):
        return None
    groups = _groups(session.items)
    if len(groups) < 2:
        return None
    jobs = _jobs(config)
    pending = _chunks(groups, jobs)
    known = {item.nodeid: item for item in session.items}
    seen = set()
    hook = config.hook
    with tempfile.TemporaryDirectory(prefix="lab-pytest-") as scratch:
        running = []
        index = 0
        while pending or running:
            while pending and len(running) < jobs:
                chunk = pending.pop(0)
                index += 1
                path = Path(scratch) / f"w{index}.jsonl"
                path.touch()
                env = dict(os.environ, **{WORKER: str(path), PARENT: str(os.getpid())})
                log = open(Path(scratch) / f"w{index}.log", "w+")
                proc = subprocess.Popen([sys.executable, "-m", "pytest", "-q", "-p", "no:cacheprovider",
                                         "--no-header", "-o", "addopts=", *chunk],
                                        cwd=str(config.rootpath), env=env, stdout=log, stderr=subprocess.STDOUT)
                running.append(dict(proc=proc, path=path, offset=0, log=log, chunk=chunk))
            for worker in list(running):
                _replay(worker, hook, config, known, seen)
                if worker["proc"].poll() is not None:
                    _replay(worker, hook, config, known, seen)
                    running.remove(worker)
                    _finish(worker, session, seen)
            time.sleep(0.02)
    return True


def _replay(worker, hook, config, known, seen):
    with open(worker["path"]) as stream:
        stream.seek(worker["offset"])
        data = stream.read()
    end = data.rfind("\n") + 1
    worker["offset"] += len(data[:end].encode())
    for line in data[:end].splitlines():
        report = hook.pytest_report_from_serializable(config=config, data=json.loads(line))
        if report is None:
            continue
        if not hasattr(report, "when"):          # a CollectReport from a worker that could not import
            hook.pytest_collectreport(report=report)
            continue
        item = known.get(report.nodeid)
        if report.when == "setup" and report.nodeid not in seen and item is not None:
            seen.add(report.nodeid)
            hook.pytest_runtest_logstart(nodeid=report.nodeid, location=item.location)
        hook.pytest_runtest_logreport(report=report)
        if report.when == "teardown" and item is not None and type(report).__name__ == "TestReport":
            hook.pytest_runtest_logfinish(nodeid=report.nodeid, location=item.location)


def _finish(worker, session, seen):
    code = worker["proc"].returncode
    missing = [n for n in worker["chunk"] if n not in seen]
    if code not in (0, 1) or missing:
        worker["log"].seek(0)
        output = worker["log"].read()[-4000:]
        session.testsfailed += 1
        sys.stderr.write(f"\nlabd test worker exited {code}; {len(missing)} test(s) never reported "
                         f"(first: {missing[:3]})\n{output}\n")
    elif code == 1 and not session.testsfailed:
        session.testsfailed += 1  # replayed failures already count; this only guards a silent one
    worker["log"].close()
