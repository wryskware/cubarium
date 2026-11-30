"""STEP4-MEASURE-TESTS: the step 4 lighting bench's reduction on made-up logs, and the names it
reads against what `hosted_vram --light-frame` writes.

Oracles: the bench's stated rules (a sun arm whose counted frame marched is refused; each arm's
price is lit minus the arm, pass by pass) worked by hand on small numbers that are exact in
binary, and the Rust sources' own name lists (the example's `counts_json` keys and the passes
`hosted.rs` names). No GPU, no lab job.

    python3 -m unittest scripts/render-bench/test_step4_light.py
"""
import importlib.util
import json
from pathlib import Path
import re
import tempfile
import unittest

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
spec = importlib.util.spec_from_file_location('step4_light', HERE / 'step4-light-world5.py')
bench = importlib.util.module_from_spec(spec)
spec.loader.exec_module(bench)


def counts(**over):
    """A counted frame with every key the example writes, plausible and non-zero."""
    c = dict(main=6000, main_stamped=100, listed=300, shade_suns=6000, other=400, other_stamped=10,
             reused=50, capped_px=20, borrowed=5, fallback=1, shaded=200, probes=40, probes_lost=10,
             probes_reused=4, jobs=30, extra_suns=250, plant_frags=8000, plant_written=2000,
             plant_pixels=1500, plant_samples=4000, plant_hidden=1000, plant_texels=1000, plant_suns=1000,
             plant_shown=1400, mesh_laps=1, glyph_laps=1, plant_cells=900, plant_instances=0,
             figure_draws=3, figure_instances=3, hardware_sun=True, water_pixels=0, water_traces=0)
    c.update(over)
    return c


def write_arm(out, arm, frame_ms, passes, before=None, **count_over):
    # `before`: the counted frame before the timed window traced (by default as the one after).
    c = counts(**count_over)
    line = {'frames': 100, 'frame_gpu_ms': frame_ms, 'terrain_shade_ms': 0.0, 'plant_pass_ms': 0.0,
            'figure_pass_ms': 0.0, 'passes': passes, 'counts': c,
            'hardware_sun_before': c['hardware_sun'] if before is None else before}
    # The log as the bench writes it: the example's stderr and stdout together, one LIGHT_FRAME line.
    (out / f'{arm}.log').write_text('hosted_vram: paused at tick 3\nLIGHT_BEGIN\nLIGHT_FRAME ' + json.dumps(line) + '\n== running 30 s\n')


class Reduce(unittest.TestCase):
    def test_a_sun_arm_whose_counted_frame_marched_is_refused(self):
        # The traced arms (lit, no_ao, terrain_sun) must have traced; one that marched is the
        # hardware sun not yet ready, and its times would price the march, not the trace.
        for marched in ('lit', 'no_ao', 'terrain_sun'):
            with self.subTest(marched=marched), tempfile.TemporaryDirectory() as temp:
                out = Path(temp)
                for arm in bench.ARMS:
                    write_arm(out, arm, 8.0, {'free_shade': 1.0}, hardware_sun=(arm != marched))
                with self.assertRaises(RuntimeError) as caught:
                    bench.reduce(out)
                self.assertIn(f'{marched}.log', str(caught.exception))
                self.assertFalse((out / 'light.json').exists(), 'a refused reduction still wrote its result')

    def test_a_sun_arm_whose_hardware_sun_came_up_mid_run_is_refused(self):
        # REVIEW-RENDER-FIX (the wave review's finding 10): the counted frame after the run
        # traced, the one before the timed window marched: part of the window marched, so its
        # means are mixed. Refused for every traced arm; `no_shadow` (no sun) may march in both.
        for late in ('lit', 'no_ao', 'terrain_sun'):
            with self.subTest(late=late), tempfile.TemporaryDirectory() as temp:
                out = Path(temp)
                for arm in bench.ARMS:
                    write_arm(out, arm, 8.0, {'free_shade': 1.0}, before=(arm != late), hardware_sun=(arm != 'no_shadow'))
                with self.assertRaises(RuntimeError) as caught:
                    bench.reduce(out)
                self.assertIn(f'{late}.log', str(caught.exception))
                self.assertFalse((out / 'light.json').exists(), 'a refused reduction still wrote its result')
        # A log from before the check (no `hardware_sun_before`) proves nothing either.
        with tempfile.TemporaryDirectory() as temp:
            out = Path(temp)
            for arm in bench.ARMS:
                write_arm(out, arm, 8.0, {'free_shade': 1.0})
            text = (out / 'lit.log').read_text().replace('"hardware_sun_before": true, ', '').replace(', "hardware_sun_before": true', '')
            self.assertNotIn('hardware_sun_before', text, 'fixture: the key removed')
            (out / 'lit.log').write_text(text)
            with self.assertRaises(RuntimeError):
                bench.reduce(out)

    def test_the_arm_without_shadows_may_march_and_a_frame_that_shaded_nothing_is_refused(self):
        # `no_shadow` compiles the sun out: it traces nothing, and that is no fault.
        with tempfile.TemporaryDirectory() as temp:
            out = Path(temp)
            for arm in bench.ARMS:
                write_arm(out, arm, 8.0, {'free_shade': 1.0}, hardware_sun=(arm != 'no_shadow'))
            summary = bench.reduce(out)
            self.assertEqual(set(summary['arms']), set(bench.ARMS))
        # A counted frame that shaded no texel was drawn before the core (or not counted).
        with tempfile.TemporaryDirectory() as temp:
            out = Path(temp)
            for arm in bench.ARMS:
                write_arm(out, arm, 8.0, {'free_shade': 1.0}, main=(0 if arm == 'no_ao' else 6000))
            with self.assertRaises(RuntimeError) as caught:
                bench.reduce(out)
            self.assertIn('no_ao.log', str(caught.exception))

    def test_each_arms_price_is_lit_minus_the_arm_pass_by_pass(self):
        # Worked by hand (every number exact in binary, so equality is exact):
        #   lit:         shade 6.5,  plant shade 1.5,  plants 3.25, frame 12.0
        #   no_shadow:   shade 4.0,  plant shade 1.25, plants 3.0,  frame 9.5
        #   no_ao:       shade 6.0,  plant shade 1.5,  plants 3.25, frame 11.5
        #   terrain_sun: shade 6.25, plant shade 0.5,  plants 2.0,  frame 10.5
        # lit minus no_shadow = 2.5, 0.25, 0.25, 2.5; minus no_ao = 0.5, 0, 0, 0.5;
        # minus terrain_sun = 0.25, 1.0, 1.25, 1.5 (the plant march's price: positive).
        arms = {
            'lit': (12.0, {'free_shade': 6.5, 'free_plant_shade': 1.5, 'free_plants': 3.25}),
            'no_shadow': (9.5, {'free_shade': 4.0, 'free_plant_shade': 1.25, 'free_plants': 3.0}),
            'no_ao': (11.5, {'free_shade': 6.0, 'free_plant_shade': 1.5, 'free_plants': 3.25}),
            'terrain_sun': (10.5, {'free_shade': 6.25, 'free_plant_shade': 0.5, 'free_plants': 2.0}),
        }
        want = {
            'no_shadow': {'free_shade': 2.5, 'free_plant_shade': 0.25, 'free_plants': 0.25, 'frame_gpu_ms': 2.5},
            'no_ao': {'free_shade': 0.5, 'free_plant_shade': 0.0, 'free_plants': 0.0, 'frame_gpu_ms': 0.5},
            'terrain_sun': {'free_shade': 0.25, 'free_plant_shade': 1.0, 'free_plants': 1.25, 'frame_gpu_ms': 1.5},
        }
        with tempfile.TemporaryDirectory() as temp:
            out = Path(temp)
            for arm, (frame, passes) in arms.items():
                write_arm(out, arm, frame, passes, hardware_sun=(arm != 'no_shadow'))
            summary = bench.reduce(out)
            self.assertEqual(summary['lit_minus_arm_ms'], want)
            written = json.loads((out / 'light.json').read_text())
            self.assertEqual(written['lit_minus_arm_ms'], want)
            # The arm's own passes are carried through as read.
            self.assertEqual(written['arms']['terrain_sun']['passes'], arms['terrain_sun'][1])


