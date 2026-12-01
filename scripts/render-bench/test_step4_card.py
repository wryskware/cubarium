"""BASE-3070: the step 4 light bench on a card other than the RTX 5090.

Oracles: the brief's requirements (the card's selector and name come from the environment, the
5090 stays the default, the RTX 5080 is never opened; a slower card may settle longer, never
shorter; a marched sun on the 3070 is reported rather than refused only when asked; an arm
that died is listed, not lost) and labd's lane table (`scripts/lab/labkit/core.py` GPU_DEVICES).
No GPU, no lab job.

    python3 -m unittest scripts/render-bench/test_step4_card.py
"""
import importlib.util
import json
from pathlib import Path
import re
import sys
import tempfile
from types import SimpleNamespace
import unittest
from unittest import mock

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
spec = importlib.util.spec_from_file_location('step4_light_card', HERE / 'step4-light-world5.py')
bench = importlib.util.module_from_spec(spec)
spec.loader.exec_module(bench)
light = importlib.util.spec_from_file_location('step4_light_fixtures', HERE / 'test_step4_light.py')
fixtures = importlib.util.module_from_spec(light)
light.loader.exec_module(fixtures)
SPECS = HERE


class Card(unittest.TestCase):
    def test_the_5090_is_the_default_and_its_environment_is_unchanged(self):
        card, env = bench.card_env({'HOME': '/h'})
        self.assertEqual(card, '5090')
        self.assertEqual(env, {'HOME': '/h', 'MESA_VK_DEVICE_SELECT': '10de:2b85!', 'CUBARIUM_GPU': '5090'})
        # An empty setting is no setting.
        self.assertEqual(bench.card_env({'STEP4_LIGHT_GPU': ''})[0], '5090')

    def test_the_3070_takes_its_own_selector_and_name_over_the_callers(self):
        card, env = bench.card_env({'STEP4_LIGHT_GPU': '3070', 'MESA_VK_DEVICE_SELECT': '10de:2b85!',
                                    'CUBARIUM_GPU': '5090'})
        self.assertEqual((card, env['MESA_VK_DEVICE_SELECT'], env['CUBARIUM_GPU']), ('3070', '10de:2484!', '3070'))

    def test_the_selectors_are_labds_and_the_5080_is_refused(self):
        lanes = (ROOT / 'scripts/lab/labkit/core.py').read_text()
        table = dict(re.findall(r'"(\d{4})": "(10de:[0-9a-f]{4}!)"', re.search(r'GPU_DEVICES = \{(.*?)\}', lanes).group(1)))
        for card, selector in bench.CARDS.items():
            self.assertEqual(selector, table[card], f'the bench and labd disagree on the {card}')
        for bad in ('5080', 'rtx', '3070 '):
            with self.subTest(bad=bad), self.assertRaises(ValueError):
                bench.card_env({'STEP4_LIGHT_GPU': bad})


class Settle(unittest.TestCase):
    def test_the_factor_lengthens_every_settle_and_never_shortens_one(self):
        for arm, (_, _, settle) in bench.ARMS.items():
            self.assertEqual(bench.settle_for(arm), settle)
            self.assertEqual(bench.settle_for(arm, 2), 2 * settle)
            self.assertEqual(bench.settle_for(arm, 1.5), round(1.5 * settle))
        for bad in (0.5, 0.0, -1.0, float('nan')):
            with self.subTest(bad=bad), self.assertRaises(ValueError):
                bench.settle_for('lit', bad)

    def test_the_command_line_takes_the_flags_and_keeps_the_old_form(self):
        old = bench.arguments(['run', '/x'])
        self.assertEqual((old.stage, old.out, old.binary, old.fixture, old.settle_factor, old.allow_march,
                          old.keep_going, old.gpu_snapshots, old.save), ('run', '/x', None, None, 1.0, False, False, False, str(bench.SAVE)))
        new = bench.arguments(['run', '/x', '--binary', '/b', '--save', '/s', '--fixture', '/f', '--settle-factor', '2',
                               '--allow-march', '--keep-going', '--gpu-snapshots'])
        self.assertEqual((new.binary, new.save, new.fixture, new.settle_factor, new.allow_march, new.keep_going,
                          new.gpu_snapshots), ('/b', '/s', '/f', 2.0, True, True, True))


