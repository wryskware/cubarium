"""ab forks from the saved-start library (FORK-LIB, Wrysk 2026-10-28 "go with A").

Real ab jobs on the fake local host with a fake census (Python): a load reads the save's
config.toml and `founders`, and a field newer than the save takes the binary's own default
(`speed`), so a tip that changes that default is the code-default trap. Libraries are built
with labkit.library.publish from hand-made source runs.
"""

import json
from pathlib import Path
import subprocess
import tomllib
import unittest

import test_lab
from labkit import library

FAKE = r'''#!/usr/bin/env python3
import json, sys, tomllib
from pathlib import Path
DEFAULT_SPEED = {speed}
args = sys.argv[1:]
hours = float(args[0])
kv, sets = {{}}, []
for a in args[1:]:
    if a.startswith("set="):
        sets.append(a[4:])
    else:
        k, _, v = a.partition("=")
        kv[k] = v

def dump(cfg):
    return "".join(f"[{{t}}]\n" + "".join(f"{{k}} = {{json.dumps(v)}}\n" for k, v in table.items()) for t, table in cfg.items())

if "expand" in kv:
    Path(kv["expand"]).write_text("gene = []\n")
    sys.exit(0)
load = Path(kv["load"]) if "load" in kv else None
if load:
    if (load / "refuse").exists():
        print("load: stale envelope (fake)", file=sys.stderr)
        sys.exit(2)
    cfg = tomllib.loads((load / "config.toml").read_text())
    minute = int((load / "minute").read_text())
    founders = (load / "founders").read_text().strip()
else:
    cfg = tomllib.loads(Path(kv["config"]).read_text())
    minute, founders = 0, "1"
cfg["fauna"].setdefault("speed", DEFAULT_SPEED)
ignore = hours > 0 and Path(sys.argv[0] + ".ignore-sets").exists()
for s in [] if ignore else sets:
    path, value = s.split("=", 1)
    root, key = path.split(".", 1)
    if root == "world":
        print("set=world refused beside load=", file=sys.stderr)
        sys.exit(2)
    cfg[root][key] = tomllib.loads("v = " + value)["v"]
if "params" in kv:
    Path(kv["params"]).write_text(dump(cfg))
if hours == 0:
    sys.exit(0)
run = Path(kv["run"])
run.mkdir(parents=True, exist_ok=True)
(run / "args").write_text("\n".join([sys.argv[0], *args]) + "\n")
if load:
    print(f"loaded {{load}} at minute {{minute}}: 8x8x8 stands 1 animals 2", file=sys.stderr)
end = minute + round(hours * 60)
print("sim_min,founders_x,count")
print(f"{{minute}},{{founders}},{{minute}}")
for m in range(minute + 1, end + 1):
    print(f"{{m}},{{founders}},{{m * cfg['fauna']['rate'] * cfg['fauna']['speed']}}")
ck = run / "ckpt" / f"m{{end:06d}}"
ck.mkdir(parents=True, exist_ok=True)
for layer in ("world.bin", "flora.bin", "fauna.bin"):
    (ck / layer).write_text("fixture\n")
(ck / "minute").write_text(f"{{end}}\n")
(ck / "config.toml").write_text(dump(cfg))
(ck / "founders").write_text(founders + "\n")
(run / "status").write_text(f"minute={{end}} end={{end}} speed=1x ms_tick=1 water_every=1 state=done "
                            f"check=check m{{minute}}-{{minute + 3}} ok: fake\n")
(run / "DONE").write_text(f"{{end}}\n")
'''

CONFIG = '[world]\nwidth = 8\n[flora]\nrate = 2\n[fauna]\nrate = 3\n'
GROWN = CONFIG + "speed = 1\n"


def git(tree, *args):
    subprocess.run(["git", "-C", str(tree), "-c", "user.name=T", "-c", "user.email=t@x.invalid", *args],
                   check=True, capture_output=True)


