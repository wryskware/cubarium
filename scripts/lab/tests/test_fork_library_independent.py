"""Requirement-led fork-library checks; fake saves/probes, no daemon or simulation.

The fixture values are invented, not today's ecological defaults. External binary
probes are faked; publication, selection, preflight guards, task construction and
progress/identity checks run their real implementations.
"""

import copy
import csv
import hashlib
import json
from pathlib import Path
import sys
import tempfile
from types import SimpleNamespace
import tomllib
import unittest
from unittest.mock import Mock, patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from labkit import census_resume, library
from labkit.core import Abort, Context, Spawn, SpecError
from labkit.kinds import ab


SAVED = {"world.width": 19, "world.free_flow_deadband": 0.125,
         "world.water_sleep.enabled": False, "flora.rate": 2, "flora.enabled": True,
         "fauna.energy": 3, "fauna.diet": [2, 4], "fauna.mode": "wander"}


def dump(path, values):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text("".join(f"{key} = {json.dumps(value)}\n" for key, value in values.items()))


def census(path, rows):
    path.parent.mkdir(parents=True, exist_ok=True)
    with path.open("w", newline="") as stream:
        writer = csv.writer(stream)
        writer.writerow(["sim_min", "stands_test", "animals_test", "founders_test", "flux"])
        writer.writerows(rows)