def rust_strings(source, pattern):
    block = re.search(pattern, source, re.S)
    assert block, pattern
    return re.findall(r'"([a-z_]+)"', block.group(1))


class Names(unittest.TestCase):
    def test_every_name_the_bench_reads_is_one_the_example_writes(self):
        example = (ROOT / 'crates/cubarium/examples/hosted_vram.rs').read_text()
        hosted = (ROOT / 'crates/cubarium/src/sink/gpu/hosted.rs').read_text()
        script = (HERE / 'step4-light-world5.py').read_text()
        # The counted frame's keys: `counts_json`'s object keys.
        body = re.search(r'fn counts_json\(.*?\n\}\n', example, re.S).group(0)
        written = set(re.findall(r'"([a-z_]+)":', body))
        read = set(re.findall(r'c\["([a-z_]+)"\]', script)) | set(re.findall(r'\["counts"\]\["([a-z_]+)"\]', script))
        self.assertTrue(read, 'the script reads no count: the pattern is stale')
        self.assertEqual(read - written, set(), 'the bench reads counts the example never writes (a KeyError after the whole run)')
        # The line's own fields the bench reads beside the counts: the example's `metric` keys.
        metric = re.search(r'let metric = json!\(\{(.*?)\}\);', example, re.S).group(1)
        fields = set(re.findall(r'data\.get\("([a-z_]+)"\)', script))
        self.assertIn('hardware_sun_before', fields, 'the bench no longer reads the sun before the window: the pattern is stale')
        self.assertEqual(fields - set(re.findall(r'"([a-z_]+)":', metric)), set(), 'the bench reads line fields the example never writes')
        # The passes the example's `mean` looks up must be hosted's names (it panics otherwise),
        # and the plant parts' names, inserted into the same map, must not shadow one of them.
        passes = rust_strings(hosted, r'pub const PASS_NAMES: \[&str; \d+\] = \[(.*?)\];')
        plant = rust_strings(hosted, r'pub const PLANT_PASS_NAMES: \[&str; \d+\] = \[(.*?)\];')
        asked = set(re.findall(r'mean\("([a-z_]+)"\)', example))
        self.assertTrue(asked, 'the example asks no pass by name: the pattern is stale')
        self.assertEqual(asked - set(passes), set(), 'the example asks passes hosted does not name')
        self.assertEqual(set(plant) & set(passes), set(), 'a plant part shadows a pass of the same name')
        self.assertEqual(len(set(plant)), len(plant))


if __name__ == '__main__':
    unittest.main()