def source_run(root, seed, minutes, status, census_minute=None, founders="5"):
    """A grown run as a staged census leaves it: status, checkpoints, census rows."""
    run = root / f"s{seed}" / "run"
    for minute in minutes:
        ck = run / "ckpt" / f"m{minute:06d}"
        ck.mkdir(parents=True)
        for layer in ("world.bin", "flora.bin", "fauna.bin"):
            (ck / layer).write_text("fixture\n")
        (ck / "minute").write_text(f"{minute}\n")
        (ck / "config.toml").write_text(GROWN)
        (ck / "founders").write_text(founders + "\n")
    (run / "status").write_text(status + "\n")
    rows = "".join(f"{m},{founders},0\n" for m in ([census_minute] if census_minute else minutes))
    (root / f"s{seed}" / "census.csv").write_text("sim_min,founders_x,count\n" + rows)
    return dict(seed=seed, runs=[run], census=root / f"s{seed}" / "census.csv")


class PublishTests(unittest.TestCase):
    """The library lists only saves whose run passed liveness through their minute."""

    def assertWorldArgs(self, per_arm, expected):
        self.assertTrue(per_arm)
        for name, args in per_arm.items():
            with self.subTest(arm=name):
                self.assertEqual(args, expected)

    def setUp(self):
        import tempfile
        self.temp = tempfile.TemporaryDirectory(prefix=".lib-test-", dir=test_lab.REPO)
        self.root = Path(self.temp.name)

    def tearDown(self):
        self.temp.cleanup()

    def test_verdict_keeps_passing_saves_and_refuses_failed_ones(self):
        ok = "minute=300 end=300 speed=1x ms_tick=1 water_every=1 state=done check=check m0-20 ok: fine"
        late = "minute=500 end=720 speed=1x ms_tick=1 water_every=1 state=failed check=FAILED boundary m500: drivers"
        early = "minute=200 end=720 speed=1x ms_tick=1 water_every=1 state=failed check=FAILED boundary m200: drivers"
        sources = [source_run(self.root / "src", 1, [240], ok),
                   source_run(self.root / "src", 2, [240], late),   # failed after the save: kept
                   source_run(self.root / "src", 3, [200], early)]  # failed at its only save: refused
        expanded = self.root / "expanded.toml"
        expanded.write_text(GROWN)
        target, manifest = library.publish(self.root / "lib", "input", "g1", sources, [240], "c" * 40,
                                           "config/input.toml", "x", expanded, "test", tolerance_min=50)
        self.assertEqual(sorted(s["seed"] for s in manifest["saves"]), [1, 2])
        self.assertEqual([(r["seed"], r["age"]) for r in manifest["refused"]], [(3, 240)])
        self.assertIn("failed at m200", manifest["refused"][0]["reason"])
        save = json.loads((target / "s1/m000240/save.json").read_text())
        self.assertEqual((save["commit"], save["seed"], save["minute"], save["verdict"]), ("c" * 40, 1, 240, "pass"))
        self.assertEqual(save["expanded_config_sha256"], library.sha256(target / "expanded.toml"))
        self.assertEqual(save["state"], {"founders_x": "5"})
        self.assertEqual((self.root / "lib/input/current").resolve(), target)
        self.assertIn("age 240: s1@m240 s2@m240", library.listing(self.root / "lib"))

    def test_world_drift_maps_water_numerics_and_refuses_the_rest(self):
        fresh = {"main": {"world.water_sleep.enabled": True, "world.free_flow_deadband": 1e-4, "world.width": 8}}
        grown = {"world.water_sleep.enabled": False, "world.free_flow_deadband": 1e-6, "world.width": 8,
                 "world.gone": 1}
        self.assertWorldArgs(library.world_check(fresh, grown), ["water_deadband=0.0001", "water_sleep=on"])
        with self.assertRaisesRegex(library.LibraryError, "library needs a regrow.*world.width"):
            library.world_check(fresh, dict(grown, **{"world.width": 9}))
        with self.assertRaisesRegex(library.LibraryError, "found fresh"):
            library.world_check(dict(fresh, tip={**fresh["main"], "world.width": 9}), grown)
        # A world knob newer than main: only the tip's dump has it, the save lacks it, the tip's
        # load takes its own default. That pair is the knob's A/B, so it is accepted.
        newer = dict(fresh, tip={**fresh["main"], "world.slow_water_every": 20})
        self.assertWorldArgs(library.world_check(newer, grown), ["water_deadband=0.0001", "water_sleep=on"])
        # ...but not when the library's save already carries that key at another value.
        with self.assertRaisesRegex(library.LibraryError, "found fresh"):
            library.world_check(newer, dict(grown, **{"world.slow_water_every": 1}))

    def test_sets_for_writes_values_parse_set_reads_back(self):
        fresh = {"fauna.a": 0.1, "fauna.b": True, "fauna.c": "adult", "flora.d": [1.0, 2.5], "world.e": 1}
        loaded = {"fauna.a": 0.2, "fauna.b": False, "fauna.c": "independent", "flora.d": [1.0, 2.5], "world.e": 2}
        sets = library.sets_for(fresh, loaded)
        self.assertEqual(sets, ['set=fauna.a=0.1', 'set=fauna.b=true', 'set=fauna.c="adult"'])
        for line in sets:
            path, value = line[4:].split("=", 1)
            self.assertEqual(tomllib.loads("v = " + value)["v"], fresh[path])


