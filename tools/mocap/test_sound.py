"""Whether two films of the same moment are laid over each other by what they hear."""
from pathlib import Path
import sys
import unittest

try:
    import numpy as np
except ImportError:
    np = None

sys.path.insert(0, str(Path(__file__).resolve().parent))


@unittest.skipIf(np is None, "needs numpy")
class Sounds(unittest.TestCase):
    def test_two_microphones_agree_when_it_was(self):
        import sound

        random = np.random.default_rng(4)
        # Steps, words and a clap in a room, 40 seconds long.
        made = np.zeros(40 * sound.RATE)
        for at, loud in zip(random.uniform(0.5, 39, 60), random.uniform(0.05, 0.6, 60)):
            begin, count = int(at * sound.RATE), int(random.uniform(0.02, 0.3) * sound.RATE)
            burst = random.normal(size=count) * loud * np.exp(-np.arange(count) / count * 4)
            made[begin:begin + count] += burst[:len(made) - begin]
        other = np.convolve(made, [0.1, 0.5, 0.2, 0, 0, 0, 0.25])[:len(made)] * 0.2
        noisy = [it + random.normal(size=len(it)) * 0.004 for it in (made, other)]
        for begins in (6.65, -3.2):
            cut = int(abs(begins) * sound.RATE)
            first, second = (noisy[0], noisy[1][cut:]) if begins > 0 else (noisy[0][cut:], noisy[1])
            offset, sure = sound.offset(first, second)
            self.assertAlmostEqual(offset, begins, delta=0.011)
            self.assertGreater(sure, 1.3)
        _, sure = sound.offset(random.normal(size=30 * sound.RATE), random.normal(size=30 * sound.RATE))
        self.assertLess(sure, 1.3)


if __name__ == "__main__":
    unittest.main()
