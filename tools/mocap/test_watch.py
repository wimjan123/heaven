"""Whether every picture of a film gets its own box and its own points, also when it went on where it was. Needs ffmpeg and numpy:

    uv run --with numpy python -m unittest tools/mocap/test_watch.py
"""
import contextlib
import io
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import threading
import unittest

try:
    import numpy as np
except ImportError:
    np = None

sys.path.insert(0, str(Path(__file__).resolve().parent))


def number(picture):
    """Which picture it is, by how bright it is."""
    return round(float(picture.mean()) / 2)


class Finder:
    def largest(self, picture):
        at = number(picture)
        return [at, at, at + 20, at + 40, 0.9]


class Said(dict):
    def numpy(self):
        return self


def model(stack, boxes, intrinsics):
    """Says which picture it saw in the first number of each point, and where its box was in the second one."""
    out = []
    for picture, box in zip(stack, boxes):
        points = np.zeros((1, 70, 3))
        image = np.full((1, 70, 2), number(picture), float)
        image[..., 1] = box[0, [0, 2]].mean()
        hands = np.array([[[0, 0, 50, 50], [0, 0, 5, 5]]], float)
        out.append(Said(keypoints=image, keypoints_3d=points, translation=np.ones((1, 3)), hand_boxes=hands, hands_used=np.array([[True, True]])))
    return out


@unittest.skipIf(np is None or not shutil.which("ffmpeg") or not shutil.which("ffprobe"), "needs numpy, ffmpeg and ffprobe")
class Watches(unittest.TestCase):
    def test_every_picture_gets_its_own(self):
        import watch

        with tempfile.TemporaryDirectory() as folder, contextlib.redirect_stdout(io.StringIO()):
            folder = Path(folder)
            film, side = folder / "body.mkv", folder / "side" / "body.mkv"
            side.parent.mkdir()
            grey = "color=black:size=32x32:rate=10:duration=9,format=gray,geq=lum=2*N"
            subprocess.run(["ffmpeg", "-v", "error", "-f", "lavfi", "-i", grey, "-c:v", "ffv1", str(film)], check=True)
            shutil.copy(film, side)
            before, watch.PART = watch.PART, 32
            self.addCleanup(setattr, watch, "PART", before)
            specs = [f"{film}::0.5:8.45", f"{side}:500"]
            one, other = watch.run(folder, specs, Finder(), lambda: model)
            self.assertEqual((one.name, other.name), ("body.npz", "body-2.npz"))
            for file, first, count in [(one, 5, 80), (other, 0, 90)]:
                got = np.load(file)
                self.assertEqual(len(got["at"]), count)
                np.testing.assert_allclose(got["at"], (np.arange(count) + first) / 10, atol=1e-3)
                np.testing.assert_allclose(got["image"][:, 0, 0], np.arange(count) + first)
                # The middle of its box, away from the ends, where a box only has neighbours at one side.
                np.testing.assert_allclose(got["image"][12:-12, 0, 1], (np.arange(count) + first + 10)[12:-12], atol=0.6)
                self.assertAlmostEqual(float(got["sure"][3, 45]), 0.9, places=5)
                self.assertAlmostEqual(float(got["sure"][3, 25]), 0.27, places=5)
            # A part that is lost comes back, and nothing else changes.
            was = np.load(one)["image"]
            sorted((folder / "parts").glob("*/points-*-00032-00064.npz"))[0].unlink()
            again, _ = watch.run(folder, specs, Finder(), lambda: model)
            np.testing.assert_array_equal(np.load(again)["image"], was)

    def test_what_goes_wrong_with_the_boxes_ends_it(self):
        import watch

        class Broken:
            def largest(self, picture):
                raise ValueError("no such model")

        with tempfile.TemporaryDirectory() as folder, contextlib.redirect_stdout(io.StringIO()):
            film = Path(folder) / "a.mkv"
            subprocess.run(["ffmpeg", "-v", "error", "-f", "lavfi", "-i", "color=black:size=32x32:rate=10:duration=9", "-c:v", "ffv1", str(film)], check=True)
            with self.assertRaisesRegex(ValueError, "no such model"):
                watch.run(Path(folder), [str(film)], Broken(), lambda: model)
            # Nothing goes on reading.
            self.assertEqual(threading.active_count(), 1)


if __name__ == "__main__":
    unittest.main()
