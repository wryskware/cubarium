"""Independent contracts for the capped artifact cache (Daemon.prune_artifacts, 2026-10-31 brief).

A real Daemon and sqlite store in a temp dir inside this checkout (Paths.ensure refuses tmpfs, so not
pytest's tmp_path under /tmp). The clock is a list the test moves; IO pressure is a fake PSI file named by
LABD_PSI_IO. Every cap, age and per-tick limit is an explicit tiny fixture value, never a default.
Nothing launches: no hosts, no step(), no tasks run.
"""

import json
from pathlib import Path
import tempfile

import pytest

from labkit.daemon import ACTIVE, Daemon, safe_key
from labkit.hosts import Inventory
from labkit.kinds import build
from labkit.kinds.command import Command
from labkit.store import TERMINAL, Paths

NOW = 1_000_000.0
HOUR = 3600.0
KB4 = 4000           # bytes per fixture file
OLD = NOW - 10 * HOUR  # well past the 1 h minimum age used below


def psi(path, full_avg60):
    path.write_text("some avg10=0.00 avg60=0.00 avg300=0.00 total=0\n"
                    f"full avg10=0.00 avg60={full_avg60:.2f} avg300=0.00 total=0\n")


@pytest.fixture
def lab(monkeypatch):
    temp = tempfile.TemporaryDirectory(prefix=".artifact-cap-indep-", dir=Path(__file__).resolve().parents[3])
    root = Path(temp.name)
    pressure = root / "psi-io"
    psi(pressure, 0.0)
    monkeypatch.setenv("LABD_PSI_IO", str(pressure))
    paths = Paths(root / "state", root / "cache", root / "runs", root / "hosts.toml", repo=root)
    clock = [NOW]
    made = []

    def daemon(**build_cfg):
        inv = Inventory(dict(build=dict(dict(artifact_min_age_h=1, artifact_prune_per_tick=100,
                                             janitor_io_full_max=20), **build_cfg), hosts={}))
        d = Daemon(paths, inv, kinds={"command": Command()}, clock=lambda: clock[0], log=lambda m: None)
        made.append(d)
        return d

    yield type("Lab", (), dict(root=root, paths=paths, clock=clock, daemon=staticmethod(daemon),
                               pressure=pressure))
    for d in made:
        d.pool.shutdown(wait=False)
        d.xfer.shutdown(wait=False)
        d.store.db.close()
    temp.cleanup()


def add(d, key, created, size=KB4, recipe=True, path=None, write=True):
    """An artifact row (+ file, recipe, and a providers row naming a finished builder job)."""
    path = Path(path) if path else d.paths.cache / "artifacts" / safe_key(key) / "out.bin"
    if write:
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(b"x" * size)
    d.store.x("INSERT INTO artifacts(key, path, sha256, meta, created) VALUES(?, ?, ?, ?, ?)",
              key, str(path), "0" * 64, "{}", created)
    if recipe:
        d.store.x("INSERT OR IGNORE INTO recipes(key, spec) VALUES(?, ?)", key, json.dumps(dict(provider="binary")))
    builder = "builder-" + safe_key(key)
    d.store.x("INSERT OR IGNORE INTO jobs(id, kind, state, spec, kstate, out, submitted) VALUES(?,?,?,?,?,?,?)",
              builder, "build", "done", json.dumps(dict(produces={key: "out.bin"})), "{}", "", created)
    d.store.x("INSERT OR REPLACE INTO providers(key, job) VALUES(?, ?)", key, builder)
    return path


def job(d, job_id, state, spec=None, kstate=None):
    d.store.x("INSERT INTO jobs(id, kind, state, spec, kstate, out, submitted) VALUES(?,?,?,?,?,?,?)",
              job_id, "command", state, json.dumps(spec or {}), json.dumps(kstate or {}), "", NOW)


def task(d, job_id, name, spec):
    d.store.x("INSERT INTO tasks(job, name, seq, state, spec) VALUES(?,?,?,?,?)",
              job_id, name, 0, "pending", json.dumps(spec))


