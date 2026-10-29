import csv
import json
from pathlib import Path
import tempfile
import unittest

import sleep_deadband as study


class ReaderTests(unittest.TestCase):
    def test_eggs_keep_a_founded_lineage_alive(self):
        initial = {"founders_test": "2", "founders_absent": "0"}
        final = {"founders_test": "0", "eggs_test": "1", "gestating_test": "0"}
        self.assertEqual(study.extinct(initial, final), [])
        final["eggs_test"] = "0"
        self.assertEqual(study.extinct(initial, final), ["test"])

    def test_reader_excludes_load_boundary_deaths_and_startup_timing(self):
        with tempfile.TemporaryDirectory() as directory:
            out = Path(directory)
            for stage, start in (("early", 0), ("later", 3)):
                root = out / stage / "base/s1"
                (root / "vitals").mkdir(parents=True)
                data = [dict(sim_min=start + n, total_water_m3=10 + start + n,
                             lake_m2=5 + n, water_ledger_error_m3=-0.25, residual=0.5,
                             tick_ms=90 if n == 1 else 7, table_head_m=3 + start + n,
                             water_sky_error_m3=-0.125,
                             fauna_deaths=start + n, founders_test=2, stands_test=4)
                        for n in range(4)]
                study.write_csv(root / "census.csv", data)
                (root / "err.log").write_text("".join(
                    f"phases: min={start+n} water={100 if n == 1 else 2}\n" for n in range(1, 4)))
                study.enrich(root)
                study.write_csv(root / "vitals/life.csv", [
                    dict(lineage="test", cause="starved", died_minute=start),
                    dict(lineage="test", cause="fell", died_minute=start + 2),
                    dict(lineage="test", cause="", died_minute=""),
                ])
            study.summarize(out, ["early", "later"], {})
            result = json.loads((out / "summary.json").read_text())["per_seed"][0]
            self.assertEqual(result["water_ms_per_tick"], 2)
            self.assertEqual(result["tick_ms_per_tick"], 7)
            self.assertEqual(result["table_head_m_drift"], 6)
            self.assertEqual(result["water_sky_error_m3_min"], -0.125)
            self.assertEqual(result["total_water_drift_m3"], 6)
            self.assertEqual(result["water_ledger_error_max_abs_m3"], 0.25)
            deaths = study.rows(out / "deaths-by-cause.csv")
            self.assertEqual([(r["cause"], r["deaths"]) for r in deaths], [("fell", "2")])


if __name__ == "__main__":
    unittest.main()
