"""scripts/merge-checks/submit.py picks the GPU jobs' card at submit time (LAB-UNBLOCK, 2026-12-06).
Expectations from the brief: the 5090 if it has the VRAM free now, else the first fallback that fits in
the order 5080 (allow marker present and the app closed), 3080 Ti, 3070 (only when the ask fits 8 GB);
none: the 5090, where labd's own fallback decides. A named card is kept and never moves; an auto 5090
may still move. Probes are fakes (no nvidia-smi, ssh or pgrep runs).
"""

import importlib.util
from pathlib import Path
import tempfile
import unittest

SUBMIT = Path(__file__).resolve().parents[2] / "merge-checks" / "submit.py"
spec = importlib.util.spec_from_file_location("merge_check_submit", SUBMIT)
submit = importlib.util.module_from_spec(spec)
spec.loader.exec_module(submit)

ADDRESSES = {"vesper": "vesper.local", "wardian": "wardian.local"}


class LaneChoiceTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.allow = Path(self.temp.name) / "allow-5080"
        self.free = {"5090": 30.0, "5080": 12.0, "3080ti": 15.0, "3070": 7.5}
        self.app = False
        self.asked = []

    def probe(self, lane, address=None):
        self.asked.append((lane, address))
        return self.free[lane]

    def choose(self, vram=4):
        return submit.choose_lane(vram, free=self.probe, app=lambda: self.app, allow=self.allow,
                                  addresses=ADDRESSES)

    def test_the_5090_with_room_is_chosen_and_nothing_else_is_asked(self):
        self.allow.touch()
        lane, why = self.choose()
        self.assertEqual(lane, "5090")
        self.assertEqual(self.asked, [("5090", None)])
        self.assertIn("30.0 GiB free", why)

    def test_exactly_the_job_plus_the_reserve_is_enough(self):
        self.free["5090"] = 7.0   # 4 + 3
        self.assertEqual(self.choose()[0], "5090")
        self.free["5090"] = 6.9
        self.assertNotEqual(self.choose()[0], "5090")

    def test_a_full_5090_falls_back_in_order(self):
        self.free["5090"] = 1.0
        self.allow.touch()
        self.assertEqual(self.choose()[0], "5080")
        self.app = True                 # Wrysk plays: the display card is his
        self.assertEqual(self.choose()[0], "3080ti")
        self.app = False
        self.allow.unlink()             # the marker gone: closed to agents
        lane, why = self.choose()
        self.assertEqual(lane, "3080ti")
        self.assertIn("no allow-5080", why)
        self.assertIn(("3080ti", "vesper.local"), self.asked)
        self.free["3080ti"] = None      # the laptop asleep or away
        self.assertEqual(self.choose()[0], "3070")
        self.assertIn(("3070", "wardian.local"), self.asked)

    def test_the_3070_only_when_the_ask_fits_its_8_gb(self):
        self.free.update({"5090": 1.0, "3080ti": 2.0, "3070": 30.0})
        lane, why = self.choose(vram=6)   # 6 + 3 > 8
        self.assertEqual(lane, "5090")
        self.assertIn("3070: 9 GiB does not fit its 8 GB", why)
        self.assertNotIn(("3070", "wardian.local"), self.asked)

    def test_no_card_with_room_leaves_it_on_the_5090_for_labd(self):
        self.free.update({"5090": 1.0, "3080ti": 2.0, "3070": 1.0})
        self.allow.touch()
        self.free["5080"] = 3.0
        lane, why = self.choose()
        self.assertEqual(lane, "5090")
        self.assertIn("labd waits on the 5090", why)

    def test_the_specs_name_the_lane_and_only_an_auto_5090_may_move(self):
        cases = {("5090", False): dict(gpu="5090", gpu_share=True, gpu_fallback=True),
                 ("5090", True): dict(gpu="5090", gpu_share=True, gpu_fallback=False),
                 ("3080ti", False): dict(gpu="3080ti", hosts=["vesper"]),
                 ("3070", True): dict(gpu="3070", hosts=["wardian"])}
        for (card, named), want in cases.items():
            with self.subTest(card=card, named=named):
                lane = lane_of(card, named)
                for key, value in want.items():
                    self.assertEqual(lane[key], value)
                if card != "5090":
                    self.assertEqual(lane["env"]["CUBARIUM_TEST_GPU_LANE"], card)
                    self.assertEqual(lane["env"]["MESA_VK_DEVICE_SELECT"], submit.GPU_DEVICES[card])


def lane_of(card, named):
    """The render job's lane fields as submit.specs writes them (git reads stubbed)."""
    real = submit.gpu_filter, submit.changed
    submit.gpu_filter = lambda repo, sha: "package(cubarium-gpu)"
    submit.changed = lambda repo, base, sha, paths: ["crates/cubarium-gpu/src/lib.rs"]
    try:
        with tempfile.TemporaryDirectory() as out:
            specs, _ = submit.specs(Path("."), "a" * 40, "t", "b" * 40, "yes", Path(out), Path(out), card, named)
    finally:
        submit.gpu_filter, submit.changed = real
    render = specs["render"]
    return {k: render[k] for k in ("gpu", "gpu_share", "gpu_fallback", "hosts", "env") if k in render}
