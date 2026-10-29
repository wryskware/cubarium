"""The paired fork reader (scripts/studies/fork_read.py) on tiny hand-built job folders.

Expected numbers are worked by hand from the fixture below, not taken from the reader's output.
"""
import json
from pathlib import Path
import tempfile
import unittest

import fork_read
import forkfixture as fx

FORK = 100
VH = "chorister"  # the Veilhound's code identifier, as the census and life files spell it


def base_run(job):
    """main, unit 1a240, forked at m100; its continuation resumed once (segment 2 from m140)."""
    early, cont = Path(job) / "early/main/s1a240", Path(job) / "continuation/main/s1a240"
    fx.census(early, [(m, 40, 4) for m in range(100, 106)], ("founders_bellwing", f"founders_{VH}"))
    fx.census(cont, [(m, 40, 4) for m in range(105, 231)], ("founders_bellwing", f"founders_{VH}"))
    fx.vitals(early, [(m, "bellwing", 10, 5, 1) for m in range(100, 106)], [(1, 100)])
    # Segment 1 ran to m155, then the run resumed from its m140 checkpoint: m140-155 of segment 1
    # are an abandoned timeline (10x the bodies, so using them would show).
    rows = [(m, "bellwing", 10, 5, 1) for m in range(105, 140)]
    rows += [(m, "bellwing", 100, 50, 1) for m in range(140, 156)]
    rows += [(m, "bellwing", 10, 5, 2) for m in range(140, 231)]
    fx.vitals(cont, rows, [(1, 105), (2, 140)])
    fx.life(early, [("D", "bellwing", "born", 103, "", "", 1)])
    fx.life(cont, [
        ("D", "bellwing", "observed", 103, "", "", 2),     # born in the early stage, seen again
        ("A", "bellwing", "born", 120, "", "", 1),         # born before the resume ...
        ("A", "bellwing", "observed", 120, "", "", 2),     # ... and seen again after it
        ("B", "bellwing", "born", 145, "", "", 1),         # abandoned timeline: never happened
        ("C", "bellwing", "born", 146, "", "", 2),
        ("E", "bellwing", "observed", 0, 130, f"killed_by_{VH}", 1),
        ("F", "bellwing", "observed", 0, 145, "starved", 1),  # abandoned timeline
    ])


def tip_run(job):
    early, cont = Path(job) / "early/tip/s1a240", Path(job) / "continuation/tip/s1a240"

    def bellwing(m):
        return 40 if m < 150 else 50 if m < 200 else 30

    fx.census(early, [(m, bellwing(m), 4) for m in range(100, 106)], ("founders_bellwing", f"founders_{VH}"))
    fx.census(cont, [(m, bellwing(m), 4) for m in range(105, 231)], ("founders_bellwing", f"founders_{VH}"))
    fx.vitals(early, [(m, "bellwing", 10, 5, 1) for m in range(100, 106)], [(1, 100)])
    fx.vitals(cont, [(m, "bellwing", 10, 5, 1) for m in range(105, 231)], [(1, 105)])
    fx.life(early, [])
    fx.life(cont, [(f"a{m}", "bellwing", "born", m, "", "", 1) for m in (110, 120, 130, 150)] + [
        ("x", "bellwing", "observed", 0, 130, "starved", 1),
        ("y", "bellwing", "observed", 0, 150, f"killed_by_{VH}", 1)])


class ForkReadTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.job = Path(self.temp.name) / "job"
        fx.manifest(self.job, {"1a240": dict(seed=1, age=240, minute=FORK)})
        base_run(self.job)
        tip_run(self.job)

    def tearDown(self):
        self.temp.cleanup()

    def pair(self):
        (base, tip), found, _ = fork_read.pairs(self.job)
        self.assertEqual((base, tip), ("main", "tip"))
        self.assertEqual(len(found), 1)
        return found[0]

    def test_census_deltas_at_horizons_and_last_common_minute(self):
        pair = self.pair()
        self.assertEqual(pair.last(), 230)
        one = pair.delta("founders_bellwing", FORK + 60)
        self.assertEqual((one["base"], one["tip"], one["abs"]), (40, 50, 10))
        self.assertAlmostEqual(one["rel"], 0.25)
        two = pair.delta("founders_bellwing", FORK + 120)
        self.assertEqual(two["abs"], -10)
        self.assertAlmostEqual(two["rel"], -0.25)
        self.assertIsNone(pair.delta("founders_bellwing", FORK + 180))  # neither arm reached m280
        self.assertEqual(pair.delta("founders_veilhound", FORK + 60)["abs"], 0)

    def test_rates_count_each_event_once_across_resumes(self):
        pair = self.pair()
        # Base: births D(103), A(120), C(146) = 3 (A not twice, B abandoned) over 60 min x 5 adults = 5 adult-h.
        births = pair.delta("births_per_adult_h_bellwing", FORK + 60)
        self.assertAlmostEqual(births["base"], 3 / 5)
        self.assertAlmostEqual(births["tip"], 4 / 5)
        self.assertAlmostEqual(births["abs"], 0.2)
        self.assertAlmostEqual(births["rel"], 1 / 3)
        # Deaths over 10 bodies x 1 h: base E only (F abandoned); tip x and y.
        deaths = pair.delta("deaths_per_body_h_bellwing", FORK + 60)
        self.assertAlmostEqual(deaths["base"], 0.1)
        self.assertAlmostEqual(deaths["tip"], 0.2)
        self.assertAlmostEqual(deaths["rel"], 1.0)
        starved = pair.delta("deaths_starved_per_body_h_bellwing", FORK + 60)
        self.assertAlmostEqual(starved["base"], 0.0)
        self.assertAlmostEqual(starved["abs"], 0.1)
        self.assertIsNone(starved["rel"])
        killed = pair.delta("deaths_killed_by_veilhound_per_body_h_bellwing", FORK + 60)
        self.assertAlmostEqual(killed["abs"], 0.0)

    def test_a_resume_still_short_of_its_abandoned_rows_reads_only_to_the_resumed_minute(self):
        cont = self.job / "continuation/main/s1a240"
        rows = [(m, "bellwing", 10, 5, 1) for m in range(105, 156)] + [(m, "bellwing", 10, 5, 2) for m in range(140, 146)]
        fx.vitals(cont, rows, [(1, 105), (2, 140)])
        run = fork_read.Run([self.job / "early/main/s1a240", cont])
        self.assertEqual(run.events()["last"], 145)
        self.assertIsNone(run.rates(FORK, 150))

    def test_report_names_the_veilhound_and_flags_cells_outside_the_band(self):
        band = Path(self.temp.name) / "band.json"
        cell = lambda s: dict(sigma_rel=s, sigma_abs=s * 40, n=3, n_rel=3)  # noqa: E731
        band.write_text(json.dumps(dict(source_job="aa", pair_count=dict(complete=3, partial=0), bands={
            "240": {"60": {"founders_bellwing": cell(0.1)}, "120": {"founders_bellwing": cell(0.2)}}})))
        text, data = fork_read.read(self.job, band, k=2)
        self.assertNotIn(VH, text)
        self.assertIn("founders_veilhound", text)
        cells = data["horizons"]
        self.assertTrue(cells["+1 h"]["founders_bellwing"]["1a240"]["out"])    # 25 % > 2 x 10 %
        self.assertFalse(cells["+2 h"]["founders_bellwing"]["1a240"]["out"])   # 25 % < 2 x 20 %
        self.assertEqual(data["left"], [dict(horizon="+1 h", readout="founders_bellwing", pair="1a240")])
        self.assertIn("10%/1", text)  # pairs for a 20 % change: (2 x 0.1 / 0.2)^2 = 1
        self.assertIn("20%/4", text)  # (2 x 0.2 / 0.2)^2 = 4


class BandTests(unittest.TestCase):
    def test_sigma_is_1_25_mean_abs_paired_difference(self):
        with tempfile.TemporaryDirectory() as temp:
            job = Path(temp)
            fx.manifest(job, {u: dict(seed=s, age=240, minute=FORK) for u, s in (("1a240", 1), ("2a240", 2))},
                        arms=("t3", "t4"))
            for unit, tip in (("1a240", 110), ("2a240", 70)):
                fx.census(job / "continuation/t3" / f"s{unit}", [(m, 100) for m in range(100, 161)])
                fx.census(job / "continuation/t4" / f"s{unit}", [(m, 100 if m < 150 else tip) for m in range(100, 161)])
            band = fork_read.measure_band(job)
            cell = band["bands"]["240"]["60"]["founders_bellwing"]
            self.assertAlmostEqual(cell["sigma_rel"], 1.25 * (0.1 + 0.3) / 2)
            self.assertAlmostEqual(cell["sigma_abs"], 1.25 * (10 + 30) / 2)
            self.assertEqual(cell["n"], 2)
            self.assertEqual(fork_read.pairs_needed(cell["sigma_rel"]), 7)  # (2 x 0.25 / 0.2)^2 = 6.25
            self.assertEqual(band["pair_count"], dict(complete=0, partial=2, total=2))
            self.assertNotIn("120", [h for h, cells in band["bands"]["240"].items() if cells])


if __name__ == "__main__":
    unittest.main()
