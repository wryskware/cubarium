"""REVIEW-RENDER-FIX-TESTS B10: the step 4 bench's sun-before check, on hand-written LIGHT_FRAME lines.

The law (package brief B10): `reduce()` refuses a sun arm (one that traces its sun: lit, no_ao,
terrain_sun) unless the counted frame taken before its timed window says, as a JSON boolean
true, that the sun traced in hardware; anything else (false, absent, null, a value that is not
a boolean, a line that does not parse) proves nothing and is refused. The arm without shadows
traces no sun, so the key is not required of it. A refused reduction writes no result.

    python3 -m unittest scripts/render-bench/test_step4_sun_before.py
"""
import importlib.util
from pathlib import Path
import tempfile
import unittest

HERE = Path(__file__).resolve().parent
spec = importlib.util.spec_from_file_location('step4_light', HERE / 'step4-light-world5.py')
bench = importlib.util.module_from_spec(spec)
spec.loader.exec_module(bench)

SUN_ARMS = ('lit', 'no_ao', 'terrain_sun')
ARMS = SUN_ARMS + ('no_shadow',)

# Every count key the example writes (crates/cubarium/examples/hosted_vram.rs `counts_json`),
# plausible and non-zero; hardware_sun is filled in per arm.
COUNTS = ('"main": 6000, "main_stamped": 100, "listed": 300, "shade_suns": 6000, "other": 400, '
          '"other_stamped": 10, "reused": 50, "capped_px": 20, "borrowed": 5, "fallback": 1, "shaded": 200, '
          '"probes": 40, "probes_lost": 10, "probes_reused": 4, "jobs": 30, "extra_suns": 250, '
          '"plant_frags": 8000, "plant_written": 2000, "plant_pixels": 1500, "plant_samples": 4000, '
          '"plant_hidden": 1000, "plant_texels": 1000, "plant_suns": 1000, "plant_shown": 1400, '
          '"mesh_laps": 1, "glyph_laps": 1, "plant_cells": 900, "plant_instances": 0, "figure_draws": 3, '
          '"figure_instances": 3, "water_pixels": 0, "water_traces": 0')


def line(arm, before):
    """One LIGHT_FRAME line as text. `before` is the literal JSON for hardware_sun_before, or None
    to leave the key out (a log from an older binary)."""
    sun = 'false' if arm == 'no_shadow' else 'true'
    head = '' if before is None else f'"hardware_sun_before": {before}, '
    return ('LIGHT_FRAME {' + head + '"frames": 100, "frame_gpu_ms": 8.0, "terrain_shade_ms": 0.0, '
            '"plant_pass_ms": 0.0, "figure_pass_ms": 0.0, "passes": {"free_shade": 1.0}, '
            '"counts": {' + COUNTS + f', "hardware_sun": {sun}' + '}}')


def write_logs(out, lines):
    for arm, text in lines.items():
        (out / f'{arm}.log').write_text('hosted_vram: paused at tick 3\nLIGHT_BEGIN\n' + text + '\n== running 30 s\n')


def good():
    # Every sun arm traced before its window; the shadowless arm marched (it has no sun).
    return {arm: line(arm, 'false' if arm == 'no_shadow' else 'true') for arm in ARMS}


class SunBefore(unittest.TestCase):
    def test_every_sun_arm_traced_before_its_window_is_accepted(self):
        with tempfile.TemporaryDirectory() as temp:
            out = Path(temp)
            write_logs(out, good())
            summary = bench.reduce(out)
            self.assertEqual(set(summary['arms']), set(ARMS))
            self.assertTrue((out / 'light.json').exists())

    def test_the_shadowless_arm_needs_no_sun_before_its_window(self):
        # no_shadow compiles the sun out: false or a missing key is no fault in it.
        for before in ('false', None):
            with self.subTest(before=before), tempfile.TemporaryDirectory() as temp:
                out = Path(temp)
                lines = good()
                lines['no_shadow'] = line('no_shadow', before)
                write_logs(out, lines)
                self.assertIn('no_shadow', bench.reduce(out)['arms'])

    def test_a_sun_arm_without_a_true_sun_before_its_window_is_refused(self):
        # false: it marched as the window opened; absent: an older binary; null, 0 and the
        # string "false": not the boolean the example writes, so they prove nothing.
        for arm in SUN_ARMS:
            for before in ('false', None, 'null', '0', '"false"'):
                with self.subTest(arm=arm, before=before), tempfile.TemporaryDirectory() as temp:
                    out = Path(temp)
                    lines = good()
                    lines[arm] = line(arm, before)
                    write_logs(out, lines)
                    with self.assertRaises(RuntimeError) as caught:
                        bench.reduce(out)
                    self.assertIn(f'{arm}.log', str(caught.exception))
                    self.assertFalse((out / 'light.json').exists(), 'a refused reduction still wrote its result')

    def test_a_line_that_does_not_parse_is_refused(self):
        # The lit arm's line cut off mid-object (a log truncated as the run was killed).
        with tempfile.TemporaryDirectory() as temp:
            out = Path(temp)
            lines = good()
            lines['lit'] = lines['lit'][:len(lines['lit']) // 2]
            write_logs(out, lines)
            with self.assertRaises(ValueError):  # json.JSONDecodeError is a ValueError
                bench.reduce(out)
            self.assertFalse((out / 'light.json').exists())

    def test_each_relaxation_still_requires_traced_sun_before_its_window(self):
        for arm in ('plants_1x', 'plant_box_light', 'terrain_cap', 'no_fine', 'relaxed', 'relaxed_no_plant_shade'):
            with self.subTest(arm=arm), tempfile.TemporaryDirectory() as temp:
                out = Path(temp)
                write_logs(out, {arm: line(arm, 'false')})
                with self.assertRaisesRegex(RuntimeError, 'the sun marched as the timed run began'):
                    bench.reduce(out, arms=(arm,))
                write_logs(out, {arm: line(arm, 'true')})
                self.assertEqual(list(bench.reduce(out, arms=(arm,))['arms']), [arm])


if __name__ == '__main__':
    unittest.main()