def kept(d):
    return {r["key"] for r in d.store.q("SELECT key FROM artifacts")}


def gone_completely(d, key, path):
    """The pruned shape: file, artifacts row and providers row gone; the recipe stays."""
    return (not path.exists()
            and d.store.one("SELECT 1 FROM artifacts WHERE key=?", key) is None
            and d.store.one("SELECT 1 FROM providers WHERE key=?", key) is None
            and d.store.one("SELECT 1 FROM recipes WHERE key=?", key) is not None)


def test_total_equal_to_cap_keeps_all_and_the_row_that_passes_it_goes(lab):
    # Cap 8000 B, files 4000 B each. Two files total exactly the cap: "passes" means strictly above.
    d = lab.daemon(artifact_cache_gb=8e-6)
    a = add(d, "binary:a", OLD + 2)
    b = add(d, "binary:b", OLD + 1)
    d.prune_artifacts()
    assert kept(d) == {"binary:a", "binary:b"}
    assert a.exists() and b.exists()
    assert d.store.one("SELECT 1 FROM providers WHERE key='binary:b'") is not None, "nothing touched under cap"
    # A third, older file brings the newest-first total to 12000 > 8000: only that oldest one goes, and what
    # stays (8000 B) is within the cap.
    c = add(d, "binary:c", OLD)
    d.prune_artifacts()
    assert kept(d) == {"binary:a", "binary:b"}
    assert gone_completely(d, "binary:c", c)
    assert not c.parent.exists(), "its empty safe_key folder is removed"


def test_prunes_oldest_first_by_created_not_insertion_or_name(lab):
    # Rows inserted newest-first and with names sorting against age, so neither rowid nor key order
    # matches age. Cap = one file; four rows: the three oldest must go, the newest stays.
    d = lab.daemon(artifact_cache_gb=4e-6)
    paths = {k: add(d, k, OLD + age) for k, age in (("binary:a", 0), ("binary:z", 3), ("binary:m", 1),
                                                    ("binary:b", 2))}
    d.prune_artifacts()
    assert kept(d) == {"binary:z"}
    assert paths["binary:z"].exists()
    for key in ("binary:a", "binary:m", "binary:b"):
        assert gone_completely(d, key, paths[key]), key


def test_per_tick_limit_takes_the_oldest_each_call(lab):
    d = lab.daemon(artifact_cache_gb=1e-9, artifact_prune_per_tick=2)   # 1 B cap: every row is over it
    for i in range(5):
        add(d, f"binary:k{i}", OLD + i)   # k0 oldest ... k4 newest
    d.prune_artifacts()
    assert kept(d) == {"binary:k2", "binary:k3", "binary:k4"}
    d.prune_artifacts()
    assert kept(d) == {"binary:k4"}
    d.prune_artifacts()
    assert kept(d) == set()


def test_protected_rows_survive_and_terminal_jobs_protect_nothing(lab):
    d = lab.daemon(artifact_cache_gb=1e-9, artifact_min_age_h=1)   # every row is over the cap
    protected = {"binary:no-recipe", "binary:young", "binary:in-task"}
    add(d, "binary:no-recipe", OLD, recipe=False)
    add(d, "binary:young", NOW - HOUR + 1)          # 1 s short of the minimum age
    add(d, "binary:just-old-enough", NOW - HOUR)    # exactly the minimum age: "at least" -> eligible
    for i, state in enumerate(ACTIVE):
        spec_key, kstate_key = f"binary:spec-{state}", f"binary:kstate-{state}"
        protected |= {spec_key, kstate_key}
        add(d, spec_key, OLD + i)
        add(d, kstate_key, OLD + i)
        job(d, f"active-{state}", state, spec=dict(inputs=[spec_key]), kstate=dict(built=kstate_key))
    add(d, "binary:in-task", OLD)
    task(d, "active-running", "extra", dict(inputs=["binary:in-task"]))
    doomed = {"binary:just-old-enough", "binary:plain"}
    add(d, "binary:plain", OLD)
    for state in TERMINAL:
        key = f"binary:ended-{state}"
        doomed.add(key)
        add(d, key, OLD)
        job(d, f"ended-{state}", state, spec=dict(inputs=[key]), kstate=dict(built=key))
        task(d, f"ended-{state}", "run", dict(inputs=[key]))
    d.prune_artifacts()
    assert kept(d) == protected
    for key in doomed:
        assert d.store.one("SELECT 1 FROM providers WHERE key=?", key) is None, key


