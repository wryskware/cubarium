"""Independent checks of labkit.library.world_check's one-arm world knob rule (WATER-CPU's labd
fork fix, 811bed98).

Requirement: a `world.*` key only one arm's fresh dump has is a knob newer than the other arm's
binary. The save lacks it, so that arm's load takes its own default: accepted, unless the
library's own dump holds the key at a different value (the save would then load the saved value,
not the arm's), which is refused. Keys both arms have that differ are still refused, and the
library-drift rules (mapped keys become load arguments, any other drift asks for a regrow) are
unchanged. The knob names and values are invented; nothing here is a shipped default.
"""

import unittest

from labkit import library

# Main's fresh world dump, and the library's: the library grew with the two mapped water
# numerics at other values (so they come back as load arguments) and an extra old key.
MAIN = {"world.width": 8, "world.water_sleep.enabled": True, "world.free_flow_deadband": 1e-4,
        "flora.rate": 2}
GROWN = {"world.width": 8, "world.water_sleep.enabled": False, "world.free_flow_deadband": 1e-6,
         "world.retired": 1}
DRIFT_ARGS = ["water_deadband=0.0001", "water_sleep=on"]


def arms(**named):
    return {"main": dict(MAIN), **{name: {**MAIN, **extra} for name, extra in named.items()}}


class OneArmWorldKnob(unittest.TestCase):
    def assertWorldArgs(self, per_arm, expected):
        self.assertTrue(per_arm)
        for name, args in per_arm.items():
            with self.subTest(arm=name):
                self.assertEqual(args, expected)

    def test_a_knob_only_the_tip_has_is_accepted_and_adds_no_load_argument(self):
        self.assertWorldArgs(library.world_check(arms(tip={"world.new_knob": 7}), GROWN), DRIFT_ARGS)

    def test_a_knob_only_the_baseline_has_is_accepted(self):
        # The tip's binary is the older one: the same pair, the other way round.
        fresh = {"main": {**MAIN, "world.new_knob": 7}, "tip": dict(MAIN)}
        self.assertWorldArgs(library.world_check(fresh, GROWN), DRIFT_ARGS)

    def test_a_one_arm_knob_the_save_already_holds_at_the_arm_s_value_is_accepted(self):
        for value, held in [(7, 7), (0.3, 0.1 + 0.2)]:  # equal, and equal to rounding
            with self.subTest(value=value):
                fresh = arms(tip={"world.new_knob": value})
                self.assertWorldArgs(library.world_check(fresh, {**GROWN, "world.new_knob": held}), DRIFT_ARGS)

    def test_a_one_arm_knob_the_save_holds_at_another_value_is_refused(self):
        with self.assertRaisesRegex(library.LibraryError, "world.new_knob"):
            library.world_check(arms(tip={"world.new_knob": 7}), {**GROWN, "world.new_knob": 1})
        # The same when the baseline is the arm that has it.
        fresh = {"main": {**MAIN, "world.new_knob": 7}, "tip": dict(MAIN)}
        with self.assertRaises(library.LibraryError):
            library.world_check(fresh, {**GROWN, "world.new_knob": 1})

    def test_a_key_both_arms_have_that_differs_is_still_refused_beside_a_one_arm_knob(self):
        fresh = arms(tip={"world.width": 9, "world.new_knob": 7})
        with self.assertRaisesRegex(library.LibraryError, r"differ in world config \(world.width\)"):
            library.world_check(fresh, GROWN)

    def test_every_arm_is_checked_against_the_baseline(self):
        # A third arm with the newer knob beside a second without it: both pairs are one-arm.
        self.assertWorldArgs(library.world_check(arms(old={}, tip={"world.new_knob": 7}), GROWN), DRIFT_ARGS)
        # ...and a third arm that moves a shared key is refused even when the second is fine.
        with self.assertRaisesRegex(library.LibraryError, "main/bad"):
            library.world_check(arms(tip={"world.new_knob": 7}, bad={"world.width": 9}), GROWN)

    def test_library_drift_rules_hold_with_a_one_arm_knob_present(self):
        fresh = arms(tip={"world.new_knob": 7})
        with self.assertRaisesRegex(library.LibraryError, "library needs a regrow.*world.width"):
            library.world_check(fresh, {**GROWN, "world.width": 9})
        # No drift at all: no load arguments.
        same = {**GROWN, "world.water_sleep.enabled": True, "world.free_flow_deadband": 1e-4}
        self.assertWorldArgs(library.world_check(fresh, same), [])

    def test_non_world_keys_never_count(self):
        self.assertWorldArgs(library.world_check(arms(tip={"flora.new_rate": 3, "flora.rate": 5}), GROWN), DRIFT_ARGS)


if __name__ == "__main__":
    unittest.main()
