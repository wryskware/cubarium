"""Only the named whole panels with independently unstable baselines bypass parity."""

from pathlib import Path
import tempfile
import unittest

from PIL import Image

from packages.tlas_dirty import compare


class TlasDirtyCompareTests(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.out = Path(self.tmp.name)
        for arm in ('base1', 'tip', 'base2'):
            for resolution in ('1080p', '4k'):
                for example, group, names in [
                    ('free_water_capture', 'frames', [f'frame-{i}.png' for i in range(9)]),
                    ('wrap_capture', 'panels', ['whole-ring.png', 'whole-torus.png'] +
                     [f'panel-{i}.png' for i in range(8)]),
                ]:
                    folder = self.out / arm / resolution / example / group
                    folder.mkdir(parents=True)
                    for name in names:
                        self.paint(folder / name, 0)

    def paint(self, path, value):
        Image.new('RGBA', (1, 1), (value, 0, 0, 255)).save(path)

    def test_identical_panels_pass_without_exclusions(self):
        self.assertEqual(compare(self.out), [])
        self.assertNotIn('DIFFER', (self.out / 'compare.txt').read_text())

    def test_each_allowed_panel_requires_its_own_unstable_baseline(self):
        for name in ('whole-ring.png', 'whole-torus.png'):
            with self.subTest(name=name):
                for arm, value in [('base2', 1), ('tip', 2)]:
                    self.paint(self.out / arm / '4k/wrap_capture/panels' / name, value)
                self.assertEqual(compare(self.out), [f'4k/wrap_capture/{name}'])
                report = (self.out / 'compare.txt').read_text()
                self.assertEqual(report.count('NOISE (base1 != base2'), 2)
                self.assertIn('differing_pixels=1', report)
                for arm in ('base2', 'tip'):
                    self.paint(self.out / arm / '4k/wrap_capture/panels' / name, 0)

    def test_stable_baseline_never_excuses_a_tip_difference(self):
        self.paint(self.out / 'tip/4k/wrap_capture/panels/whole-ring.png', 1)
        with self.assertRaisesRegex(ValueError, 'PNG parity failed'):
            compare(self.out)
        self.assertNotIn('NOISE', (self.out / 'compare.txt').read_text())

    def test_other_panels_fail_even_with_baseline_noise(self):
        for panel in ('1080p/wrap_capture/panels/whole-ring.png',
                      '4k/wrap_capture/panels/panel-0.png',
                      '4k/free_water_capture/frames/frame-0.png'):
            with self.subTest(panel=panel):
                self.paint(self.out / 'base2' / panel, 1)
                with self.assertRaisesRegex(ValueError, 'PNG parity failed'):
                    compare(self.out)
                self.paint(self.out / 'base2' / panel, 0)


if __name__ == '__main__':
    unittest.main()
