"""Hand-worked census and vitals observations for the rate probe."""

import csv
import io
import json
import os
import tempfile
import unittest
from contextlib import redirect_stdout
from pathlib import Path
from unittest.mock import patch

from rate_probe import KEY, summarize, worker, write_table


def write_csv(path, rows):
    path.parent.mkdir(parents=True, exist_ok=True)
    with path.open("w", newline="") as stream:
        writer = csv.DictWriter(stream, rows[0].keys())
        writer.writeheader()
        writer.writerows(rows)


class RateProbeTests(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.root = Path(temporary.name)

    def fixture(self, fed):
        census, vitals = [], []
        for elapsed in range(61):
            minute = 60 + elapsed
            stocks = dict(sim_min=minute, standing_foliage=9, edible_foliage=5, body_frondgrazer=2)
            for key in KEY.values():
                stocks["founders_" + key] = int(key == "frondgrazer")
                stocks["eggs_" + key] = 0
            stocks["larva_mass"] = 0
            census.append(stocks)
            # Minute 60 is a boundary, deliberately with misleading transactions.
            intake = 999 if not elapsed else (8 if elapsed <= 12 else 4 if elapsed <= 24 else 2)
            vitals.append(dict(minute=minute, lineage="frondgrazer", n=1,
                               intake_organic=intake if fed else 0,
                               upkeep_organic=3 if elapsed else 999, motor_organic=int(elapsed > 0),
                               body_s=60, awake_body_s=60 if fed else 0,
                               eating_n=int(fed), emergency_n=0, stomach_fill_mean=0,
                               fullness_p50=0.05, feeding_share=0, moving_share=0.5, hunting_share=0))
        write_csv(self.root / "census.csv", census)
        write_csv(self.root / "vitals/vitals.csv", vitals)
        return summarize(self.root, "grown", ("frondgrazer",), 60, 60, {"frondgrazer": 1})

    def test_ratios_and_window_boundaries(self):
        rows = self.fixture(fed=True)
        row = rows[0]
        # Intake is 12*8 + 12*4 + 36*2 = 216 kg; spend is 60*4 = 240 kg.
        self.assertAlmostEqual(row["ratio"], 0.9)
        self.assertEqual(row["flag"], "LOW")
        self.assertEqual((row["ratio_0_12"], row["ratio_12_24"], row["ratio_24_60"]), (2, 1, 0.5))
        self.assertEqual((row["flag_0_12"], row["flag_12_24"], row["flag_24_60"]), ("", "", "LOW"))
        table = io.StringIO()
        with redirect_stdout(table):
            write_table(self.root, rows)
        self.assertIn("0-12 2, 12-24 1, 24-60 0.5!", table.getvalue())

    def test_overrides_and_growth_age_reach_every_grazer_scene(self):
        calls = []
        settings = ["flora.springturf.founder_cap=10", "fauna.founders.frondgrazer.founding_count=4"]

        def record(binary, folder, slot, threads, argv):
            calls.append((binary, folder, argv))
            folder.mkdir(parents=True, exist_ok=True)
            if binary == "census" and "vitals=" in " ".join(argv):
                (folder / "vitals").mkdir()
                (folder / "vitals/meta.json").write_text('{"git_commit":"abc"}')
                (folder / "params.toml").write_text(
                    "[fauna]\nfounders = [" + ",".join("{ core = { reserve_cap = 1 } }" for _ in KEY) + "]")
            return 0.0

        with patch("rate_probe.simulate", side_effect=record), patch("rate_probe.census_rows", return_value=[]), \
                patch("rate_probe.validate") as validate, patch("rate_probe.summarize", return_value=[]) as summary, \
                patch("rate_probe.write_table"), patch.dict(os.environ), redirect_stdout(io.StringIO()):
            worker(self.root, "preset.toml", "test", "census", "founder", "abc", 3, 24, 1, 1,
                   120, json.dumps(settings), 1)
        self.assertEqual(len(calls), 6)  # founding, plants, two fresh and two grown
        for _, _, argv in calls:
            self.assertEqual([arg for arg in argv if arg in ["set=" + s for s in settings]],
                             ["set=" + s for s in settings])
        self.assertEqual(next(argv[0] for _, folder, argv in calls if folder.name == "plants"), "2.0")
        validate.assert_called_once_with([], (), 0, 120)
        self.assertEqual(sorted((call.args[1], call.args[3], call.args[4]) for call in summary.call_args_list),
                         [("fresh", 0, 60)] * 2 + [("grown", 120, 60)] * 2)

    def test_zero_intake_has_a_reason_instead_of_a_flag(self):
        rows = self.fixture(fed=False)
        row = rows[0]
        self.assertIsNone(row["ratio"])
        self.assertEqual(row["flag"], "NO READING")
        self.assertEqual(row["no_reading_reason"], "asleep")
        self.assertEqual(row["no_reading_reason_24_60"], "asleep")
        table = io.StringIO()
        with redirect_stdout(table):
            write_table(self.root, rows)
        self.assertIn("no reading (asleep)", table.getvalue())
        self.assertNotIn("0!", table.getvalue())


if __name__ == "__main__":
    unittest.main()