def test_folder_removed_only_when_empty_and_named_for_the_key(lab):
    d = lab.daemon(artifact_cache_gb=1e-9)
    odd = "binary:repo/with spaces:v1"               # safe_key rewrites '/', ':' and ' '
    own = add(d, odd, OLD)
    assert own.parent.name == safe_key(odd) != odd
    crowded = add(d, "binary:crowded", OLD)
    (crowded.parent / "neighbour").write_text("keep")
    shared = lab.paths.cache / "artifacts" / "shared"
    loose = add(d, "binary:loose", OLD, path=shared / "loose.bin")
    d.prune_artifacts()
    assert kept(d) == set()
    assert not own.parent.exists()
    assert not crowded.exists() and (crowded.parent / "neighbour").exists()
    assert not loose.exists() and shared.is_dir(), "an empty folder not named safe_key(key) stays"


def test_missing_file_counts_as_zero_and_is_still_pruned(lab):
    # Newest-first: A 4000, M missing (0), B 4000. Cap 6000: totals 4000, 4000, 8000 -> only B goes.
    d = lab.daemon(artifact_cache_gb=6e-6)
    add(d, "binary:a", OLD + 2)
    add(d, "binary:missing", OLD + 1, write=False)
    b = add(d, "binary:b", OLD)
    d.prune_artifacts()
    assert kept(d) == {"binary:a", "binary:missing"}
    assert gone_completely(d, "binary:b", b)
    # Over a 1 B cap the missing one is eligible like any other and goes without an error.
    d.inv.build["artifact_cache_gb"] = 1e-9
    d.prune_artifacts()
    assert kept(d) == set()
    assert d.store.one("SELECT 1 FROM providers WHERE key='binary:missing'") is None


def test_high_io_pressure_defers_every_delete(lab):
    d = lab.daemon(artifact_cache_gb=1e-9, janitor_io_full_max=30)
    path = add(d, "binary:a", OLD)
    psi(lab.pressure, 31.0)
    d.prune_artifacts()
    assert kept(d) == {"binary:a"} and path.exists()
    psi(lab.pressure, 29.0)
    d.prune_artifacts()
    assert kept(d) == set() and not path.exists()


def test_janitor_tick_prunes(lab):
    d = lab.daemon(artifact_cache_gb=1e-9)
    add(d, "binary:a", OLD)
    d.janitor()
    assert kept(d) == set()


def test_pruned_key_is_rebuilt_from_its_recipe_not_aborted(lab):
    d = lab.daemon(artifact_cache_gb=1e-9)
    repo = lab.root / "repo"
    repo.mkdir()
    key = build.source_key(d.ctx, str(repo), "c0ffee" * 6 + "abcd")   # writes the real source recipe
    add(d, key, OLD)                        # its providers row names a finished ("done") builder
    d.prune_artifacts()
    assert kept(d) == set()
    assert d.ensure_input(key, "consumer") is False, "missing input waits for a rebuild"
    provider = d.store.one("SELECT job FROM providers WHERE key=?", key)
    assert provider is not None and provider["job"] != "builder-" + safe_key(key)
    row = d.store.one("SELECT state, spec, parent FROM jobs WHERE id=?", provider["job"])
    assert row["state"] == "submitted" and row["parent"] == "consumer"
    assert key in json.loads(row["spec"]).get("produces", {})
