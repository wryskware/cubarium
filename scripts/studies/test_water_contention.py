import json
from pathlib import Path
import tempfile
import unittest

import water_contention as study


class ContentionTests(unittest.TestCase):
    def fixture(self, out, gain, missing=False):
        for arm, bio in (('base1', 44), ('split', 46 - gain), ('base2', 48)):
            root = out / 's7' / arm
            root.mkdir(parents=True)
            split = '2:12' if arm == 'split' else '12:12'
            end = 111 if missing and arm == 'split' else 112
            (root / 'err.log').write_text(''.join(
                f'phases: min={minute} overlap=1 split={split} tick_ms={bio+3} '
                f'water=30 flora=4 fauna={999 if minute == 91 else bio-4}\n'
                for minute in range(91, end)))

    def test_brackets_host_drift_and_excludes_startup(self):
        with tempfile.TemporaryDirectory() as directory:
            out = Path(directory)
            self.fixture(out, gain=12)
            report = study.summarize(out, [7])
            row = report['per_seed'][0]
            self.assertEqual(row['bio_gain_ms'], 12)
            self.assertEqual(row['base_drift_ms'], 4)
            self.assertEqual(row['tick_gain_ms'], 12)
            self.assertIn('move water ideas up', report['interpretation'])
            self.assertEqual(json.loads((out / 'summary.json').read_text())['bio_gain_ms'], 12)

    def test_incomplete_window_is_refused(self):
        with tempfile.TemporaryDirectory() as directory:
            out = Path(directory)
            self.fixture(out, gain=2, missing=True)
            with self.assertRaisesRegex(ValueError, 'missing measured minutes'):
                study.summarize(out, [7])


if __name__ == '__main__':
    unittest.main()
