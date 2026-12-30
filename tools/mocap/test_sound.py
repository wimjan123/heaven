"""Whether two films of the same moment are laid over each other by what they hear."""
from pathlib import Path
import sys
import tempfile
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

    def test_too_short_is_not_sure(self):
        import sound

        self.assertEqual(sound.offset(np.ones(900), np.ones(900))[1], 0.0)


@unittest.skipIf(np is None, "needs numpy")
class Films(unittest.TestCase):
    def test_a_film_of_a_phone_that_stood_upright_is_high(self):
        import watch

        lies = {"width": 1920, "height": 1080}
        self.assertEqual(watch.shown(lies), (1920, 1080))
        self.assertEqual(watch.shown({**lies, "side_data_list": [{"rotation": -90}]}), (1080, 1920))
        self.assertEqual(watch.shown({**lies, "side_data_list": [{"rotation": 180}]}), (1920, 1080))
        self.assertEqual(watch.shown({**lies, "tags": {"rotate": "90"}}), (1080, 1920))

    def test_films_with_the_same_name_stay_apart(self):
        import watch

        self.assertEqual(watch.names([Path("a/body.webm"), Path("b/body.mp4"), Path("c/side.mp4")]), ["body", "body-2", "side"])
        with tempfile.TemporaryDirectory() as folder:
            film = Path(folder) / "at 12:59.mp4"
            film.touch()
            self.assertEqual(watch.parse(f"{film}:1291:0.5:2"), (film, ["1291", "0.5", "2"]))
            self.assertEqual(watch.parse(str(film)), (film, ["", "", ""]))

    def test_a_box_that_nobody_looked_for_is_between_its_neighbours(self):
        import watch

        box = lambda at: [at, at, at + 1.0, at + 1.0, 0.9]  # noqa: E731
        nobody = [np.nan] * 4 + [0]
        out = np.array(watch.between([box(0), None, box(2), None, nobody, None]), float)
        np.testing.assert_allclose(out[[1, 3]], [box(1), box(2)])
        self.assertEqual(out[5, 4], 0)


if __name__ == "__main__":
    unittest.main()
