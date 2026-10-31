"""Explicit event inputs exercise quantiles, rate denominators and picture gaps."""
import importlib.util
import json
from pathlib import Path
import tempfile
import unittest

spec = importlib.util.spec_from_file_location('render_bench_driver', Path(__file__).with_name('driver.py'))
driver = importlib.util.module_from_spec(spec)
spec.loader.exec_module(driver)

class SummaryTest(unittest.TestCase):
    def test_individual_events_and_cumulative_tick(self):
        with tempfile.TemporaryDirectory() as temp:
            out = Path(temp)
            start = dict(tick=9, rain='clear', rain_mm_per_h=0.0, event=None)
            end = dict(tick=50, rain='shower', rain_mm_per_h=4.5, event='shower')
            (out / 'windows.json').write_text(json.dumps({'flood_m3': 1, 'windows': [dict(name='example', start_ms=1000, end_ms=3000, wall_start=100, wall_end=102, command='weather clear', weather_start=start, weather_end=end)]}))
            rows = [dict(t_ms=900, tick=10, session_stepped=2, feed_updates=1, step_ms=1, feed_ms=2, passes={}), dict(t_ms=1500, tick=12, session_stepped=4, feed_updates=2, free_uploads=1, free_frames=4, adoptions=3, installed_chunks=7, step_ms=3, feed_ms=4, pass_free_n=2, passes={'free_primary': 6})]
            (out / 'frames.jsonl').write_text('\n'.join(json.dumps(r) for r in rows))
            events = [dict(event=k, ms=ms, wall_s=t) for k,ms,t in [('pack',2,100.1),('pack',8,100.2),('present',3,100.3),('present',7,100.4),('upload',0,100.5)]]
            events[0]['phases'] = {'stands': 1.0, 'compose': 4.0}
            events[1]['phases'] = {'stands': 3.0}
            (out / 'game.log').write_text('\n'.join('RENDER_METER '+json.dumps(e) for e in events))
            driver.summary(out)
            result = json.loads((out / 'summary.json').read_text())
            self.assertEqual(result['flood_m3'], 1)
            self.assertNotIn('rain_m3', result)
            row = result['windows'][0]
            # The weather is carried through as recorded, so a natural event that began
            # inside a 'dry' window shows in its end sample.
            self.assertEqual(row['command'], 'weather clear')
            self.assertEqual(row['weather_start'], start)
            self.assertEqual(row['weather_end'], end)
            self.assertEqual(row['world_pictures_s'], 0.5)
            self.assertEqual(row['camera_pictures_s'], 2)
            self.assertEqual(row['sim_ticks_s'], 1)
            self.assertEqual(row['step_ms'], 5)
            self.assertEqual(row['feed_ms'], 6)
            self.assertEqual(row['pack_ms_p50'], 5)
            self.assertEqual(row['pack_ms_max'], 8)
            self.assertEqual(row['presenter_wait_ms_mean'], 5)
            self.assertEqual(row['longest_world_picture_gap_s'], 1.5)
            self.assertEqual(row['gpu_pass_ms']['free_primary'], 6)
            # Packets adopted are world versions shown: 3 in 2 s.
            self.assertEqual(row['world_versions_s'], 1.5)
            self.assertEqual(row['installed_chunks'], 7)
            # Per-phase medians over the window's packs; a pack without a phase counts 0.
            self.assertEqual(row['pack_phases_ms_p50'], {'compose': 2.0, 'stands': 2.0})

if __name__ == '__main__':
    unittest.main()
