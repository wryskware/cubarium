"""A remote host's outside load comes from busy CPU over a short sample, not loadavg (eidolon,
2026-10-23: a device poller asleep in the kernel read as 2.5 busy threads and held 12-thread tasks
off an idle host for hours)."""

import os
import types
import unittest

from labkit.daemon import Daemon, outside_threads, parse_probe
from labkit.launch import LocalTransport


class ParseTests(unittest.TestCase):
    def test_busy_ticks_become_cores(self):
        # 600 ticks at 100 ticks/s over 3 s: two cores busy.
        self.assertAlmostEqual(parse_probe("busy 600 100 3\n")["busy"], 2.0)

    def test_l3_lists_and_numbers(self):
        info = parse_probe("nproc 24\nload 1.5\nmem 1000\nl3 0-5,12-17\nl3 6-11,18-23\nhome /h\n")
        self.assertEqual(info["groups"], [[0, 1, 2, 3, 4, 5, 12, 13, 14, 15, 16, 17],
                                          [6, 7, 8, 9, 10, 11, 18, 19, 20, 21, 22, 23]])
        self.assertEqual((info["nproc"], info["mem"], info["load"], info["home"]), (24, 1000, 1.5, "/h"))
        self.assertTrue(info["up"])

    def test_a_broken_busy_line_is_no_sample(self):
        self.assertNotIn("busy", parse_probe("busy  100 3\n"))
        self.assertNotIn("busy", parse_probe("busy 10 0 3\n"))


class OutsideTests(unittest.TestCase):
    def test_busy_wins_over_a_high_loadavg(self):
        # The eidolon case: loadavg 2.53, half a core really busy, nothing of labd's running.
        self.assertAlmostEqual(outside_threads(dict(load=2.53, busy=0.5), 0), 0.5)

    def test_labd_threads_are_not_outside(self):
        self.assertAlmostEqual(outside_threads(dict(load=13.0, busy=12.5), 12), 0.5)
        self.assertEqual(outside_threads(dict(busy=4.0), 12), 0.0)

    def test_no_sample_falls_back_to_loadavg(self):
        self.assertAlmostEqual(outside_threads(dict(load=3.0), 1), 2.0)
        self.assertEqual(outside_threads({}, 0), 0.0)


class ProbeScriptTests(unittest.TestCase):
    def test_the_probe_script_samples_busy_cpu_under_bash(self):
        probe = types.SimpleNamespace(transports={"h": LocalTransport()}, PROBE_CPU_S=1)
        info = Daemon.probe(probe, types.SimpleNamespace(name="h", launcher="setsid"))
        self.assertTrue(info["up"], info)
        self.assertIn("busy", info)
        self.assertGreaterEqual(info["busy"], 0.0)
        self.assertLessEqual(info["busy"], os.cpu_count() + 0.5)


if __name__ == "__main__":
    unittest.main()
