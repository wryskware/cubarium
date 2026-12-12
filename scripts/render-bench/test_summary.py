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
            for key in ('encoder_ms_p50', 'encoder_ms_mean', 'encoder_ms_max',
                        'producer_ms', 'post_ms', 'list_records', 'list_bytes',
                        'scrub_fixed_texels', 'plant_cell_count', 'rss_mib', 'vram_mib'):
                self.assertIsNone(row[key])
            self.assertEqual(row['encoder_phases_ms_p50'], {})
            # Per-phase medians over the window's packs; a pack without a phase counts 0.
            self.assertEqual(row['pack_phases_ms_p50'], {'compose': 2.0, 'stands': 2.0})

    def test_resident_feed_metrics_and_optional_samples(self):
        with tempfile.TemporaryDirectory() as temp:
            out = Path(temp)
            (out / 'windows.json').write_text(json.dumps({'flood_m3': 0, 'windows': [
                dict(name='feed', start_ms=1000, end_ms=3000, wall_start=100, wall_end=102,
                     command='', weather_start={}, weather_end={})]}))
            rows = [dict(t_ms=900, tick=10, producer_updates=2, producer_ms=4, post_updates=2, post_ms=1),
                    dict(t_ms=1500, tick=11, producer_updates=4, producer_ms=7, post_updates=4, post_ms=2,
                         pass_free_n=2, passes={'scatter': 2, 'compose': 4, 'expansion': 3, 'canopy': 1, 'glow': 5, 'emit': 6},
                         scrub_fixed_texels=3, plant_cell_count=90, rss_mib=3000, vram_mib=900),
                    dict(t_ms=2500, tick=12, producer_updates=6, producer_ms=8, post_updates=6, post_ms=3,
                         pass_free_n=1, passes={'scatter': 8, 'compose': 10},
                         scrub_fixed_texels=2, plant_cell_count=80, rss_mib=2900, vram_mib=950),
                    # No optional fields: the parser must retain the measured samples.
                    dict(t_ms=2900, tick=13, pass_free_n=100)]
            (out / 'frames.jsonl').write_text('\n'.join(json.dumps(r) for r in rows))
            events = [dict(event='encoder', ms=0, wall_s=100.1, phases={'stands': 0}, list_records=0, list_bytes=0),
                      dict(event='encode', ms=8, wall_s=100.2, phases={'stands': 4, 'marks': 6}, list_records=3, list_bytes=48),
                      dict(event='encoder', ms=100, wall_s=102, list_records=1000)]
            (out / 'game.log').write_text('\n'.join('RENDER_METER '+json.dumps(e) for e in events))
            driver.summary(out)
            row = json.loads((out / 'summary.json').read_text())['windows'][0]
            self.assertEqual([row[k] for k in ('encoder_ms_p50', 'encoder_ms_mean', 'encoder_ms_max')], [4, 4, 8])
            self.assertEqual(row['encoder_phases_ms_p50'], {'stands': 2, 'marks': 3})
            self.assertEqual(row['producer_ms'], 10)
            self.assertEqual(row['post_ms'], 4)
            self.assertEqual(row['list_records'], 3)
            self.assertEqual(row['list_records_max'], 3)
            self.assertEqual(row['list_bytes'], 48)
            self.assertEqual(row['scrub_fixed_texels'], 5)
            self.assertEqual(row['plant_cell_count'], 80)
            self.assertEqual(row['plant_cell_count_max'], 90)
            # RF-SWITCH 4b: memory, the window's last sample and its max.
            self.assertEqual([row[k] for k in ('rss_mib', 'rss_mib_max', 'vram_mib', 'vram_mib_max')], [2900, 3000, 950, 950])
            self.assertEqual(row['gpu_pass_ms'], {'scatter': 4, 'compose': 6, 'expansion': 3, 'canopy': 1, 'glow': 5, 'emit': 6})
            # Alternate telemetry path: producer events and per-frame list counters.
            for r in rows:
                r.pop('producer_ms', None)
                r.pop('producer_updates', None)
                r.pop('scrub_fixed_texels', None)
            rows[1].update(list_records=2, list_bytes=16, scrub_fixed_texels=0)
            (out / 'frames.jsonl').write_text('\n'.join(json.dumps(r) for r in rows))
            (out / 'game.log').write_text('RENDER_METER '+json.dumps(dict(event='producer', ms=3, wall_s=100.2)))
            driver.summary(out)
            row = json.loads((out / 'summary.json').read_text())['windows'][0]
            self.assertEqual(row['producer_ms'], 3)
            self.assertIsNone(row['encoder_ms_p50'])
            self.assertEqual(row['list_records'], 2)
            self.assertEqual(row['list_bytes'], 16)
            self.assertEqual(row['scrub_fixed_texels'], 0)

