"""The band stop rule (labkit/stops.py, daemon.band_stops) on authored census rows; never the live labd."""
import json
from pathlib import Path
from unittest.mock import Mock

import forkfixture as fx
import test_lab
from labkit.core import SpecError, Task, register
from labkit.kinds.ab import AB
from labkit.stops import BAND_STOP, band_decisions, validate_rules

FORK = 100
UNITS = ("1a240", "2a240")


@register
class BandKind(AB):
    """The ab kind without its builds and preflight: the spec arrives as a validated fork job."""
    name = "test-band"

    def validate(self, spec, ctx):
        spec.setdefault("hours", 3)
        spec.setdefault("preflight_only", False)
        spec.setdefault("config_path", "config/desktop/terrarium-wide.toml")
        spec.setdefault("start_library", dict(ages=[240], saves={
            u: dict(seed=int(u[0]), age=240, minute=FORK) for u in UNITS}))
        spec["seed_list"] = list(spec["start_library"]["saves"])
        return spec

    def plan(self, job, ctx):
        return []


class BandStopTests(test_lab.LabCase):
    def band(self, sigma=0.1, horizon="60"):
        path = self.root / f"band-{sigma:g}.json"
        cell = dict(sigma_rel=sigma, sigma_abs=sigma * 40, n=3, n_rel=3)
        path.write_text(json.dumps(dict(source_job="aa-test", pair_count=dict(complete=3, partial=0),
                                        bands={"240": {horizon: {"founders_bellwing": cell}}})))
        return path

    def rule(self, **extra):
        return dict(dict(band="founders_bellwing", horizon_h=1, k=2, band_file=str(self.band())), **extra)

    def job(self, stop):
        daemon = self.daemon()
        spec = dict(kind="test-band", arms={"main": {}, "tip": {}}, out=str(self.root / f"out{len(self.daemons)}"))
        if stop is not None:
            spec["stop"] = stop
        job_id = f"band-job-{len(self.daemons)}"
        daemon.insert_job(job_id, spec)
        job = daemon.job(job_id)
        job.out.mkdir(parents=True)
        daemon.add_tasks(job, [Task(name=f"continuation-{arm}-s{u}", argv=["true"],
                                    meta=dict(stage="continuation", arm=arm, seed=u))
                               for u in UNITS for arm in ("main", "tip")])
        daemon.store.update("jobs", dict(id=job.id), state="running")
        for name in daemon.job(job.id).tasks:
            daemon.store.update("tasks", dict(job=job.id, name=name), state="running", host="fake", unit=f"u-{name}")
        daemon.launchers["fake"].stop = Mock()
        return daemon, daemon.job(job.id)

    def census(self, job, unit, arm, until, tip_value=40, from_minute=FORK):
        """A pair's run: bellwings at 40, the tip at tip_value from from_minute on."""
        value = (lambda m: tip_value if m >= from_minute else 40) if arm == "tip" else (lambda m: 40)
        fx.census(job.out / "continuation" / arm / f"s{unit}", [(m, value(m)) for m in range(FORK, until + 1)])

    def states(self, daemon, unit):
        job = daemon.job(f"band-job-{len(self.daemons)}")
        return {name: (v.state, v.reason) for name, v in job.tasks.items() if name.endswith(unit)}

    def test_pair_that_leaves_the_band_finishes_early_and_others_run_on(self):
        daemon, job = self.job([self.rule()])
        # Pair 1: the tip is 30 % up from m130, past 2 x 10 %, before the +1 h horizon (m160).
        self.census(job, "1a240", "main", 135)
        self.census(job, "1a240", "tip", 135, tip_value=52, from_minute=130)
        # Pair 2: equal so far, short of the horizon: undecided.
        self.census(job, "2a240", "main", 135)
        self.census(job, "2a240", "tip", 135)
        self.assertFalse(daemon.check_stops(job))
        stopped = self.states(daemon, "1a240")
        self.assertEqual({s for s, _ in stopped.values()}, {"cancelled"})
        for _, reason in stopped.values():
            self.assertTrue(reason.startswith(BAND_STOP), reason)
            self.assertIn("left 2x band at +0.50 h", reason)
        self.assertEqual({s for s, _ in self.states(daemon, "2a240").values()}, {"running"})
        self.assertEqual(daemon.launchers["fake"].stop.call_count, 2)
        self.assertEqual(daemon.job(job.id).status, "running")
        events = self.events("band-stopped", job.id)
        self.assertEqual(sorted(e["task"] for e in events), ["continuation-main-s1a240", "continuation-tip-s1a240"])
        # A second check does not stop the decided pair again.
        daemon.check_stops(daemon.job(job.id))
        self.assertEqual(daemon.launchers["fake"].stop.call_count, 2)

    def test_pair_inside_through_the_horizon_finishes_and_the_job_ends_done(self):
        daemon, job = self.job([self.rule()])
        self.census(job, "1a240", "main", 160)
        self.census(job, "1a240", "tip", 160, tip_value=46, from_minute=101)   # +15 %: inside 2 x 10 %
        self.census(job, "2a240", "main", 159)
        self.census(job, "2a240", "tip", 159)
        daemon.check_stops(job)
        self.assertEqual({s for s, _ in self.states(daemon, "1a240").values()}, {"cancelled"})
        self.assertEqual({s for s, _ in self.states(daemon, "2a240").values()}, {"running"})  # m159 < m160
        self.census(job, "2a240", "main", 160)
        self.census(job, "2a240", "tip", 160)
        daemon.check_stops(daemon.job(job.id))
        reasons = [r for _, r in self.states(daemon, "2a240").values()]
        self.assertTrue(all("stayed inside 2x band at +1.00 h" in r for r in reasons), reasons)
        daemon.finish_jobs()
        final = daemon.job(job.id)
        self.assertEqual(final.status, "done")
        summary = (job.out / "summary.txt").read_text()
        self.assertNotIn("missing run", summary)  # decided pairs are finished, not missing
        self.assertIn("band stop: pair 1a240", summary)
        self.assertTrue((job.out / "DONE").exists())
        self.assertEqual(AB.complete_seeds(final, list(final.tasks.values())), list(UNITS))

    def test_off_by_default(self):
        daemon, job = self.job(None)
        self.census(job, "1a240", "main", 170)
        self.census(job, "1a240", "tip", 170, tip_value=400)
        self.assertFalse(daemon.check_stops(job))
        daemon, job = self.job([dict(when="founders_bellwing > 1000")])
        self.census(job, "1a240", "main", 170)
        self.census(job, "1a240", "tip", 170, tip_value=400)
        self.assertFalse(daemon.check_stops(job))
        self.assertEqual({v.state for v in daemon.job(job.id).tasks.values()}, {"running"})
        daemon.launchers["fake"].stop.assert_not_called()
        self.assertFalse(self.events("band-stopped"))
        self.assertEqual(band_decisions(job, [], {}), {})

    def test_validation_pins_the_band_and_refuses_an_unmeasured_one(self):
        daemon = self.daemon()
        kind = daemon.kinds["test-band"]
        spec = kind.validate(dict(kind="test-band", arms={"main": {}, "tip": {}}, stop=[self.rule()]), daemon.ctx)
        rule = validate_rules(spec, daemon.ctx, kind)["stop"][0]
        self.assertEqual((rule["band_sigma"], rule["band_source"], rule["arms"], rule["scale"]),
                         ({"240": 0.1}, "aa-test", ["main", "tip"], "rel"))
        for bad, why in ((dict(band_file=str(self.band(sigma=0.0))), "no measured noise"),
                         (dict(horizon_h=2), "tabulates"),
                         (dict(horizon_h=4), "past the fork window"),
                         (dict(k=0), "k must be"),
                         (dict(arms=["main", "main"]), "arms"),
                         (dict(when="x > 1"), "exactly one")):
            spec = kind.validate(dict(kind="test-band", arms={"main": {}, "tip": {}}, stop=[self.rule(**bad)]),
                                 daemon.ctx)
            with self.assertRaises(SpecError) as caught:
                validate_rules(spec, daemon.ctx, kind)
            self.assertIn(why, str(caught.exception))
        with self.assertRaises(SpecError) as caught:
            validate_rules(dict(kind="command", stop=[self.rule()]), daemon.ctx, kind)
        self.assertIn("start_library", str(caught.exception))