class ForkLibraryIndependentTests(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory(prefix="fork-library-independent-")
        self.addCleanup(self.tmp.cleanup)
        self.root = Path(self.tmp.name)
        self.kind = ab.AB()
        self.ctx = Context(SimpleNamespace(repo=self.root))
        self.expanded = self.root / "grown.toml"
        dump(self.expanded, SAVED)
        self.sources = [self.source(seed) for seed in (17, 29)]
        self.generation, self.manifest = self.publish("first")
        self.fresh = {"main": dict(SAVED, **{"flora.rate": 7, "fauna.energy": 11}),
                      "tip": dict(SAVED, **{"flora.rate": 7, "fauna.energy": 13})}
        self.refuse = False
        self.probes = []

    def source(self, seed, status="minute=120 state=done check=check m0-3 ok", failed=False):
        root = self.root / "sources" / str(seed)
        run = root / "run"
        for minute in (60, 120):
            checkpoint = run / "ckpt" / f"m{minute:06d}"
            checkpoint.mkdir(parents=True)
            (checkpoint / "minute").write_text(str(minute))
            for name in ("world", "flora", "fauna"):
                (checkpoint / f"{name}.bin").write_bytes(f"fake {seed} {minute} {name}".encode())
        (run / "status").write_text(status)
        if failed:
            (run / "FAILED").write_text("liveness failed")
        census(root / "census.csv", [(m, seed, m, 4, 0) for m in (60, 120)])
        return dict(seed=seed, runs=[run], census=root / "census.csv")

    def publish(self, name, sources=None, ages=(60, 120)):
        return library.publish(self.root / "libraries", "fixture", name,
                               self.sources if sources is None else sources, ages,
                               "a" * 40, "config/fixture.toml", "fixture-config-hash",
                               self.expanded, "independent fake save")

    def spec(self, **overrides):
        spec = dict(config_path="config/fixture.toml", seeds="17,29", hours=1,
                    early_minute=5, early_read=False,
                    start_library=dict(path=str(self.generation.parent), ages=[60, 120]),
                    arms={name: dict(tree=str(self.root), commit=letter * 40, pinned=True,
                                     bin=str(self.root / f"{name}-binary"), threads=i + 1)
                          for i, (name, letter) in enumerate((("main", "b"), ("tip", "c")))})
        spec.update(overrides)
        return self.kind.validate(spec, self.ctx)

    def job(self, spec=None):
        out = self.root / "job"
        out.mkdir(exist_ok=True)
        return SimpleNamespace(id="fixture-job", out=out, spec=spec or self.spec(), state={}, inputs={}, tasks={})

    def probe(self, command, target, log):
        self.probes.append(list(command))
        name = next(n for n in self.fresh if str(self.root / f"{n}-binary") in command)
        load = next((a[5:] for a in command if a.startswith("load=")), None)
        values = copy.deepcopy(SAVED if load else self.fresh[name])
        if load:
            if self.refuse:
                raise ab.abtool.GuardError("incompatible fake save schema")
            if Path(load).name == "m000120":
                values["flora.rate"] = 7
        for arg in command:
            if arg.startswith("set="):
                key, value = arg[4:].split("=", 1)
                values[key] = tomllib.loads("value=" + value)["value"]
            elif arg.startswith("water_deadband="):
                values["world.free_flow_deadband"] = float(arg.split("=", 1)[1])
            elif arg.startswith("water_backend="):
                values["world.water_backend"] = arg.split("=", 1)[1]
            elif arg.startswith("water_sleep="):
                values["world.water_sleep.enabled"] = arg.endswith("=on")
        dump(target, values)
        return tomllib.loads(target.read_text())

    def preflight(self, job):
        # Only the Git/config and executable boundaries are replaced. Both preflight
        # implementations and the parameter comparison/serialization stay real.
        config = self.root / "config/fixture.toml"
        dump(config, {})
        arms = {n: dict(a, binary=a["bin"], binary_sha256="same-fake-binary",
                        config_path=str(config), commands=[])
                for n, a in job.spec["arms"].items()}
        for name in arms:
            (job.out / name).mkdir(exist_ok=True)

        def expansion(command, **kwargs):
            target = next(a[7:] for a in command if a.startswith("expand="))
            Path(target).write_text("gene = []\n")
            return SimpleNamespace(returncode=0, stdout="", stderr="")

        with patch.object(ab.abtool, "arm_inputs", return_value=arms), \
                patch.object(ab, "pinned_config", return_value=config), \
                patch.object(ab.abtool, "unchanged"), \
                patch.object(ab.abtool.subprocess, "run", side_effect=expansion), \
                patch.object(ab.abtool, "parameter_probe", side_effect=self.probe):
            return self.kind.preflight(job, self.ctx)

    def early_views(self, job):
        tasks = self.kind.stage_tasks(job, self.ctx, "early", 5 / 60, self.kind.binaries(job, self.ctx))
        for task in tasks:
            name, unit = task.meta["arm"], str(task.meta["seed"])
            save = job.spec["start_library"]["saves"][unit]
            root = Path(task.outputs)
            checkpoint = root / "run/ckpt" / f"m{save['minute'] + 5:06d}"
            checkpoint.mkdir(parents=True, exist_ok=True)
            (checkpoint / "minute").write_text(str(save["minute"] + 5))
            (root / "run/args").write_text(job.state["arms"][name]["binary"] + "\n")
            (root / "err.log").write_text(f"loaded {save['dir']} at minute {save['minute']}: fixture\n")
            census(root / "census.csv", [(save["minute"], save["seed"], save["minute"], 4, 999)])
            dump(root / "params.toml", self.fresh[name])
            job.tasks[task.name] = SimpleNamespace(name=task.name, task=task, out=root, state="done", reason="")
        return list(job.tasks.values())

    def progress(self, job, views):
        with patch.object(ab.abtool, "unchanged"):
            return self.kind.progress(job, views[0], self.ctx)

    def test_publication_requires_liveness_through_save(self):
        cases = [(41, 59, "failed", True, False), (42, 60, "failed", True, False),
                 (43, 60, "done", False, True), (44, 90, "failed", True, True)]
        for seed, at, state, failed, expected in cases:
            with self.subTest(seed=seed, at=at):
                check = "check m0-3 ok" if not failed else "check m60-90 failed: no movement"
                source = self.source(seed, f"minute={at} state={state} check={check}", failed)
                generation, manifest = self.publish(f"case-{seed}", [source], [60])
                self.assertEqual(bool(manifest["saves"]), expected)
                if expected:
                    save = manifest["saves"][0]
                    recorded = json.loads((generation / save["dir"] / "save.json").read_text())
                    self.assertEqual(recorded, save)
                    self.assertEqual(save["verdict"], "pass")
                    self.assertEqual(save["state"], {"stands_test": str(seed), "animals_test": "60", "founders_test": "4"})
                    self.assertEqual(save["expanded_config_sha256"], hashlib.sha256(self.expanded.read_bytes()).hexdigest())
                    self.assertIn(f"s{seed}@m60", library.listing(generation.parent.parent))
                else:
                    self.assertEqual(len(manifest["refused"]), 1)
                    self.assertFalse((generation / f"s{seed}").exists())
                    self.assertNotIn(f"s{seed}@m60", library.listing(generation.parent.parent))
                    with self.assertRaisesRegex(library.LibraryError, "no passing save"):
                        library.select(manifest, generation, [seed], [60])

    def test_pairing_nearest_save_and_tolerance(self):
        spec = self.spec(start_library=dict(path=str(self.generation.parent), ages=[66, 114], tolerance_min=6))
        job = self.job(spec)
        tasks = self.kind.stage_tasks(job, self.ctx, "early", 5 / 60, self.kind.binaries(job, self.ctx))
        seen = {}
        for task in tasks:
            unit = str(task.meta["seed"])
            seed, age = map(int, unit.split("a"))
            expected = self.generation / f"s{seed}" / f"m{60 if age == 66 else 120:06d}"
            loads = [a[5:] for a in task.argv if a.startswith("load=")]
            self.assertEqual(loads, [str(expected)])
            self.assertIn(str(expected), task.files)
            seen.setdefault(unit, []).extend(loads)
        self.assertEqual(len(tasks), 8)
        self.assertTrue(all(len(v) == 2 and len(set(v)) == 1 for v in seen.values()))
        self.assertEqual(len({v[0] for v in seen.values()}), 4)
        with self.assertRaisesRegex(SpecError, "within 6 min"):
            self.spec(start_library=dict(path=str(self.generation.parent), ages=[67], tolerance_min=6))

    def test_distinct_ages_never_alias_one_save(self):
        # Both are in tolerance of m60. Refusing the ambiguous request is acceptable;
        # silently treating one world as two age units violates requirement 2.
        try:
            spec = self.spec(start_library=dict(path=str(self.generation.parent), ages=[60, 61]))
        except SpecError:
            return
        paths = [s["dir"] for s in spec["start_library"]["saves"].values()]
        self.assertEqual(len(paths), len(set(paths)), "different ages share a save")

    def test_submit_pins_generation_across_republication(self):
        submitted = json.loads(json.dumps(self.spec()))  # persisted queued spec
        expected = copy.deepcopy(submitted["start_library"])
        newer, _ = self.publish("second")
        self.assertEqual(library.resolve(self.generation.parent), newer)
        job = self.job(self.kind.validate(submitted, self.ctx))  # restart/revalidation
        self.assertEqual(job.spec["start_library"], expected)
        tasks = self.kind.stage_tasks(job, self.ctx, "early", 5 / 60, self.kind.binaries(job, self.ctx))
        for task in tasks:
            wanted = expected["saves"][str(task.meta["seed"])]["dir"]
            self.assertIn(f"load={wanted}", task.argv)
            self.assertIn(wanted, task.files)

    def test_preflight_sets_exact_changed_values_per_arm_and_save(self):
        job = self.job()
        self.assertIsNone(self.preflight(job))
        tasks = self.kind.stage_tasks(job, self.ctx, "early", 5 / 60, self.kind.binaries(job, self.ctx))
        for task in tasks:
            name, unit = task.meta["arm"], str(task.meta["seed"])
            expected = [f"set=fauna.energy={11 if name == 'main' else 13}"]
            if unit.endswith("a60"):
                expected.append("set=flora.rate=7")
            actual = json.loads(self.kind.fork_args(job, name, unit).read_text())
            self.assertCountEqual(actual, expected + ["water_backend=cpu"])
            expanded = census_resume.expand(task.argv)
            self.assertCountEqual([a for a in expanded if a.startswith("set=")], expected)
            self.assertEqual(task.argv[:2], ["{python}", "{lab}/census_resume.py"])

    def test_world_changes_refuse_or_use_only_allowed_load_numerics(self):
        original = copy.deepcopy(self.fresh)
        for case, message in (("between-arms", "found fresh"), ("drift", "library needs a regrow")):
            with self.subTest(case=case):
                self.fresh = {n: copy.deepcopy(original["main"]) for n in original}
                self.fresh["tip"]["world.width"] = 23
                if case == "drift":
                    self.fresh["main"]["world.width"] = 23
                result = self.preflight(self.job())
                self.assertIsInstance(result, Abort)
                self.assertIn(message, result.reason)
        self.fresh = copy.deepcopy(original)
        for values in self.fresh.values():
            values.update({"world.water_sleep.enabled": True, "world.free_flow_deadband": 0.25})
        job = self.job()
        self.assertIsNone(self.preflight(job))
        for name in self.fresh:
            for unit in job.spec["seed_list"]:
                args = json.loads(self.kind.fork_args(job, name, unit).read_text())
                self.assertCountEqual([a for a in args if not a.startswith("set=")],
                                      ["water_sleep=on", "water_deadband=0.25", "water_backend=cpu"])

    def gpu_job(self):
        # Binaries before GPU-WATER-DEFAULT omit the CPU variant; tip differs only in backend.
        self.fresh["tip"] = dict(self.fresh["main"], **{"world.water_backend": "gpu"})
        spec = self.spec(expect=["world.water_backend"])
        spec["arms"]["tip"]["gpu"] = "5090"
        return self.job(spec)

    def test_water_backend_is_per_arm_and_expect_proves_the_difference(self):
        job = self.gpu_job()
        self.assertIsNone(self.preflight(job))
        manifest = json.loads((job.out / "ab.json").read_text())
        self.assertEqual(manifest["diff"]["tip"], {"world.water_backend": ["cpu", "gpu"]})
        for name in self.fresh:
            wanted = "gpu" if name == "tip" else "cpu"
            for unit in job.spec["seed_list"]:
                extra = json.loads(self.kind.fork_args(job, name, unit).read_text())
                self.assertEqual([a for a in extra if a.startswith("water_backend=")], [f"water_backend={wanted}"])
                self.assertFalse(any(a.startswith("set=world.") for a in extra))
        views = self.early_views(job)
        for view in views:
            expanded = census_resume.expand(view.task.argv)
            wanted = "gpu" if view.task.meta["arm"] == "tip" else "cpu"
            self.assertIn(f"water_backend={wanted}", expanded)
        self.assertIsInstance(self.progress(job, views), Spawn)
        tip = next(v for v in views if v.task.meta["arm"] == "tip")
        dump(tip.out / "params.toml", self.fresh["main"])
        result = self.progress(job, views)
        self.assertIsInstance(result, Abort)
        self.assertIn("world.water_backend", result.reason)

    def test_gpu_arm_reserves_5090_for_early_and_continuation_tasks(self):
        job = self.gpu_job()
        self.assertIsNone(self.preflight(job))
        views = self.early_views(job)
        continuation = self.progress(job, views)
        self.assertIsInstance(continuation, Spawn)
        for tasks in ([v.task for v in views], continuation.tasks):
            self.assertEqual([t.meta["arm"] for t in tasks], ["main", "tip"] * 4)
            for task in tasks:
                if task.meta["arm"] == "tip":
                    self.assertEqual(task.gpu, "5090")
                    self.assertTrue(task.gpu_share)
                    self.assertEqual(task.vram_gb, 1)
                    self.assertEqual(task.env["MESA_VK_DEVICE_SELECT"], "10de:2b85!")
                    self.assertEqual(task.env["CUBARIUM_GPU"], "5090")
                    self.assertEqual(task.env["CUBARIUM_WATER_GPU"], "on")
                else:
                    self.assertFalse(task.gpu)
                    self.assertFalse(task.gpu_share)
                    self.assertIsNone(task.vram_gb)
                    self.assertEqual(task.env, {})

    def test_parameter_probe_disables_gpu_even_when_inherited_env_enables_it(self):
        target = self.root / "probe.toml"
        dump(target, SAVED)
        process = Mock(pid=999999999)
        process.poll.return_value = None
        with patch.dict(ab.abtool.os.environ, {"CUBARIUM_WATER_GPU": "on"}), \
                patch.object(ab.abtool.subprocess, "Popen", return_value=process) as popen:
            data = ab.abtool.parameter_probe(["fake-census"], target, self.root / "probe.log")
        self.assertIn("world", data)
        self.assertEqual(popen.call_args.kwargs["env"]["CUBARIUM_WATER_GPU"], "off")
        process.terminate.assert_called_once()

    def test_gpu_water_without_lane_is_refused_before_load_probes(self):
        job = self.gpu_job()
        del job.spec["arms"]["tip"]["gpu"]
        result = self.preflight(job)
        self.assertIsInstance(result, Abort)
        self.assertIn('GPU water requires gpu = "5090"', result.reason)
        self.assertFalse(any(a.startswith("load=") for command in self.probes for a in command))

    def both_gpu_job(self):
        # GPU-WATER-DEFAULT: the default backend is GPU, so both arms resolve to it.
        for name in self.fresh:
            self.fresh[name] = dict(self.fresh[name], **{"world.water_backend": "gpu"})
        return self.job(self.spec())

    def test_arms_both_on_gpu_water_without_the_lane_run_alike_on_the_cpu(self):
        job = self.both_gpu_job()
        self.assertIsNone(self.preflight(job))
        for view in self.early_views(job):
            self.assertFalse(view.task.gpu)
            self.assertNotEqual(view.task.env.get("CUBARIUM_WATER_GPU"), "on")

    def test_one_gpu_arm_on_the_lane_needs_every_gpu_arm_on_it(self):
        job = self.both_gpu_job()
        job.spec["arms"]["tip"]["gpu"] = "5090"
        result = self.preflight(job)
        self.assertIsInstance(result, Abort)
        self.assertIn('arm main: GPU water requires gpu = "5090"', result.reason)

    def test_display_gpu_is_refused_even_for_pinned_arms(self):
        spec = self.spec()
        spec["arms"]["tip"]["gpu"] = "5080"
        with self.assertRaisesRegex(SpecError, 'gpu must be "5090"'):
            self.kind.validate(spec, self.ctx)

    def test_water_backend_exception_does_not_allow_other_arm_world_changes(self):
        for key, value in (("world.width", 23), ("world.water_sleep.enabled", True),
                           ("world.free_flow_deadband", 0.75)):
            with self.subTest(key=key):
                job = self.gpu_job()
                self.fresh["tip"][key] = value
                result = self.preflight(job)
                self.assertIsInstance(result, Abort)
                self.assertIn("differ in world config", result.reason)
                self.assertIn(key, result.reason)

    def test_absent_cpu_backend_overrides_a_gpu_library_save(self):
        grown = dict(SAVED, **{"world.water_backend": "gpu"})
        fresh = {"main": dict(SAVED), "tip": dict(grown)}
        self.assertEqual(library.world_check(fresh, grown),
                         {"main": ["water_backend=cpu"], "tip": ["water_backend=gpu"]})

    def test_tripwire_rejects_each_independent_identity_mismatch(self):
        job = self.job()
        self.assertIsNone(self.preflight(job))
        cases = ("path", "minute", "binary", "sets", "counts")
        for case in cases:
            with self.subTest(case=case):
                views = self.early_views(job)
                self.assertIsInstance(self.progress(job, views), Spawn)
                root = views[0].out
                if case in ("path", "minute"):
                    log = (root / "err.log").read_text()
                    log = log.replace("/m000060", "/m000120") if case == "path" else log.replace("minute 60:", "minute 61:")
                    (root / "err.log").write_text(log)
                elif case == "binary":
                    (root / "run/args").write_text("/cache/" + "d" * 40 + "/voxel_census\n")
                elif case == "sets":
                    dump(root / "params.toml", SAVED)
                else:
                    census(root / "census.csv", [(60, 999, 60, 4, 999)])
                result = self.progress(job, views)
                self.assertIsInstance(result, Abort, case)
                self.assertIn("identity tripwire", result.reason)

    def test_tripwire_checks_first_census_row(self):
        job = self.job()
        self.assertIsNone(self.preflight(job))
        views = self.early_views(job)
        self.assertIsInstance(self.progress(job, views), Spawn)
        # A later matching row must not hide that the binary founded at m0.
        census(views[0].out / "census.csv", [(0, 999, 999, 999, 0), (60, 17, 60, 4, 0)])
        result = self.progress(job, views)
        self.assertIsInstance(result, Abort, "a later matching row hid the wrong first census row")

    def test_refused_save_aborts_preflight_without_fresh_fallback(self):
        self.refuse = True
        result = self.preflight(self.job())
        self.assertIsInstance(result, Abort)
        self.assertIn("library needs a regrow", result.reason)
        self.assertIn("incompatible fake save schema", result.reason)
        first_load = next(i for i, cmd in enumerate(self.probes) if any(a.startswith("load=") for a in cmd))
        self.assertEqual(len(self.probes), first_load + 1, "probing continued after a refused save")

    def test_fresh_ab_keeps_founding_and_early_read_behavior(self):
        spec = self.spec(start_library=None, early_read=True, expect_metric=["flux"], early_minute=9)
        job = self.job(spec)
        self.assertEqual(spec["seed_list"], [17, 29])
        self.assertEqual(self.kind.horizons(spec), (True, 9 / 60))
        with patch.object(self.kind, "fork_preflight", side_effect=AssertionError("fresh job forked")):
            self.assertIsNone(self.preflight(job))
        tasks = self.kind.stage_tasks(job, self.ctx, "early", 9 / 60, self.kind.binaries(job, self.ctx))
        self.assertEqual(len(tasks), 4)
        for task in tasks:
            name, seed = task.meta["arm"], task.meta["seed"]
            self.assertEqual(task.argv[:2], [spec["arms"][name]["bin"], "0.15"])
            self.assertIn(f"config={job.out / name / 'source/config/fixture.toml'}", task.argv)
            self.assertIn(f"seed={seed}", task.argv)
            self.assertFalse(any(a.startswith(("load=", "@args=")) for a in task.argv))
            self.assertEqual(task.meta["start_minute"], 0)
            self.assertEqual(task.fetch_checkpoints, ["run/ckpt/m000009"])
        spec["early_read"] = False
        self.assertEqual(self.kind.horizons(spec), (False, 1))

    def test_aa_keeps_liveness_and_ab_keeps_early_read(self):
        for early_read in (False, True):
            with self.subTest(early_read=early_read):
                self.fresh["tip"] = dict(self.fresh["main"], **({"fauna.energy": 13} if early_read else {}))
                spec = self.spec(early_read=early_read, expect_metric=["flux"] if early_read else [])
                if not early_read:
                    spec["arms"]["tip"]["commit"] = spec["arms"]["main"]["commit"]
                job = self.job(spec)
                self.assertIsNone(self.preflight(job))  # A/A differs only in thread count
                self.assertEqual(self.kind.horizons(spec), (True, 5 / 60))
                views = self.early_views(job)
                for view in views:
                    self.assertIn("check_min=3", view.task.argv)
                    self.assertEqual(view.task.fail_marker, "run/FAILED")
                    self.assertEqual(view.task.liveness["minute_file"], "run/status")
                    self.assertEqual(view.task.threads, spec["arms"][view.task.meta["arm"]]["threads"])
                with patch.object(ab.abtool, "early_read", return_value=False) as read:
                    result = self.progress(job, views)
                if early_read:
                    self.assertIsInstance(result, Abort)
                    self.assertIn("early-identical", result.reason)
                    self.assertEqual(read.call_count, 1)
                    self.assertEqual(read.call_args.args[-1], {"17a60": 65, "17a120": 125, "29a60": 65, "29a120": 125})
                else:
                    self.assertIsInstance(result, Spawn)
                    read.assert_not_called()


if __name__ == "__main__":
    unittest.main()
