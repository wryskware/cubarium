"""Band-stop contracts with authored rows and an isolated, never-started daemon."""
import copy
import json
from pathlib import Path
import tempfile
from types import SimpleNamespace
from unittest.mock import Mock, patch

import pytest

import fork_read as reader
from forkfixture import census, life, vitals, write
from labkit.core import SpecError, Task
from labkit.daemon import Daemon
from labkit.history import replay_rows
from labkit.hosts import Inventory
from labkit.kinds.ab import AB
from labkit.stops import band_decisions, validate_rules
from labkit.store import Paths, read_events

READOUT = "founders_bellwing"
REPO = Path(__file__).resolve().parents[3]


@pytest.fixture
def root():
    with tempfile.TemporaryDirectory(prefix=".band-stop-test-", dir=REPO) as path:
        yield Path(path)


@pytest.fixture
def daemon(root):
    paths = Paths(root / "state", root / "cache", root / "runs", root / "hosts.toml")
    inventory = Inventory(dict(hosts=dict(fake=dict(kind="local", arch="x86_64", cpus=2,
                                                    groups=[[0, 1]], mem_gb=4, launcher="setsid"))),
                          REPO / "scripts/run-study.py")
    d = Daemon(paths, inventory, kinds={"ab": AB()}, log=lambda _: None)
    # Never call start/step/schedule/submit, and never launch even a fake task.
    d.launchers["fake"] = Mock()
    yield d
    d.pool.shutdown(wait=False)
    d.xfer.shutdown(wait=False)
    d.store.db.close()


def spec():
    return dict(kind="ab", hours=2, arms={"main": {}, "tip": {}},
                seed_list=["7a240", "8a240", "7a720"], preflight_only=False,
                early_minute=30, early_read=False, expect_metric=[],
                start_library=dict(ages=[240, 720], saves={
                    "7a240": dict(age=240, minute=240), "8a240": dict(age=240, minute=240),
                    "7a720": dict(age=720, minute=720)}),
                stop=[dict(band=READOUT, horizon_h=1, k=2, scale="rel", arms=["main", "tip"],
                           band_sigma={"240": .125, "720": .25})])


def populate(d, root, job_spec=None):
    data = copy.deepcopy(job_spec if job_spec is not None else spec())
    data["out"] = str(root / "job")
    d.store.x("INSERT INTO jobs(id, kind, state, spec, out, submitted) VALUES(?, ?, ?, ?, ?, ?)",
              "synthetic", "ab", "running", json.dumps(data), data["out"], 1)
    job = d.job("synthetic")
    job.out.mkdir()
    tasks = []
    for unit in data["seed_list"]:
        fork = data.get("start_library", {}).get("saves", {}).get(unit, {}).get("minute", 240)
        for arm in data["arms"]:
            name = f"{arm}-{unit}"
            tasks.append(Task(name=name, argv=["true"], meta=dict(stage="early", seed=unit, arm=arm)))
            tip = 16 if (arm, unit) == ("tip", "7a240") else 8
            census(job.out / "early" / arm / f"s{unit}", [(fork, 8), (fork + 30, tip)])
        tasks.append(Task(name=f"later-{unit}", argv=["true"], meta=dict(stage="continuation", seed=unit, arm="main")))
    d.add_tasks(job, tasks)
    d.store.update("jobs", dict(id=job.id), state="running")
    for task in tasks:
        if task.meta["stage"] == "early":
            d.store.update("tasks", dict(job=job.id, name=task.name), state="running", host="fake",
                           unit=task.name, started=d.clock() - 10)
    return d.job(job.id)


