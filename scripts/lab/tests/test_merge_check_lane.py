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
    shards = [v for k, v in specs.items() if submit.job_kind_of(k) == "render"]
    render = shards[0]
    assert all({k: v for k, v in s.items() if k not in ("name", "command")}
               == {k: v for k, v in render.items() if k not in ("name", "command")} for s in shards)
    return {k: render[k] for k in ("gpu", "gpu_share", "gpu_fallback", "hosts", "env") if k in render}


class RenderShardTests(unittest.TestCase):
    """RENDER-OFFDESK (2026-12-07): the render suite runs its ~1950 device tests one at a time, about
    85 min on the 5090 and hours on the laptop cards, and two checks were stopped at the old 90 min
    cap. Split into N shards (nextest --partition hash:K/N), each a job on any card, every shard's cap
    must hold its share on the slowest card measured (the 3080 Ti: 1337 tests in 9041 s)."""

    def render_specs(self, shards):
        real = submit.gpu_filter, submit.changed
        submit.gpu_filter = lambda repo, sha: "package(cubarium-gpu)"
        submit.changed = lambda repo, base, sha, paths: ["crates/cubarium-gpu/src/lib.rs"]
        try:
            with tempfile.TemporaryDirectory() as out:
                specs, notes = submit.specs(Path("."), "a" * 40, "t", "b" * 40, "yes", Path(out), Path(out),
                                            "any", False, shards)
        finally:
            submit.gpu_filter, submit.changed = real
        return {k: v for k, v in specs.items() if submit.job_kind_of(k) == "render"}

    def test_four_shards_are_four_jobs_that_partition_the_same_suite(self):
        render = self.render_specs(4)
        self.assertEqual(sorted(s["name"] for s in render.values()),
                         ["t-render-1of4", "t-render-2of4", "t-render-3of4", "t-render-4of4"])
        parts = []
        for spec in render.values():
            command = spec["command"]
            at = command.index("--partition")
            parts.append(command[at + 1])
            # the rest of the command is the one-job suite's: same packages, same device-test filter
            self.assertEqual(command[:at], self.render_specs(1)["render"]["command"])
            self.assertIs(spec["gpu"], True)          # any card, never one named
            self.assertEqual(spec["confine"], "refuse")
        # hash, not count: a revived shard keeps its own tests when the passed ones are filtered out
        self.assertEqual(sorted(parts), ["hash:1/4", "hash:2/4", "hash:3/4", "hash:4/4"])

    def test_one_shard_is_the_old_single_job(self):
        render = self.render_specs(1)
        self.assertEqual(list(render), ["render"])
        self.assertNotIn("--partition", render["render"]["command"])

    def test_each_shards_cap_holds_its_share_on_the_slowest_measured_card(self):
        slow_s = 9041 / 1337          # vesper's 3080 Ti, 2026-12-07
        for shards in (1, 2, 4, 6):
            with self.subTest(shards=shards):
                est_h, timeout_h = submit.render_hours(shards)
                share_h = submit.RENDER_TESTS / shards * slow_s / 3600
                self.assertGreater(timeout_h, share_h)
                self.assertLess(est_h, timeout_h)
        # the old single job's 90 min cap could not hold the suite even on the 5090 (4916 s of tests
        # plus the build reached it on 2026-12-07); one job's cap now does
        self.assertGreater(submit.render_hours(1)[1], 4916 / 3600 * 1.2)

    def test_only_render_names_every_shard(self):
        self.assertEqual({submit.job_kind_of(k) for k in ("render", "render-1of4", "render-4of4")}, {"render"})
        self.assertEqual(submit.job_kind_of("godot"), "godot")


class RenderParallelTests(unittest.TestCase):
    """RENDER-PAR (2026-12-07): the render check runs several device tests at once under nextest's
    `render` profile. How many follows the card's memory: never more than its memory holds beside labd's
    reserve at the measured per-test peak, at least one, and the job asks labd for that much."""

    def shards(self, card="any", named=False):
        real = submit.gpu_filter, submit.changed
        submit.gpu_filter = lambda repo, sha: "package(cubarium-gpu)"
        submit.changed = lambda repo, base, sha, paths: ["crates/cubarium-gpu/src/lib.rs"]
        try:
            with tempfile.TemporaryDirectory() as out:
                specs, _ = submit.specs(Path("."), "a" * 40, "t", "b" * 40, "yes", Path(out), Path(out),
                                        card, named, 4)
        finally:
            submit.gpu_filter, submit.changed = real
        return [v for k, v in specs.items() if submit.job_kind_of(k) == "render"]

    def test_each_shard_runs_the_render_profile_and_asks_for_the_memory_of_its_tests(self):
        for card, named in (("any", False), ("5090", True), ("3080ti", True), ("3070", True)):
            with self.subTest(card=card):
                for spec in self.shards(card, named):
                    command = spec["command"]
                    self.assertEqual(command[command.index("--profile") + 1], "render")
                    self.assertEqual(command[command.index("-E") + 1], "package(cubarium-gpu)")
                    n = int(spec["env"]["NEXTEST_TEST_THREADS"])
                    self.assertGreaterEqual(n, 1)
                    self.assertGreaterEqual(spec["vram_gb"] + 1e-9, n * submit.TEST_VRAM_GB)

    def test_the_count_fits_the_card_and_grows_with_its_memory(self):
        counts = {card: submit.render_threads(card) for card in submit.CARD_GB}
        for card, n in counts.items():
            self.assertGreaterEqual(n, 1)
            self.assertLessEqual(n * submit.TEST_VRAM_GB + submit.RESERVE_GB, submit.CARD_GB[card], card)
        self.assertLessEqual(counts["3070"], counts["3080ti"])
        self.assertLessEqual(counts["3080ti"], counts["5090"])
        self.assertGreater(counts["5090"], 1)        # the point: not one at a time
        # any card: the smallest card can still take the job beside the reserve
        any_n = submit.render_threads("any")
        self.assertLessEqual(any_n * submit.TEST_VRAM_GB + submit.RESERVE_GB, min(submit.CARD_GB.values()))

    def test_the_render_profile_takes_the_group_out_and_plain_runs_stay_one_at_a_time(self):
        import tomllib
        config = tomllib.loads((Path(__file__).resolve().parents[3] / ".config/nextest.toml").read_text())
        self.assertEqual(config["test-groups"]["gpu"]["max-threads"], 1)
        render = config["profile"]["render"]
        self.assertTrue(any(o.get("filter") == "all()" and o.get("test-group") == "@global"
                            for o in render["overrides"]))
        # the shader cache reaches both profiles' tests
        for profile in ("default", "render"):
            self.assertTrue(any(s.get("setup") == "gpu-shader-cache" for s in config["profile"][profile]["scripts"]))
