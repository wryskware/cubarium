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

from rate_probe import FOODS, KEY, summarize, worker, write_table


def write_csv(path, rows):
    path.parent.mkdir(parents=True, exist_ok=True)
    with path.open("w", newline="") as stream:
        writer = csv.DictWriter(stream, rows[0].keys())
        writer.writeheader()
        writer.writerows(rows)


def write_drift(folder, start, end, *lineages):
    (folder / f"drift-{end}.json").write_text(json.dumps(dict(
        clipped=False, from_minute=start, to_minute=start + end, lineages=lineages)))


class RateProbeTests(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.root = Path(temporary.name)

    def fixture(self, fed):
        census, vitals = [], []
        for elapsed in range(61):
            minute = 60 + elapsed
            n = 2 if elapsed < 18 else 1
            stocks = dict(sim_min=minute, standing_foliage=9, edible_foliage=5, body_frondgrazer=2)
            for key in KEY.values():
                stocks["founders_" + key] = n if key == "frondgrazer" else 0
                stocks["eggs_" + key] = 0
            stocks["larva_mass"] = 0
            census.append(stocks)
            # Minute 60 is a boundary, deliberately with misleading transactions.
            intake = 999 if not elapsed else (8 if elapsed <= 12 else 4 if elapsed <= 24 else 2)
            # At minute 78, assimilation pays the full spend and a death loses 10 kg.
            # The opening cohort had 2 body-minutes, so its stock rate is -300 kg/body-hour.
            vitals.append(dict(minute=minute, lineage="frondgrazer", n=n,
                               intake_organic=intake if fed else 0,
                               upkeep_organic=3 if elapsed else 999, motor_organic=int(elapsed > 0),
                               body_s=120 if elapsed < 18 else 90 if elapsed == 18 else 60,
                               awake_body_s=60 if fed else 0,
                               eating_n=int(fed), emergency_n=0, stomach_fill_mean=0,
                               fullness_p50=0.05, feeding_share=0, moving_share=0.5, hunting_share=0,
                               cohort_energy_change=-300 if elapsed == 18 and fed else ""))
        write_csv(self.root / "census.csv", census)
        write_csv(self.root / "vitals/vitals.csv", vitals)
        for end, assimilated in ((12, 60), (24, 108), (60, 144)):
            write_drift(self.root, 60, end, dict(lineage="frondgrazer", upkeep=end * 3, motor=end,
                                                assimilated=assimilated if fed else 0,
                                                deaths={"starved": int(end >= 18)}))
        founder = dict(core=dict(reserve_cap=1), diet=["foliage"], yield_by_food=[0.75] * len(FOODS))
        return summarize(self.root, "grown", ("frondgrazer",), 60, 60, {"frondgrazer": founder})

    def test_ratios_and_window_boundaries(self):
        rows = self.fixture(fed=True)
        row = rows[0]
        # Digested is 12*5 + 12*4 + 36*1 = 144 kg. Swallowed is 12*8 + 12*4 + 36*2 = 216 kg.
        # Spend is 60*4 = 240 kg. The death leaves window 12-24 at exactly 48/48.
        self.assertEqual((row["start_n"], row["end_n"]), (2, 1))
        self.assertAlmostEqual(row["digested_ratio"], 0.6)
        self.assertAlmostEqual(row["swallowed_ratio"], 0.9)
        self.assertAlmostEqual(row["swallowed_break_even"], 4 / 3)
        self.assertAlmostEqual(row["net"], -1.6)
        self.assertEqual(row["flag"], "LOW")
        self.assertEqual((row["digested_ratio_0_12"], row["digested_ratio_12_24"],
                          row["digested_ratio_24_60"], row["digested_ratio_0_24"]), (1.25, 1, 0.25, 1.125))
        self.assertEqual((row["swallowed_ratio_0_12"], row["swallowed_ratio_12_24"],
                          row["swallowed_ratio_24_60"]), (2, 1, 0.5))
        self.assertEqual((row["flag_0_12"], row["flag_12_24"], row["flag_24_60"]), ("", "", "LOW"))
        table = io.StringIO()
        with redirect_stdout(table):
            write_table(self.root, rows)
        self.assertIn("0-12 1.25, 12-24 1, 24-60 0.25!", table.getvalue())

    def test_mixed_diet_hunt_uses_actual_assimilation(self):
        census, vitals = [], []
        for minute in (0, 1):
            stocks = dict(sim_min=minute, standing_foliage=9, body_seedporter=2, body_littershredder=2,
                          lantern_fruit=4, vine_fruit=0, nut_standing=0, litter=5, larva_mass=0,
                          kills_seedporter_littershredder=minute, hits_seedporter=minute,
                          strikes_seedporter=minute, carrion_eaten_seedporter=4 * minute, carrion=0)
            for key in KEY.values():
                stocks["founders_" + key] = int(key == "seedporter" or key == "littershredder" and not minute)
                stocks["eggs_" + key] = 0
            census.append(stocks)
            for name in ("seedporter", "littershredder"):
                # The seedporter swallowed 4 kg fruit and 4 kg prey. It placed 1 kg
                # from each food this minute. The prey swallowed 1 kg before dying.
                hunter = name == "seedporter"
                vitals.append(dict(minute=minute, lineage=name, n=int(hunter or not minute),
                                   intake_organic=(8 if hunter else 1) * minute, upkeep_organic=2 * minute,
                                   motor_organic=minute, body_s=60 if hunter else 30, awake_body_s=30,
                                   eating_n=minute, emergency_n=0, stomach_fill_mean=0,
                                   fullness_p50=0.05, feeding_share=0, moving_share=0.5, hunting_share=0.5))
        write_csv(self.root / "census.csv", census)
        write_csv(self.root / "vitals/vitals.csv", vitals)
        write_drift(self.root, 0, 1, dict(lineage="seedporter", upkeep=2, motor=1, assimilated=2),
                    dict(lineage="littershredder", upkeep=2, motor=1, assimilated=0, deaths={"killed": 1}))
        founders = {
            "seedporter": dict(core=dict(reserve_cap=1), diet=["fruit", "carrion"],
                               yield_by_food=[0.75 if food == "carrion" else 0.25 for food in FOODS]),
            "littershredder": dict(core=dict(reserve_cap=1), diet=["litter"], yield_by_food=[0.5] * len(FOODS)),
        }
        rows = summarize(self.root, "seedporter+littershredder", tuple(founders), 0, 1, founders)
        hunter, prey = rows
        self.assertAlmostEqual(hunter["digested_ratio"], 2 / 3)
        self.assertAlmostEqual(hunter["swallowed_ratio"], 8 / 3)
        self.assertIsNone(hunter["swallowed_break_even"])
        self.assertEqual(hunter["flag"], "LOW")
        self.assertEqual(hunter["kills"], 1)
        self.assertIsNone(prey["digested_ratio"])
        self.assertAlmostEqual(prey["swallowed_ratio"], 1 / 3)
        self.assertEqual(prey["flag"], "NO READING")
        self.assertEqual(prey["no_reading_reason"], "food swallowed but none assimilated")
        table = io.StringIO()
        with redirect_stdout(table):
            write_table(self.root, rows)
        self.assertIn("first kill by minute 1, 60 kills/h, digested/spend 0.667", table.getvalue())

    def test_overrides_and_growth_age_reach_every_grazer_scene(self):
        calls = []
        settings = ["flora.springturf.founder_cap=10", "fauna.founders.frondgrazer.founding_count=4"]
        world = "world.day.length_min=15"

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
                   120, json.dumps(settings + [world]), 1)
        self.assertEqual(len(calls), 14)  # founding, plants, and three runs per fresh/grown grazer
        for binary, _, argv in calls:
            self.assertEqual([arg for arg in argv if arg in ["set=" + s for s in settings]],
                             ["set=" + s for s in settings])
            self.assertEqual("set=" + world in argv, binary == "founder")
        drift_windows = sorted(arg for _, _, argv in calls for arg in argv if arg.startswith("drift="))
        self.assertEqual(drift_windows, sorted([f"drift={start}:{start + end}"
                                               for start in (0, 120) for end in (12, 24, 60)] * 2))
        for _, folder, argv in calls:
            if folder.name.startswith("prefix-"):
                self.assertIn(f"load={folder.parent}/start", argv)
                self.assertIn(f"edit={folder.parent}/edit.toml", argv)
        self.assertEqual(next(argv[0] for _, folder, argv in calls if folder.name == "plants"), "2.0")
        validate.assert_called_once_with([], (), 0, 120)
        self.assertEqual(sorted((call.args[1], call.args[3], call.args[4]) for call in summary.call_args_list),
                         [("fresh", 0, 60)] * 2 + [("grown", 120, 60)] * 2)

    def test_zero_intake_has_a_reason_instead_of_a_flag(self):
        rows = self.fixture(fed=False)
        row = rows[0]
        self.assertIsNone(row["digested_ratio"])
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