class Reduce(unittest.TestCase):
    def arms(self, out, **kwargs):
        for arm in bench.ARMS:
            fixtures.write_arm(out, arm, 8.0, {'free_shade': 1.0}, **kwargs.get(arm, {}))

    def test_a_marched_sun_is_listed_when_allowed_and_refused_otherwise(self):
        with tempfile.TemporaryDirectory() as temp:
            out = Path(temp)
            # lit marched throughout; no_ao came up mid-run; terrain_sun traced; no_shadow has no sun.
            self.arms(out, lit=dict(hardware_sun=False, before=False), no_ao=dict(before=False),
                      no_shadow=dict(hardware_sun=False))
            with self.assertRaises(RuntimeError):
                bench.reduce(out)
            summary = bench.reduce(out, allow_march=True)
            self.assertEqual(set(summary['marched']), {'lit', 'no_ao'})
            self.assertIn('before the run', summary['marched']['no_ao'])
            self.assertIn('after the run', summary['marched']['lit'])
            self.assertEqual(set(summary['arms']), set(bench.DEFAULT_ARMS))
            self.assertEqual(json.loads((out / 'light.json').read_text())['marched'], summary['marched'])
        with tempfile.TemporaryDirectory() as temp:
            out = Path(temp)
            self.arms(out, no_shadow=dict(hardware_sun=False))
            self.assertNotIn('marched', bench.reduce(out, allow_march=True), 'every sun traced: nothing to report')

    def test_a_failed_arm_is_listed_with_its_status_and_the_rest_reduce(self):
        with tempfile.TemporaryDirectory() as temp:
            out = Path(temp)
            self.arms(out, no_shadow=dict(hardware_sun=False))
            (out / 'terrain_sun.log').write_text('hosted_vram: paused at tick 3\nSegmentation fault\n')
            (out / 'terrain_sun.rc').write_text('-11\n')
            summary = bench.reduce(out)
            self.assertEqual(summary['failed']['terrain_sun']['rc'], -11)
            self.assertIn('Segmentation fault', summary['failed']['terrain_sun']['tail'])
            self.assertNotIn('terrain_sun', summary['arms'])
            self.assertNotIn('terrain_sun', summary['lit_minus_arm_ms'])
            # Without its status file the same log is still refused: it is no recorded failure.
            (out / 'terrain_sun.rc').unlink()
            with self.assertRaises(RuntimeError):
                bench.reduce(out)
        with tempfile.TemporaryDirectory() as temp:
            out = Path(temp)
            self.arms(out, no_shadow=dict(hardware_sun=False))
            (out / 'lit.rc').write_text('-11\n')
            with self.assertRaises(RuntimeError) as caught:
                bench.reduce(out)
            self.assertIn('lit', str(caught.exception))

    def test_the_device_must_be_the_benchs_card(self):
        with tempfile.TemporaryDirectory() as temp:
            out = Path(temp)
            self.arms(out, no_shadow=dict(hardware_sun=False))
            for arm in bench.ARMS:
                (out / f'{arm}.json').write_text(json.dumps({'device': 'NVIDIA GeForce RTX 3070', 'peak': {'live_mib': 4000.0}}))
            self.assertEqual(bench.reduce(out, card='3070')['arms']['lit']['device'], 'NVIDIA GeForce RTX 3070')
            with self.assertRaises(RuntimeError):
                bench.reduce(out, card='5090')


