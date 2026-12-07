"""Remote poll cadence (labkit/daemon.py remote_poll_interval; LAB-SLOT 2026-12-07): a remote host is
polled every [lab] remote_poll_s, but every quick_remote_poll_s while any of its running tasks is a quick
task, so a cargo-slot run elsewhere is seen finishing seconds after it ends, not up to 30 s later.
Expectations come from that rule: the shorter of the two applies only with a quick task present."""

import json
from types import SimpleNamespace
import unittest

from labkit.daemon import Daemon


def rows(*quick):
    return [dict(spec=json.dumps(dict(name=f"t{i}", quick=q))) for i, q in enumerate(quick)]


def interval(inv, items):
    return Daemon.remote_poll_interval(SimpleNamespace(inv=inv), items)


class QuickRemotePollTests(unittest.TestCase):
    def test_no_quick_task_keeps_the_normal_cadence(self):
        self.assertEqual(interval({"remote_poll_s": 30}, rows(False, False)), 30)

    def test_one_quick_task_shortens_it(self):
        self.assertEqual(interval({"remote_poll_s": 30, "quick_remote_poll_s": 3}, rows(False, True)), 3)

    def test_defaults_when_unset(self):
        self.assertEqual(interval({}, rows(False)), 30)
        self.assertEqual(interval({}, rows(True)), 3)

    def test_never_slower_than_the_normal_cadence(self):
        self.assertEqual(interval({"remote_poll_s": 2, "quick_remote_poll_s": 3}, rows(True)), 2)

    def test_a_row_without_a_spec_counts_as_not_quick(self):
        self.assertEqual(interval({"remote_poll_s": 30}, [dict(spec=None)]), 30)


if __name__ == "__main__":
    unittest.main()