@pytest.mark.parametrize("bad", ["zero-relative", "zero-absolute", "readout", "horizon", "age"])
def test_validation_refuses_unmeasured_band_cells(root, daemon, bad):
    cell = dict(sigma_rel=.125, sigma_abs=2, n=2, n_rel=2)
    band = dict(source_job="authored-aa", bands={str(a): {"60": {READOUT: copy.deepcopy(cell)}} for a in (240, 720)})
    data = spec()
    data["stop"][0].pop("band_sigma")
    data["stop"][0]["band_file"] = str(root / "band.json")
    write(root / "band.json", json.dumps(band))
    valid = copy.deepcopy(data)
    validate_rules(valid, daemon.ctx, AB())
    assert valid["stop"][0]["band_source"] == "authored-aa"
    assert valid["stop"][0]["band_sigma"] == {"240": .125, "720": .125}
    if bad == "zero-relative":
        band["bands"]["240"]["60"][READOUT]["sigma_rel"] = 0
    elif bad == "zero-absolute":
        data["stop"][0]["scale"] = "abs"
        band["bands"]["240"]["60"][READOUT]["sigma_abs"] = 0
    elif bad == "readout":
        del band["bands"]["240"]["60"][READOUT]
    elif bad == "horizon":
        data["stop"][0]["horizon_h"] = 2
    else:
        del band["bands"]["720"]
    write(root / "band.json", json.dumps(band))
    with pytest.raises(SpecError, match="band stop"):
        validate_rules(data, daemon.ctx, AB())


def test_census_remembers_early_departure_even_if_it_returns_inside(root):
    base, tip = root / "base", root / "tip"
    census(base, [(240, 8), (250, 8), (300, 8)])
    census(tip, [(240, 8), (250, 4), (300, 8)])
    verdict = reader.band_verdict(reader.Run([base]), reader.Run([tip]), READOUT, 240, 60, 2, .125)
    assert (verdict["verdict"], verdict["minute"], verdict["delta"]["rel"]) == ("left", 250, -.5)


def test_inside_waits_until_horizon_and_equality_is_inside(root):
    base, tip = root / "base", root / "tip"
    for end in (299, 300):
        census(base, [(240, 8), (end, 8)])
        census(tip, [(240, 8), (end, 10)])  # +25% == 2 * .125, not outside.
        verdict = reader.band_verdict(reader.Run([base]), reader.Run([tip]), READOUT, 240, 60, 2, .125)
        if end == 299:
            assert verdict is None
        else:
            assert (verdict["verdict"], verdict["minute"]) == ("inside", 300)


@pytest.mark.parametrize("readout", ["births_per_adult_h_bellwing", "vitals_n_adult_bellwing"])
def test_rates_and_vitals_wait_for_horizon(root, readout):
    base, tip = root / "base", root / "tip"
    for end in (270, 300):
        for arm, adults, births in ((base, 2, 1), (tip, 4, 4)):
            census(arm, [(240, 8), (end, 8)])
            vitals(arm, [(m, "bellwing", 8, adults, 1) for m in (240, end)], [(1, 240)])
            life(arm, [(i, "bellwing", "born", 250, "", "", 1) for i in range(births)])
        verdict = reader.band_verdict(reader.Run([base]), reader.Run([tip]), readout, 240, 60, 2, .125)
        if end == 270:
            assert verdict is None
        else:
            assert (verdict["verdict"], verdict["minute"], verdict["delta"]["rel"]) == ("left", 300, 1)