@unittest.skipUnless(SPECS.is_dir(), 'the 3070 specs live in the main checkout')
class Specs(unittest.TestCase):
    RELAXED_ARMS = ('lit', 'plants_1x', 'plant_box_light', 'terrain_cap', 'no_fine',
                    'relaxed', 'relaxed_no_plant_shade')

    def test_each_3070_spec_opens_the_3070_and_stages_what_the_run_reads(self):
        for label, size, arms in (
            ('1440p', '2560x1440', bench.DEFAULT_ARMS),
            ('1080p', '1920x1080', bench.DEFAULT_ARMS),
            ('720p', '1280x720', bench.DEFAULT_ARMS),
            ('1440p-relaxed', '2560x1440', self.RELAXED_ARMS),
        ):
            name = f'step4-light-world5-{label}-3070.json'
            with self.subTest(name=name):
                s = json.loads((SPECS / name).read_text())
                self.assertEqual(s['gpu'], '3070')
                self.assertEqual(bench.card_env(s['env'])[1]['MESA_VK_DEVICE_SELECT'], s['env']['MESA_VK_DEVICE_SELECT'])
                self.assertEqual(s['env']['STEP4_LIGHT_SIZE'], size)
                self.assertEqual(s['binary']['features'], ['rtx'], 'without rtx no device asks for ray queries: every sun marches')
                self.assertEqual(s['binary']['example'], bench.BINARY)
                # The staged script's ROOT (two folders up) is the fixture, so its config/ and
                # scripts/run-study.py are the staged ones.
                staged = set(s['files'].values())
                fixture = s['argv'][s['argv'].index('--fixture') + 1]
                script = s['argv'][1]
                self.assertIn(script, staged)
                self.assertEqual(str(Path(script).parents[2]), fixture)
                for need in ('scripts/run-study.py', 'config', 'assets'):
                    self.assertIn(f'{fixture}/{need}', staged)
                self.assertIn(s['argv'][s['argv'].index('--save') + 1], staged)
                for art in re.findall(r'"(art/gen/runs/[^"]+)"', (ROOT / 'crates/cubarium-voxel/src/registry.rs').read_text()
                                      + (ROOT / 'crates/cubarium/src/voxel/buildings.rs').read_text()):
                    self.assertIn(f'{fixture}/{art}', staged, f'the app reads {art}')
                for source in s['files']:
                    self.assertTrue((ROOT / source).exists(), source)
                # One phase: labd times only on the 5090, so `run` is the job's own command, with
                # the 3070's flags.
                self.assertNotIn('timing', s)
                with mock.patch.dict(bench.os.environ, s['env'], clear=True):
                    run = bench.arguments(s['argv'][2:])
                self.assertEqual(run.stage, 'run')
                self.assertEqual(run.arms, arms)
                self.assertEqual(run.binary, '{bin}')
                self.assertGreaterEqual(run.settle_factor, 1)
                self.assertTrue(run.allow_march and run.keep_going)

    def test_new_specs_validate_and_plan_their_binary_and_run_phases(self):
        with mock.patch.object(sys, 'path', [str(ROOT / 'scripts/lab'), *sys.path]):
            from labkit.core import Context
            from labkit.kinds.command import Command
        ctx = Context(SimpleNamespace(repo=ROOT))
        kind = Command()
        for label, card in (('720p', '3070'), ('1440p-relaxed', '3070'), ('1440p-relaxed', '5090')):
            name = f'step4-light-world5-{label}-{card}.json'
            with self.subTest(name=name):
                s = json.loads((SPECS / name).read_text())
                s['_cwd'] = str(ROOT)
                tasks = kind.plan(SimpleNamespace(spec=kind.validate(s, ctx), out=Path('/job/out')), ctx)
                self.assertEqual(Path(s['binary']['tree']), ROOT)
                self.assertTrue(s['binary']['pinned'])
                if card == '5090':
                    self.assertEqual([task.name for task in tasks], ['run', 'run-timing'])
                    self.assertFalse(tasks[-1].gpu_share)
                    self.assertEqual(s['env']['STEP4_LIGHT_SIZE'], '2560x1440')
                    self.assertEqual(bench.card_env(s['env'])[1]['MESA_VK_DEVICE_SELECT'],
                                     s['env']['MESA_VK_DEVICE_SELECT'])
                    self.assertEqual(tasks[-1].cwd, str(ROOT))
                    self.assertTrue(bench.SAVE.is_dir())
                    for name in ('scripts/run-study.py', 'config/desktop/terrarium-wide.toml', 'assets'):
                        self.assertTrue((ROOT / name).exists(), name)
                    self.assertTrue((bench.primary() / 'art').is_dir())
                else:
                    self.assertEqual([task.name for task in tasks], ['run'])
                    self.assertEqual(tasks[0].cwd, '{job}/inputs/tree')
                for task in tasks:
                    self.assertEqual(task.gpu, card)
                    self.assertEqual(len(task.inputs), 1)
                    with mock.patch.dict(bench.os.environ, s['env'], clear=True):
                        args = bench.arguments(task.argv[2:])
                    self.assertEqual(args.binary, '{input:' + task.inputs[0] + '}')
                    self.assertEqual(args.arms, bench.DEFAULT_ARMS if label == '720p' else self.RELAXED_ARMS)
                self.assertEqual(args.stage, 'run')
                self.assertEqual(tasks[-1].done_marker, 'world5/light.json')


if __name__ == '__main__':
    unittest.main()
