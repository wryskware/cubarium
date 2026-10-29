"""Requirement-driven fork examples; all numbers are authored, no simulations."""
import json
from pathlib import Path
import tempfile

import pytest

import fork_read as reader
from forkfixture import census, life, manifest, vitals


@pytest.fixture
def root():
    with tempfile.TemporaryDirectory(prefix=".fork-read-test-", dir=Path(__file__).resolve().parents[3]) as path:
        yield Path(path)


@pytest.fixture
def paired(root):
    # Same seed at different ages, and different seeds at the same age.
    saves = {"7a240": dict(age=240, minute=247), "8a240": dict(age=240, minute=247),
             "7a720": dict(age=720, minute=733), "8a720": dict(age=720, minute=733),
             "9a240": dict(age=240, minute=247), "9a720": dict(age=720, minute=733)}
    manifest(root, saves)
    for unit, base, tip in (("7a240", 10, 14), ("8a240", 40, 30), ("7a720", 80, 100), ("8a720", 200, 190)):
        fork = saves[unit]["minute"]
        for arm, value in (("main", base), ("tip", tip)):
            end = fork + (30 if (unit, arm) == ("8a720", "tip") else 60)
            census(root / "early" / arm / f"s{unit}", [(60, 999), (fork, 50), (fork + 30, value), (end, value)])
    census(root / "early/main/s9a240", [(247, 10), (307, 12)])
    census(root / "early/tip/s9a720", [(733, 10), (793, 14)])
    return root


def report(root):
    return reader.read(root, band_path=root / "no-band.json", patterns=["founders_bellwing"])


def test_pair_identity_preserves_seed_and_age(paired):
    _, data = report(paired)
    assert set(data["pairs"]) == {"7a240", "8a240", "7a720", "8a720"}
    last = data["horizons"]["last"]["founders_bellwing"]
    assert {unit: (cell["base"], cell["tip"]) for unit, cell in last.items()} == {
        "7a240": (10, 14), "8a240": (40, 30), "7a720": (80, 100), "8a720": (200, 190)}


def test_signed_deltas_use_fork_relative_horizons_and_partial_last(paired):
    _, data = report(paired)
    cells = data["horizons"]["+1 h"]["founders_bellwing"]
    for unit, minute, absolute, relative in (("7a240", 307, 4, .4), ("8a240", 307, -10, -.25),
                                            ("7a720", 793, 20, .25)):
        assert cells[unit]["minute"] == minute
        assert cells[unit]["abs"] == absolute
        assert cells[unit]["rel"] == pytest.approx(relative)
    assert cells["8a720"] is None
    last = data["horizons"]["last"]["founders_bellwing"]["8a720"]
    assert (last["minute"], last["abs"], last["rel"]) == (763, -10, -.05)


def test_partial_report_names_units_missing_either_arm(paired):
    text, _ = report(paired)
    absent = [unit for unit in ("9a240", "9a720") if unit not in text]
    assert not absent, f"missing units silently omitted: {absent}"


def test_resume_rates_discard_abandoned_events_and_deduplicate_survivors(root):
    manifest(root, {"7a240": dict(age=240, minute=240)})
    for arm in ("main", "tip"):
        early = root / "early" / arm / "s7a240"
        census(early, [(240, 8), (300, 8)])
        if arm == "main":
            vitals(early, [(m, "bellwing", 8, 4, 1) for m in (240, 260, 300)], [(1, 240)])
            life(early, [(10, "bellwing", "born", 250, "", "", 1),
                         (20, "bellwing", "observed", 230, 260, "age", 1)])
            continue
        continuation = root / "continuation" / arm / "s7a240"
        census(continuation, [(280, 8), (300, 8)])
        vitals(early, [(240, "bellwing", 8, 4, 1), (260, "bellwing", 8, 4, 1),
                       (275, "bellwing", 80, 40, 1), (270, "bellwing", 8, 4, 2),
                       (280, "bellwing", 8, 4, 2)], [(1, 240), (2, 270)])
        vitals(continuation, [(m, "bellwing", 8, 4, 1) for m in (280, 300)], [(1, 280)])
        life(early, [(10, "bellwing", "born", 250, "", "", 1),
                     (20, "bellwing", "observed", 230, 260, "age", 1),
                     (98, "bellwing", "born", 270, 272, "age", 1),
                     (99, "bellwing", "born", 275, 278, "age", 1),
                     (10, "bellwing", "observed", 250, "", "", 2),
                     (11, "bellwing", "born", 270, "", "", 2)])
        life(continuation, [(10, "bellwing", "observed", 250, "", "", 1),
                            (11, "bellwing", "observed", 270, "", "", 1),
                            (12, "bellwing", "born", 290, "", "", 1),
                            (21, "bellwing", "observed", 230, 290, "age", 1),
                            (30, "bellwing", "observed", 240, "", "", 1),
                            (31, "bellwing", "born", 301, 302, "age", 1)])
    _, data = reader.read(root, band_path=root / "no-band.json")
    cells = data["horizons"]["+1 h"]
    # Exactly one hour: four adult-hours and eight body-hours in each arm.
    for name, base, tip in (("births_per_adult_h_bellwing", 1 / 4, 3 / 4),
                            ("deaths_per_body_h_bellwing", 1 / 8, 2 / 8),
                            ("deaths_age_per_body_h_bellwing", 1 / 8, 2 / 8)):
        cell = cells[name]["7a240"]
        assert cell["base"] == base
        assert cell["tip"] == tip
        assert cell["abs"] == tip - base


def test_band_estimator_separates_age_horizon_and_records_source(root):
    manifest(root, {u: dict(age=a, minute=a) for u, a in (("1a240", 240), ("2a240", 240), ("1a720", 720))})
    for unit, fork, base, tip1, tip2 in (("1a240", 240, 10, 12, 14), ("2a240", 240, 20, 16, 8),
                                      ("1a720", 720, 40, 48, 48)):
        census(root / "early/main" / f"s{unit}", [(fork, base), (fork + 60, base), (fork + 120, base)])
        census(root / "early/tip" / f"s{unit}", [(fork, base), (fork + 60, tip1), (fork + 120, tip2)])
    out = root / "band.json"
    assert reader.main(["band", str(root), "--out", str(out)]) == 0
    band = json.loads(out.read_text())
    assert band["source_job"] == root.name
    assert band["pair_count"] == dict(total=3, complete=0, partial=3)
    for age, horizon, sigma_abs, sigma_rel, n in ((240, 60, 3.75, .25, 2),
                                                 (240, 120, 10, .625, 2), (720, 60, 10, .25, 1)):
        cell = band["bands"][str(age)][str(horizon)]["founders_bellwing"]
        assert (cell["sigma_abs"], cell["sigma_rel"], cell["n"], cell["n_rel"]) == (sigma_abs, sigma_rel, n, n)
    assert reader.pairs_needed(.25, .2) == 7  # ceil((2 * .25 / .2) ** 2)
    assert reader.pairs_needed(.625, .2) == 40


def test_zero_noise_has_no_defined_pair_requirement():
    assert reader.pairs_needed(None, .2) is None
    assert reader.pairs_needed(0, .2) is None
