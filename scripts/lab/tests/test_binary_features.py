"""A command job's binary features reach the build that makes it, and name their own artifact."""

import json
from pathlib import Path
from types import SimpleNamespace
import tempfile
import unittest

from labkit.core import Context, Job
from labkit.kinds.build import Build
from labkit.kinds.command import Command


class BinaryFeatureTests(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.ctx = Context(SimpleNamespace(repo=Path(self.tmp.name)))
        self.recorded = []
        plain = self.ctx.binary

        def record(*args, **kw):
            self.recorded.append(kw)
            return plain(*args, **kw)
        self.ctx.binary = record

    def tearDown(self):
        self.tmp.cleanup()

    def plan(self, **binary):
        spec = dict(kind="command", argv=["{bin}", "x"], threads=1, mem_gb=1,
                    binary=dict(tree=self.tmp.name, commit="c" * 40, name="probe", package="p", example="probe", **binary))
        row = dict(id="j", kind="command", name="j", state="pending", spec=json.dumps(spec), kstate=None,
                   out=self.tmp.name, reason=None)
        return Command().plan(Job(row, []), self.ctx)[0]

    def test_features_reach_the_build_recipe(self):
        self.plan(features=["profile"])
        self.assertEqual(self.recorded[-1]["features"], ["profile"])

    def test_featured_and_plain_builds_are_different_artifacts(self):
        featured, plain = self.plan(features=["profile"]), self.plan()
        self.assertNotEqual(featured.inputs, plain.inputs)
        self.assertEqual(self.plan(features=["b", "a"]).inputs, self.plan(features=["a", "b"]).inputs)

    def test_the_build_produces_the_key_its_consumer_waits_for(self):
        wanted = self.plan(features=["profile"]).inputs[0]
        recipe = dict(provider="binary", repo=self.tmp.name, commit="c" * 40, arch=self.ctx.arch, name="probe",
                      package="p", example="probe", features=["profile"])
        from labkit.providers import binary
        spec = binary(wanted, recipe, self.ctx)
        self.assertEqual(Build().key(spec), wanted)


if __name__ == "__main__":
    unittest.main()
