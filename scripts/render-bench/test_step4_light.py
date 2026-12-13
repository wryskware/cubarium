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
import os
from pathlib import Path
import re
import tempfile
import tomllib
import unittest
from unittest import mock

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


def write_arm(out, arm, frame_ms, passes, before=None, configured_sun=None, **count_over):
    # `before`: the counted frame before the timed window traced (by default as the one after).
    c = counts(**count_over)
    line = {'frames': 100, 'frame_gpu_ms': frame_ms, 'terrain_shade_ms': 0.0, 'plant_pass_ms': 0.0,
            'figure_pass_ms': 0.0, 'passes': passes, 'counts': c,
            'hardware_sun_before': c['hardware_sun'] if before is None else before}
    if configured_sun is not None:
        line['configured_sun'] = configured_sun
    # The log as the bench writes it: the example's stderr and stdout together, one LIGHT_FRAME line.
    (out / f'{arm}.log').write_text('hosted_vram: paused at tick 3\nLIGHT_BEGIN\nLIGHT_FRAME ' + json.dumps(line) + '\n== running 30 s\n')


class Arms(unittest.TestCase):
    def test_vine_pairs_freeze_the_parent_path_and_only_toggle_vines(self):
        for name, parent in [("default", "map_all_cached_filtered"), ("one", "one_sample_map"),
                             ("quality", "taa_quality_map_indexed")]:
            tables, flags, settle = bench.ARMS[parent]
            for arm, value in [("plain", "false"), ("fine", "true")]:
                actual = bench.ARMS[f"vine_{name}_{arm}"]
                expected = {**tables, "light": (*tables.get("light", ()), f"vine_fine = {value}")}
                self.assertEqual(actual, (expected, (*flags, "--frozen-vines"), settle))

    def test_every_arm_selects_exactly_one_sun(self):
        for name, (_, flags, _) in bench.ARMS.items():
            with self.subTest(arm=name):
                if name in bench.FOLLOWS_VIEWER:
                    self.assertEqual(bench.ARMS[name][:2], ({}, ()))
                else:
                    self.assertEqual(flags.count('--shadow') + flags.count('--sun'), 1)
                    self.assertEqual(sum(f in flags for f in ('--taa', '--one-sample', '--four-samples')), 1)

    def test_the_render_levels_arm_is_the_app_with_the_old_level_pick(self):
        self.assertEqual(bench.ARMS['app_default_render_levels'], bench.ARMS['app_default'])
        self.assertEqual(bench.ARM_ENV['app_default_render_levels'], {'CUBARIUM_LEVELS_BY': 'render'})
        self.assertNotIn('app_default', bench.ARM_ENV)

    def test_no_switch_arm_checks_the_sun_the_app_requested(self):
        with tempfile.TemporaryDirectory() as temp:
            out = Path(temp)
            for sun, traced in [('map', False), ('traced', True)]:
                write_arm(out, 'app_default', 10., {}, configured_sun=sun, hardware_sun=traced)
                self.assertIn('app_default', bench.reduce(out, arms=('app_default',))['arms'])
                write_arm(out, 'app_default', 10., {}, configured_sun=sun, hardware_sun=not traced)
                with self.assertRaises(RuntimeError):
                    bench.reduce(out, arms=('app_default',))

    def test_lit_and_filtered_map_request_their_own_sun(self):
        with tempfile.TemporaryDirectory() as temp:
            out = Path(temp)
            for arm, expected in [('lit', 'traced'), ('map_all_cached_filtered', 'map_all_cached_filtered')]:
                with self.subTest(arm=arm), mock.patch.object(bench.subprocess, 'run') as run:
                    run.return_value.returncode = 0
                    bench.measure(out, arm, out / 'view.toml', out)
                    argv = run.call_args.args[0]
                    self.assertEqual(argv.count('--shadow'), 1)
                    self.assertEqual(argv[argv.index('--shadow') + 1], expected)

    def test_terrain_shade_probes_keep_the_orbit_config_and_only_switch_one_shader_feature(self):
        for probe in ("merged", "no_vine_depth", "figure_walk", "masked_inline", "masked_compact", "feedback", "fixed_bias", "no_footprint"):
            arm = f"one_sample_map_{probe}"
            self.assertEqual(bench.ARMS[arm], bench.ARMS["one_sample_map"])
            self.assertEqual(bench.ARM_ENV[arm], {"CUBARIUM_SHADE_COST": probe})
            self.assertNotIn(arm, bench.DEFAULT_ARMS)

    def test_timed_terrain_arms_do_not_inherit_the_counted_shader(self):
        study = {"CUBARIUM_SHADE_COST": "fixed_bias", "CUBARIUM_SHADE_READS": "1"}
        with tempfile.TemporaryDirectory() as temp, mock.patch.dict(bench.ENV, study), \
                mock.patch.object(bench.subprocess, "run", return_value=mock.Mock(returncode=0)) as run:
            out = Path(temp)
            for name in ("one_sample_map", "one_sample_map_merged"):
                bench.measure(out, name, out / "config.toml", out)
            default, merged = [call.kwargs["env"] for call in run.call_args_list]
            self.assertNotIn("CUBARIUM_SHADE_COST", default)
            self.assertEqual(merged["CUBARIUM_SHADE_COST"], "merged")
            for env in (default, merged):
                self.assertNotIn("CUBARIUM_SHADE_READS", env)

    def test_indexed_arm_changes_only_the_plant_draw_switch(self):
        config, flags, settle = bench.ARMS["one_sample_map"]
        self.assertEqual(bench.ARMS["one_sample_map_indexed"],
                         (config, (*flags, "--indexed-plant-quads"), settle))
        self.assertEqual(bench.ARMS["one_sample_map_non_indexed"],
                         (config, (*flags, "--non-indexed-plant-quads"), settle))
        self.assertNotIn("one_sample_map_indexed", bench.DEFAULT_ARMS)

    def test_far_arms_add_only_the_far_switch_to_the_quality_arm(self):
        config, flags, settle = bench.ARMS["taa_quality_map"]
        for px in ("1.5", "2", "3"):
            self.assertEqual(bench.ARMS[f"taa_quality_map_far{px}"], (config, (*flags, "--far-cover", px), settle))
            self.assertEqual(bench.ARMS[f"taa_quality_map_indexed_far{px}"],
                             (config, (*flags, "--indexed-plant-quads", "--far-cover", px), settle))
            self.assertEqual(bench.ARMS[f"taa_quality_map_non_indexed_far{px}"],
                             (config, (*flags, "--non-indexed-plant-quads", "--far-cover", px), settle))
            self.assertNotIn(f"taa_quality_map_far{px}", bench.DEFAULT_ARMS)

    def test_temporal_arms_preserve_the_reference_and_select_the_expected_sun(self):
        import tomllib
        names = ('one_sample', 'taa')
        arms = tuple(name + suffix for name in names for suffix in ('', '_map'))
        with tempfile.TemporaryDirectory() as temp:
            paths = bench.configs(Path(temp), arms)
            for arm in arms:
                with self.subTest(arm=arm):
                    config = tomllib.loads(paths[arm].read_text())
                    self.assertEqual(config['plants']['supersample'], 1)
                    self.assertNotIn(arm, bench.DEFAULT_ARMS)
                    flags = bench.ARMS[arm][1]
                    self.assertIn('--one-sample' if arm.startswith('one_sample') else '--taa', flags)
                    self.assertEqual('map_all_cached_filtered' in flags, arm.endswith('_map'))
                    self.assertIn('--fine', flags)
                    mapped = arm.endswith('_map')
                    write_arm(Path(temp), arm, 8., {}, hardware_sun=not mapped, before=not mapped)
                    self.assertIn(arm, bench.reduce(Path(temp), arms=(arm,))['arms'])
                    write_arm(Path(temp), arm, 8., {}, hardware_sun=mapped, before=not mapped)
                    with self.assertRaises(RuntimeError):
                        bench.reduce(Path(temp), arms=(arm,))

    def test_config_copies_change_only_the_selected_arms_settings(self):
        base = tomllib.loads((ROOT / 'config/desktop/terrarium-wide.toml').read_text())
        plants = {'plants': {'supersample': 1}}
        box = {'light': {'shade_cap_plants_under_px': 1000}}
        terrain = {'light': {'shade_cap_under_px': 1000}}
        relaxed = plants | {'light': box['light'] | terrain['light']}
        overrides = {
            'lit': {}, 'no_shadow': {'light': {'shadows': False}}, 'no_ao': {'light': {'ao': 0.0}},
            'terrain_sun': {}, 'plants_1x': plants, 'plant_box_light': box, 'terrain_cap': terrain,
            'no_fine': {}, 'relaxed': relaxed, 'relaxed_no_plant_shade': relaxed,
        }
        with tempfile.TemporaryDirectory() as temp:
            paths = bench.configs(Path(temp), tuple(overrides))
            for arm, changes in overrides.items():
                with self.subTest(arm=arm):
                    expected = base | {table: base.get(table, {}) | values for table, values in changes.items()}
                    self.assertEqual(tomllib.loads(paths[arm].read_text()), expected)

    def test_config_adds_lines_to_an_existing_table_and_keeps_its_other_settings(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            base = root / 'config/desktop/terrarium-wide.toml'
            base.parent.mkdir(parents=True)
            base.write_text('[plants] # existing table\nturn = false\n[light]\nao = 0.5')
            with mock.patch.object(bench, 'ROOT', root):
                paths = bench.configs(root, ('relaxed',))
            self.assertEqual(list(paths), ['relaxed'])
            self.assertEqual(tomllib.loads(paths['relaxed'].read_text()), {
                'plants': {'turn': False, 'supersample': 1},
                'light': {'ao': 0.5, 'shade_cap_under_px': 1000, 'shade_cap_plants_under_px': 1000},
            })

    def test_picker_defaults_to_the_original_arms_and_cli_overrides_the_environment(self):
        argv = ['run', '/x']
        with mock.patch.dict(os.environ, {}, clear=True):
            self.assertEqual(bench.arguments(argv).arms, ('lit', 'no_shadow', 'no_ao', 'terrain_sun'))
        with mock.patch.dict(os.environ, STEP4_LIGHT_ARMS='relaxed, lit'):
            self.assertEqual(bench.arguments(argv).arms, ('relaxed', 'lit'))
            self.assertEqual(bench.arguments(argv + ['--arms', 'no_fine']).arms, ('no_fine',))
        for invalid in ('', 'unknown', 'lit,', 'lit,lit'):
            with self.subTest(invalid=invalid), mock.patch('sys.stderr'), self.assertRaises(SystemExit):
                bench.arguments(argv + ['--arms', invalid])
        with mock.patch.dict(os.environ, STEP4_LIGHT_ARMS='unknown'), mock.patch('sys.stderr'), self.assertRaises(SystemExit):
            bench.arguments(argv)

    def test_run_uses_only_the_selected_arms_and_passes_their_flags(self):
        def render(command, stdout, **kwargs):
            config = command[command.index('--config') + 1]
            line = {'frame_gpu_ms': 8.0, 'passes': {'free_shade': 1.0}, 'counts': counts(),
                    'hardware_sun_before': True}
            stdout.write('LIGHT_FRAME ' + json.dumps(line) + '\n')
            self.assertTrue(config.is_file())
            return mock.Mock(returncode=0)

        with tempfile.TemporaryDirectory() as temp, mock.patch.object(bench.subprocess, 'run', side_effect=render) as run:
            out = Path(temp)
            (out / 'lit.log').write_text('stale log from another run\n')
            bench.main(['run', temp, '--fixture', temp, '--arms', 'no_fine,relaxed_no_plant_shade,relaxed'])
            first, second, third = [call.args[0] for call in run.call_args_list]
            self.assertNotIn('--fine', first)
            for command in (second, third):
                self.assertIn('--fine', command)
            self.assertEqual(second[second.index('--sun') + 1], 'terrain')
            self.assertNotIn('--sun', third)
            for command in (first, third):
                self.assertEqual(command[command.index('--shadow') + 1], 'traced')
            summary = json.loads((out / 'light.json').read_text())
            self.assertEqual(list(summary['arms']), ['no_fine', 'relaxed_no_plant_shade', 'relaxed'])
            self.assertNotIn('lit_minus_arm_ms', summary)


class Reduce(unittest.TestCase):
    def test_reducing_a_selected_subset_with_lit_prices_only_that_subset(self):
        with tempfile.TemporaryDirectory() as temp:
            out = Path(temp)
            write_arm(out, 'lit', 12, {'free_shade': 6})
            write_arm(out, 'plants_1x', 9, {'free_shade': 4})
            (out / 'no_shadow.log').write_text('stale log from another run\n')
            with mock.patch.dict(os.environ, STEP4_LIGHT_ARMS='plants_1x,lit'):
                bench.main(['reduce', temp])
            summary = json.loads((out / 'light.json').read_text())
            self.assertEqual(list(summary['arms']), ['plants_1x', 'lit'])
            self.assertEqual(summary['lit_minus_arm_ms'], {'plants_1x': {'free_shade': 2, 'frame_gpu_ms': 3}})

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
            self.assertEqual(set(summary['arms']), set(bench.DEFAULT_ARMS))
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


class PlantWhyRounds(unittest.TestCase):
    """PLANT-WHY: the probe arms name their probe to the binary, and interleaved rounds reduce
    to each arm's median (hand-worked: medians of three rounds, lit minus the arm)."""

    def test_draw_probes_keep_lit_settings_and_fine_models(self):
        for probe in ('no_coarse', 'no_fine', 'no_draw'):
            arm = f'pw_{probe}'
            self.assertEqual(bench.ARMS[arm], bench.ARMS['lit'])
            self.assertIn('--fine', bench.ARMS[arm][1])
            self.assertEqual(bench.ARM_ENV[arm], {'CUBARIUM_PLANT_WHY': probe})

    def test_cell_fragments_use_all_plant_samples(self):
        ratio = 'cell_frags_per_plant_sample'
        self.assertEqual(bench.derived(counts(plant_frags=3, plant_samples=4))[ratio], 0.75)
        self.assertIsNone(bench.derived(counts(plant_frags=0, plant_samples=0))[ratio])

    def test_a_probe_arm_names_its_probe_and_the_others_name_none(self):
        with tempfile.TemporaryDirectory() as temp, mock.patch.object(bench.subprocess, 'run',
                                                                      return_value=mock.Mock(returncode=0)) as run:
            out = Path(temp)
            for arm in ('pw_no_sun', 'lit'):
                bench.measure(out, arm, out / 'c.toml', out)
            probe, lit = [call.kwargs['env'] for call in run.call_args_list]
            self.assertEqual(probe['CUBARIUM_PLANT_WHY'], 'no_sun')
            self.assertNotIn('CUBARIUM_PLANT_WHY', {k: v for k, v in lit.items() if k not in os.environ})
            self.assertEqual(lit.get('CUBARIUM_PLANT_WHY'), os.environ.get('CUBARIUM_PLANT_WHY'))

    def test_rounds_alternate_and_reduce_to_medians(self):
        self.assertEqual(bench.round_order(('a', 'b', 'c'), 0), ('a', 'b', 'c'))
        self.assertEqual(bench.round_order(('a', 'b', 'c'), 1), ('c', 'b', 'a'))
        arms = ('lit', 'pw_tiny_prims')
        with tempfile.TemporaryDirectory() as temp:
            out = Path(temp)
            for i, (lit, probe) in enumerate([(10.0, 6.0), (12.0, 8.0), (11.0, 4.0)], 1):
                here = out / f'round{i}'
                here.mkdir()
                write_arm(here, 'lit', lit, {'free_plant_vis': lit})
                write_arm(here, 'pw_tiny_prims', probe, {'free_plant_vis': probe})
            bench.main(['rounds', temp, '--arms', ','.join(arms)])
            summary = json.loads((out / 'rounds.json').read_text())
            self.assertEqual(summary['rounds'], 3)
            self.assertEqual(summary['arms']['lit']['frame_gpu_ms'], {'median': 11.0, 'low': 10.0, 'high': 12.0})
            self.assertEqual(summary['arms']['pw_tiny_prims']['passes']['free_plant_vis']['median'], 6.0)
            self.assertEqual(summary['lit_minus_arm_ms']['pw_tiny_prims']['free_plant_vis'], 5.0)


class FigureWhyArms(unittest.TestCase):
    """FIGURE-WHY: the animal probe arms name their probe to the binary (and only theirs), each
    name is one the binary knows, and the per-cube sun arm asks the binary for that path."""

    def test_a_figure_probe_arm_names_its_probe_and_no_plant_probe(self):
        with tempfile.TemporaryDirectory() as temp, mock.patch.object(bench.subprocess, 'run',
                                                                      return_value=mock.Mock(returncode=0)) as run:
            out = Path(temp)
            for arm in ('fw_no_sun', 'lit', 'figure_cube'):
                bench.measure(out, arm, out / 'c.toml', out)
            (probe, lit, cube) = run.call_args_list
            self.assertEqual(probe.kwargs['env']['CUBARIUM_FIGURE_WHY'], 'no_sun')
            self.assertEqual(probe.kwargs['env'].get('CUBARIUM_PLANT_WHY'), os.environ.get('CUBARIUM_PLANT_WHY'))
            for call in (lit, cube):
                self.assertEqual(call.kwargs['env'].get('CUBARIUM_FIGURE_WHY'), os.environ.get('CUBARIUM_FIGURE_WHY'))
            args = [str(a) for a in cube.args[0]]
            self.assertEqual(args[args.index('--figure-sun') + 1], 'per-cube')
            self.assertIn('--fine', args)
            lit_args = [str(a) for a in lit.args[0]]
            self.assertNotIn('--figure-sun', lit_args)
            self.assertEqual(lit_args[lit_args.index('--shadow') + 1], 'traced')

    def test_every_figure_probe_is_one_the_binary_knows(self):
        source = (ROOT / 'crates/cubarium-gpu/src/wgpu_backend/render_core/figure_why.rs').read_text()
        names = rust_strings(source, r'pub fn name\(self\) -> &\'static str \{(.*?)\n    \}')
        self.assertIn('no_draw', names, 'the pattern is stale')
        self.assertEqual(set(bench.FIGURE_WHY) - set(names), set())
        self.assertEqual(set(names) - set(bench.FIGURE_WHY), {'off'}, 'a probe has no bench arm')
        for probe in bench.FIGURE_WHY:
            self.assertIn(f'fw_{probe}', bench.ARMS)


class OrbitDistance(unittest.TestCase):
    """BENCH-DIST: `STEP4_LIGHT_DISTANCE` reaches every hosted_vram run as `--orbit-distance`,
    is absent from the command when unset, and light.json records it with each arm's reported
    distances (made-up lines: 947 asked, the opening 139)."""

    def commands(self, environ):
        with tempfile.TemporaryDirectory() as temp, mock.patch.dict(os.environ, environ, clear=False), \
                mock.patch.object(bench.subprocess, 'run', return_value=mock.Mock(returncode=0)) as run:
            out = Path(temp)
            for arm in ('lit', 'no_shadow'):
                bench.measure(out, arm, out / 'c.toml', out)
            return [[str(a) for a in call.args[0]] for call in run.call_args_list]

    def test_the_distance_is_passed_to_every_run(self):
        for argv in self.commands({'STEP4_LIGHT_DISTANCE': '947'}):
            self.assertEqual(argv.count('--orbit-distance'), 1)
            self.assertEqual(float(argv[argv.index('--orbit-distance') + 1]), 947.0)
            # After the `--` of run-study.py: an argument of hosted_vram, not of the launcher.
            self.assertGreater(argv.index('--orbit-distance'), argv.index('--'))

    def test_unset_or_empty_passes_nothing(self):
        with mock.patch.dict(os.environ, {}, clear=False):
            os.environ.pop('STEP4_LIGHT_DISTANCE', None)
            for argv in self.commands({}):
                self.assertNotIn('--orbit-distance', argv)
        for argv in self.commands({'STEP4_LIGHT_DISTANCE': ''}):
            self.assertNotIn('--orbit-distance', argv)

    def test_a_bad_distance_is_refused_before_a_run(self):
        for bad in ('0', '-5', 'far', 'inf', 'nan'):
            with self.subTest(bad=bad), self.assertRaises(ValueError):
                self.commands({'STEP4_LIGHT_DISTANCE': bad})

    def test_light_json_records_the_asked_distance_and_each_arms_report(self):
        with tempfile.TemporaryDirectory() as temp, mock.patch.dict(os.environ, {'STEP4_LIGHT_DISTANCE': '947'}):
            out = Path(temp)
            for arm, used in (('lit', 947.0), ('no_shadow', 946.5)):
                write_arm(out, arm, 10., {})
                log = out / f'{arm}.log'
                text = log.read_text()
                line = json.loads(text.split('LIGHT_FRAME ', 1)[1].split('\n', 1)[0])
                line.update(distance=used, opening_distance=139.25, asked_distance=947.0, eye_lift=0.0)
                log.write_text('LIGHT_FRAME ' + json.dumps(line) + '\n')
            bench.reduce(out, arms=('lit', 'no_shadow'))
            saved = json.loads((out / 'light.json').read_text())
        self.assertEqual(saved['orbit_distance'], 947.0)
        self.assertEqual(saved['distances']['lit'], {'distance': 947.0, 'opening_distance': 139.25,
                                                     'asked_distance': 947.0, 'eye_lift': 0.0})
        self.assertEqual(saved['distances']['no_shadow']['distance'], 946.5)

    def test_light_json_without_a_distance_records_none(self):
        with tempfile.TemporaryDirectory() as temp, mock.patch.dict(os.environ, {}, clear=False):
            os.environ.pop('STEP4_LIGHT_DISTANCE', None)
            out = Path(temp)
            write_arm(out, 'lit', 10., {})
            saved = bench.reduce(out, arms=('lit',))
        self.assertIsNone(saved['orbit_distance'])
        self.assertEqual(saved['distances']['lit']['distance'], None)
