"""Offline authoring checks with no scene files."""
import importlib.util
import unittest

from heaven_motion import releases


class Releases(unittest.TestCase):
    def test_alternate_appearance_keeps_one_flight(self):
        props = {"a": {"shape": "box", "present": [0, 1]},
                 "b": {"shape": "lit", "from": "a", "present": [1, 2]}}
        windows = list(releases.windows(props, 120, float, 60, (0.4, 0.25), ("held",), "example"))
        self.assertEqual(windows, [
            dict(name="a", first=0, last=60, handover="b"),
            dict(name="b", first=60, last=120, continues="a")])

    def test_a_drop_cannot_set_a_landing(self):
        prop = {"shape": "box", "support": {"drop": {"to": [1, 2, 0]}}}
        self.assertTrue(list(releases.validate("a", prop, {}, 30)))


@unittest.skipUnless(importlib.util.find_spec("numpy"), "offline simulation needs numpy")
class Balance(unittest.TestCase):
    def test_more_downward_momentum_changes_knee_contact(self):
        import numpy as np
        from heaven_motion.balance import buckle
        t = np.arange(60) / 60
        fast, slow = (buckle(t, 1, speed, 70, 0.6) for speed in (-2, 0))
        self.assertLess(fast[6], slow[6])
        self.assertAlmostEqual(fast[-1], slow[-1], places=3)

    def test_the_first_sample_after_release_keeps_the_last_grip(self):
        import numpy as np
        from heaven_motion.balance import lifted
        t = np.arange(5)
        hand = np.outer(t, [0., 0., 1.])
        load = lifted(np.zeros(3), hand, hand, t, 1, 3)
        np.testing.assert_array_equal(load[:, 2], [0, 0, 1, 2, 2])