def test_daemon_stops_only_decided_pair_gracefully_once(root, daemon):
    job = populate(daemon, root)
    assert daemon.check_stops(job) is False
    current = daemon.job(job.id)
    for name, view in current.tasks.items():
        expected = ("skipped" if name.startswith("later") else "cancelled") if name.endswith("7a240") else (
            "pending" if name.startswith("later") else "running")
        assert view.state == expected, name
    assert current.status == "running"
    assert daemon.launchers["fake"].stop.call_count == 2
    assert {call.args[0] for call in daemon.launchers["fake"].stop.call_args_list} == {"main-7a240", "tip-7a240"}
    history = daemon.store.q("SELECT task, outcome FROM executions WHERE job=?", job.id)
    assert {(r["task"], r["outcome"]) for r in history} == {
        ("main-7a240", "stopped-early"), ("tip-7a240", "stopped-early")}
    records, _ = read_events(daemon.paths.events)
    events = [r for r in records if r["event"] == "band-stopped"]
    assert {r["task"] for r in events} == {"main-7a240", "tip-7a240", "later-7a240"}
    assert {r["pair"] for r in events} == {"7a240"}
    decided = current.state["_lab_stop"]["band"]
    assert band_decisions(current, AB().census_runs(current, daemon.ctx), decided) == {}
    daemon.check_stops(current)
    after, _ = read_events(daemon.paths.events)
    assert [r for r in after if r["event"] == "band-stopped"] == events
    assert daemon.launchers["fake"].stop.call_count == 2


def test_stopped_pair_is_finished_without_continuation(root):
    data = spec()
    data["seed_list"] = ["7a240"]
    data["start_library"]["saves"] = {"7a240": dict(age=240, minute=240)}
    reason = "band stop: pair 7a240: authored decision"
    views = {}
    for arm, state in (("main", "cancelled"), ("tip", "skipped")):
        task = Task(name=arm, argv=["true"], meta=dict(seed="7a240", arm=arm, stage="early"))
        views[arm] = SimpleNamespace(name=arm, task=task, state=state, reason=reason, out=root / arm)
        write(root / arm / "run/ckpt/m000270/minute", "270")
    job = SimpleNamespace(spec=data, tasks=views, out=root, state=dict(arms={"main": {}, "tip": {}},
                          _lab_stop=dict(band={"7a240": dict(reason=reason)})))
    kind = AB()
    assert kind.complete_seeds(job, views.values()) == ["7a240"]
    assert kind.missing(views.values()) == []
    summary = kind.finish(job, None)
    assert "missing" not in summary
    assert reason in summary
    with patch.object(kind, "identity", return_value=[]), patch.object(kind, "binaries", return_value={}), \
            patch.object(kind, "stage_tasks", return_value=[]) as planner, \
            patch("labkit.kinds.ab.abtool.unchanged"):
        assert kind.progress(job, views["main"], None) is None
        planner.assert_not_called()
    views["main"].reason = "operator cancelled"
    assert kind.missing(views.values()) == [views["main"]]


def test_band_is_opt_in_and_ordinary_ab_expression_still_finishes(root, daemon):
    data = spec()
    data.pop("stop")
    job = populate(daemon, root, data)
    assert daemon.check_stops(job) is False
    assert band_decisions(job, AB().census_runs(job, daemon.ctx), {}) == {}
    job.spec.pop("start_library")  # Ordinary A/B jobs never need library metadata.
    job.spec["stop"] = [dict(when=f"{READOUT} > 100", scope="any", action="finish", after_minute=0)]
    assert daemon.check_stops(job) is False
    assert all(v.state == "running" for n, v in daemon.job(job.id).tasks.items() if not n.startswith("later"))
    job.spec["stop"][0]["when"] = f"{READOUT} > 1"
    assert daemon.check_stops(job) is True
    records, _ = read_events(daemon.paths.events)
    assert [r["action"] for r in records if r["event"] == "stopped"] == ["finish"]
    assert not any(r["event"] == "band-stopped" for r in records)


def test_history_replay_keeps_band_stopped_outcome():
    records = [dict(event="started", t=1, job="j", task="base", host="fake"),
               dict(event="started", t=1, job="j", task="other", host="fake"),
               dict(event="band-stopped", t=3, job="j", task="base", pair="7a240", reason="band stop: left"),
               dict(event="task-done", t=4, job="j", task="other", rc=0)]
    rows = replay_rows(records, boundary=10)
    assert {(r["task"], r["outcome"], r["state"]) for r in rows} == {
        ("base", "stopped-early", "cancelled"), ("other", "done", "done")}