class ForkTests(test_lab.LabCase):
    def setUp(self):
        super().setUp()
        self.trees = {}
        for name in ("main", "branch"):
            tree = self.root / name
            (tree / "config").mkdir(parents=True)
            (tree / "config/input.toml").write_text(CONFIG)
            subprocess.run(["git", "init", "-q", str(tree)], check=True)
            git(tree, "add", "config/input.toml")
            git(tree, "commit", "-qm", "fixture")
            self.trees[name] = tree
        self.binaries = {}
        for name, speed in (("main", 1), ("branch", 2)):
            binary = self.root / f"census-{name}"
            binary.write_text(FAKE.format(speed=speed))
            binary.chmod(0o755)
            self.binaries[name] = binary
        ok = "minute=300 end=300 speed=1x ms_tick=1 water_every=1 state=done check=check m0-20 ok: fine"
        sources = [source_run(self.root / "src", seed, [240], ok, founders=str(4 + seed)) for seed in (1, 2)]
        expanded = self.root / "grown-expanded.toml"
        expanded.write_text(GROWN)
        commit = subprocess.check_output(["git", "-C", str(self.trees["main"]), "rev-parse", "HEAD"], text=True).strip()
        self.generation, _ = library.publish(self.root / "lib", "input", "g1", sources, [240], commit,
                                             "config/input.toml", "x", expanded, "test")

    def spec(self, **extra):
        arms = {n: dict(tree=str(t), bin=str(self.binaries[n]), commit="HEAD") for n, t in self.trees.items()}
        spec = dict(kind="ab", arms=arms, config_path="config/input.toml", expect=["fauna.speed"],
                    expect_metric=["count"], hours=0.2, mem_gb=1,
                    start_library=dict(path=str(self.root / "lib/input"), ages=[240]))
        spec.update(extra)
        return spec

    def run_job(self, spec):
        daemon = self.daemon()
        job = self.submit(spec)
        state, reason = self.finished(daemon, job)
        out = Path(daemon.store.one("SELECT out FROM jobs WHERE id=?", job)["out"])
        tasks = {r["name"]: (r["state"], json.loads(r["spec"])) for r in
                 daemon.store.q("SELECT name, state, spec FROM tasks WHERE job=?", job)}
        return state, reason, out, tasks

    def test_both_arms_fork_the_same_save_and_the_tip_sets_its_changed_default(self):
        state, reason, out, tasks = self.run_job(self.spec())
        self.assertEqual(state, "done", reason)
        for unit, seed in (("1a240", 1), ("2a240", 2)):
            loads = {arm: [a for a in tasks[f"early-{arm}-s{unit}"][1]["argv"] if a.startswith("load=")]
                     for arm in ("main", "branch")}
            save = str(self.generation / f"s{seed}/m000240")
            self.assertEqual(loads, {"main": [f"load={save}"], "branch": [f"load={save}"]})
            # The save holds speed 1 (main's default when it grew); the branch's binary defaults to 2.
            self.assertEqual(json.loads((out / "main/fork" / f"{unit}.json").read_text()), ["water_backend=cpu"])
            self.assertEqual(json.loads((out / "branch/fork" / f"{unit}.json").read_text()), ["set=fauna.speed=2", "water_backend=cpu"])
            ran = tomllib.loads((out / "early/branch" / f"s{unit}" / "params.toml").read_text())
            self.assertEqual(ran["fauna"]["speed"], 2)
            self.assertEqual(tasks[f"continuation-branch-s{unit}"][0], "done")
        self.assertIn("identity tripwire: every run loaded its library save", (out / "early.log").read_text())

    def test_an_arm_that_changes_world_config_is_told_to_found_fresh(self):
        config = self.trees["branch"] / "config/input.toml"
        config.write_text(CONFIG.replace("width = 8", "width = 9"))
        git(self.trees["branch"], "commit", "-qam", "world")
        state, reason, _, tasks = self.run_job(self.spec(expect=["world.width"]))
        self.assertEqual(state, "aborted")
        self.assertIn("found fresh", reason)
        self.assertEqual({state for state, _ in tasks.values()}, {"skipped"})  # nothing ran

    def test_a_save_the_binary_refuses_needs_a_regrow(self):
        (self.generation / "s2/m000240/refuse").touch()
        state, reason, _, tasks = self.run_job(self.spec())
        self.assertEqual(state, "aborted")
        self.assertIn("library needs a regrow", reason)
        self.assertEqual({state for state, _ in tasks.values()}, {"skipped"})  # nothing ran

    def test_a_run_that_drops_its_set_lines_trips_the_identity_check(self):
        Path(str(self.binaries["branch"]) + ".ignore-sets").touch()
        state, reason, _, tasks = self.run_job(self.spec())
        self.assertEqual(state, "aborted")
        self.assertIn("identity tripwire", reason)
        self.assertIn("fauna.speed", reason)
        self.assertFalse([n for n in tasks if n.startswith("continuation")])

    def test_the_library_kind_grows_and_publishes_main_saves(self):
        # The fake checkpoints only at its last minute, so age 20 has no save near it.
        daemon = self.daemon()
        job = self.submit(dict(kind="library", tree=str(self.trees["main"]), commit="HEAD",
                               config_path="config/input.toml", seeds="1-2", ages=[20, 40], threads=1, mem_gb=1,
                               library=str(self.root / "lib/grown"), bin=str(self.binaries["main"])))
        state, reason = self.finished(daemon, job)
        self.assertEqual(state, "done", reason)
        generation, manifest = library.read(self.root / "lib/grown")
        self.assertEqual(sorted((s["seed"], s["minute"]) for s in manifest["saves"]), [(1, 40), (2, 40)])
        self.assertEqual(sorted((r["seed"], r["age"]) for r in manifest["refused"]), [(1, 20), (2, 20)])
        self.assertEqual(tomllib.loads((generation / "expanded.toml").read_text())["fauna"]["speed"], 1)

    def test_a_missing_library_age_is_refused_at_submit(self):
        daemon = self.daemon()
        job = self.submit(self.spec(start_library=dict(path=str(self.root / "lib/input"), ages=[720])))
        daemon.step()
        state, reason = self.state(daemon, job)
        self.assertEqual(state, "rejected")
        self.assertIn("no passing save", reason)


if __name__ == "__main__":
    unittest.main()