def write_run(out, windows, rows, lines):
    (out / 'windows.json').write_text(json.dumps({'flood_m3': 0, 'windows': windows}))
    (out / 'frames.jsonl').write_text('\n'.join(json.dumps(r) for r in rows))
    (out / 'game.log').write_text('\n'.join(l if isinstance(l, str) else 'RENDER_METER ' + json.dumps(l) for l in lines))


def window(name, start_ms, end_ms, wall_start, wall_end):
    return dict(name=name, start_ms=start_ms, end_ms=end_ms, wall_start=wall_start, wall_end=wall_end,
                command='', weather_start={}, weather_end={})


def pose(event, wall_s, seq, tick, **more):
    return dict(event='pose_' + event, wall_s=wall_s, generation=1, seq=seq, tick=tick, age_ms=10.0 * seq, skipped=0, **more)


def draw(wall_s, seq, x, upload=0, mover=7):
    return dict(event='pose_draw', wall_s=wall_s, generation=1, seq=seq, tick=seq, age_ms=20.0,
                moving_id=mover, position=[x, 1.0, 2.0] if mover is not None else None, world_upload_bytes=upload)


class Step3Test(unittest.TestCase):
    """STEP3-MEASURE: the step 3 counters, worked by hand on small logs (2 s windows)."""

    def run_summary(self, windows, rows, lines):
        with tempfile.TemporaryDirectory() as temp:
            out = Path(temp)
            write_run(out, windows, rows, lines)
            driver.summary(out)
            return json.loads((out / 'summary.json').read_text())

    def test_camera_and_world_submit_independently_of_display(self):
        # Four camera pictures. Three display frames accept two of them.
        # Two world submissions finish in an interval with no new camera picture.
        rows = [
            dict(t_ms=1100, tick=1, took=True, frame_ms=30, free_frames=3,
                 pass_free_n=3, feed_pass_n=1, free_gpu_ms=31, passes={'free_primary': 10, 'feed_expand': 1}),
            dict(t_ms=1400, tick=2, took=False, frame_ms=30, free_frames=0,
                 pass_free_n=0, feed_pass_n=2, free_gpu_ms=10, passes={'feed_expand': 5}),
            dict(t_ms=1800, tick=2, took=True, frame_ms=30, free_frames=1,
                 pass_free_n=1, feed_pass_n=0, free_gpu_ms=7, passes={'free_primary': 7}),
        ]
        lines = [dict(event='free_frame', wall_s=100.5, ms=10), dict(event='feed_gpu', span=[1, 2], ms=[1])]
        row = self.run_summary([window('w', 1000, 3000, 100, 102)], rows, lines)['windows'][0]
        self.assertEqual(row['camera_pictures_s'], 2)
        self.assertEqual(row['display_frames_s'], 1.5)
        self.assertEqual(row['fresh_pictures_s'], 1)
        self.assertAlmostEqual(row['gpu_pass_ms']['feed_expand'], 11 / 3)
        self.assertAlmostEqual(row['gpu_pass_ms']['free_primary'], 37 / 4)
        self.assertEqual(row['camera_frame_gpu_ms_p50'], 10)
        self.assertEqual(row['budget']['gpu_work_ms_per_picture'], 12)

    def test_one_skipped_sample_is_counted_and_never_drawn(self):
        # Samples 1, 2, 3 are published; the presenter applies 1, then 3 (it skipped 2), and
        # draws 1 twice and 3 twice; the mover's position changes on every draw but the first.
        lines = [pose('published', 100.1, 1, 10), pose('applied', 100.15, 1, 10),
                 draw(100.2, 1, 5.0), draw(100.3, 1, 5.5),
                 pose('published', 100.4, 2, 11), pose('published', 100.5, 3, 12),
                 dict(pose('applied', 100.6, 3, 12), skipped=1),
                 draw(100.7, 3, 6.0), draw(100.8, 3, 6.5)]
        rows = [dict(t_ms=900, tick=9), dict(t_ms=1500, tick=12, free_frames=4)]
        row = self.run_summary([window('w', 1000, 3000, 100, 102)], rows, lines)['windows'][0]
        self.assertEqual(row['pose_published_s'], 1.5)
        self.assertEqual(row['pose_applied_s'], 1.0)
        self.assertEqual(row['pose_skipped'], 1)
        # Two distinct samples reached a draw (1 and 3), not the three published.
        self.assertEqual(row['pose_samples_drawn_s'], 1.0)
        # Three draws showed the mover somewhere new: 5.0 -> 5.5 -> 6.0 -> 6.5.
        self.assertEqual(row['motion_pictures_s'], 1.5)

    def test_a_dropped_sample_never_counts_as_a_motion_picture(self):
        # Sample 2 is published and dropped; the draws hold sample 1's position (a hold, no
        # new picture) until sample 3 arrives. Only the move to sample 3's spot is a picture.
        lines = [pose('published', 100.1, 1, 10), pose('applied', 100.1, 1, 10),
                 draw(100.2, 1, 5.0), pose('published', 100.3, 2, 11),
                 draw(100.4, 1, 5.0), draw(100.6, 1, 5.0),
                 pose('published', 101.0, 3, 12), dict(pose('applied', 101.0, 3, 12), skipped=1),
                 draw(101.2, 3, 7.0)]
        rows = [dict(t_ms=900, tick=9), dict(t_ms=1500, tick=12, free_frames=4)]
        row = self.run_summary([window('w', 1000, 3000, 100, 102)], rows, lines)['windows'][0]
        self.assertEqual(row['motion_pictures_s'], 0.5)
        self.assertEqual(row['pose_samples_drawn_s'], 1.0)
        # The mover held 5.0 from its first draw (100.2) to the move (101.2).
        self.assertAlmostEqual(row['moving_pose_hold_s_max'], 1.0)
        self.assertEqual(row['moving_pose_hold_id'], 7)

    def test_a_pose_only_frame_is_a_motion_picture_without_world_bytes(self):
        # Two moves: one on a frame that also uploaded world bytes, one on a pose-only frame.
        lines = [pose('published', 100.1, 1, 10), pose('applied', 100.1, 1, 10), draw(100.2, 1, 5.0),
                 pose('published', 100.3, 2, 11), pose('applied', 100.3, 2, 11),
                 draw(100.4, 2, 6.0, upload=4096), draw(100.5, 2, 7.0, upload=0)]
        rows = [dict(t_ms=900, tick=9), dict(t_ms=1500, tick=11, free_frames=3)]
        row = self.run_summary([window('w', 1000, 3000, 100, 102)], rows, lines)['windows'][0]
        self.assertEqual(row['motion_pictures_s'], 1.0)
        self.assertEqual(row['pose_only_motion_pictures_s'], 0.5)

    def test_an_empty_window_is_unknown_not_zero(self):
        # The second window has no frame rows and no events: it is recorded as empty with
        # unknown measures; the first window keeps its numbers.
        lines = [dict(event='free_frame', wall_s=100.1, ms=9.0, hold_ms=1.0),
                 dict(event='free_frame', wall_s=100.3, ms=11.0, hold_ms=1.0),
                 dict(event='tick', wall_s=100.2, ms=50.0, tick=10), pose('published', 100.1, 1, 10)]
        rows = [dict(t_ms=900, tick=9), dict(t_ms=1500, tick=11, free_frames=2)]
        result = self.run_summary([window('full', 1000, 3000, 100, 102), window('empty', 3000, 5000, 102, 104)], rows, lines)
        full, empty = result['windows']
        self.assertEqual(full['camera_pictures_s'], 1)
        self.assertTrue(empty['empty'])
        for key in ('camera_pictures_s', 'world_versions_s', 'sim_ticks_s', 'camera_frame_gap_ms_p95',
                    'tick_ms_p50', 'pose_published_s', 'motion_pictures_s', 'plant_meter'):
            self.assertIsNone(empty[key], key)
        self.assertEqual(empty['budget']['statement'], 'empty: no camera frames measured')

    def test_counters_a_revision_never_printed_are_absent_not_zero(self):
        # A base revision: frame rows and packs, but no hooks and no pose or plant meter.
        lines = [dict(event='pack', wall_s=100.1, ms=2.0, hold_ms=0.0)]
        rows = [dict(t_ms=900, tick=9), dict(t_ms=1500, tick=11, free_frames=2, frame_ms=20.0)]
        result = self.run_summary([window('w', 1000, 3000, 100, 102)], rows, lines)
        row = result['windows'][0]
        self.assertEqual(result['counters_absent'], ['free_frame', 'pose_draw', 'tick', 'vram', 'plant_meter'])
        self.assertIsNone(result['memory'])
        for key in ('camera_frame_gap_ms_p95', 'camera_frame_gpu_ms_p50', 'tick_ms_max', 'vram_reserved_mib_max',
                    'pose_samples_drawn_s', 'pose_skipped', 'motion_pictures_s', 'plant_meter'):
            self.assertIsNone(row[key], key)
        self.assertEqual(row['display_frame_ms_max'], 20.0)

    def test_frame_gaps_ticks_memory_and_plant_meter(self):
        # Camera frames at 100.0, .1, .2, .5 s: gaps 100, 100, 300 ms. Ticks 40, 60, 80 ms.
        # VRAM: one sample before the window (the install), two inside. PLANT_GPU lines take
        # the wall time of the meter line before them: one inside the window, one after it.
        lines = [dict(event='vram', wall_s=99.5, live_mib=100.0, reserved_mib=150.0),
                 dict(event='free_frame', wall_s=100.0, ms=8.0, hold_ms=1.0),
                 'PLANT_GPU expand 0.5 3 1',
                 dict(event='free_frame', wall_s=100.1, ms=10.0, hold_ms=1.0),
                 dict(event='free_frame', wall_s=100.2, ms=12.0, hold_ms=1.0),
                 dict(event='free_frame', wall_s=100.5, ms=30.0, hold_ms=1.0),
                 dict(event='tick', wall_s=100.05, ms=40.0, tick=10), dict(event='tick', wall_s=100.15, ms=60.0, tick=11),
                 dict(event='tick', wall_s=100.25, ms=80.0, tick=12),
                 dict(event='vram', wall_s=100.3, live_mib=200.0, reserved_mib=300.0),
                 dict(event='vram', wall_s=100.4, live_mib=180.0, reserved_mib=320.0),
                 dict(event='pack', wall_s=102.5, ms=1.0, hold_ms=0.0), 'PLANT_GPU expand 9.0 99 2']
        rows = [dict(t_ms=900, tick=9), dict(t_ms=1500, tick=12, free_frames=4,
                pass_free_n=4, passes={'free_primary': 12.0, 'free_plants': 6.0, 'feed_expand': 1.0})]
        result = self.run_summary([window('w', 1000, 3000, 100, 102)], rows, lines)
        row = result['windows'][0]
        self.assertAlmostEqual(row['camera_frame_gap_ms_p95'], 300.0)
        self.assertAlmostEqual(row['camera_frame_gap_ms_max'], 300.0)
        self.assertAlmostEqual(row['camera_frame_gap_ms_p50'], 100.0)
        self.assertEqual(row['camera_frame_gpu_ms_p50'], 10.0)
        self.assertEqual(row['camera_frame_gpu_ms_max'], 30.0)
        self.assertEqual([row[k] for k in ('tick_ms_p50', 'tick_ms_max')], [60.0, 80.0])
        self.assertEqual([row[k] for k in ('vram_live_mib_max', 'vram_reserved_mib_max')], [200.0, 320.0])
        self.assertEqual(result['memory']['install']['reserved_mib_max'], 150.0)
        self.assertEqual(result['memory']['run']['live_mib_max'], 200.0)
        self.assertEqual(row['plant_meter'], {'expand': {'submissions': 1, 'items': 3, 'ms': 0.5, 'ms_per_camera_frame': 0.125}})
        # 4 camera frames in 2 s: one every 500 ms; the passes are named largest first.
        budget = row['budget']
        self.assertEqual(budget['camera_frame_ms'], 500.0)
        self.assertEqual(list(budget['largest_passes_ms']), ['free_primary', 'free_plants'])
        self.assertEqual(budget['sim_tick_ms'], 60.0)


if __name__ == '__main__':
    unittest.main()
