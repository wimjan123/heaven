"""Whether the solver finds a motion that we made up, seen as badly as a model for single pictures sees it. Needs torch:

    uv run --with torch --with numpy python -m unittest tools/mocap/test_solve.py
"""
import json
from pathlib import Path
import sys
import tempfile
import unittest

import numpy as np

sys.path.insert(0, str(Path(__file__).resolve().parent))
from points import AT, COUNT, FINGERS, HANDS, SOLES  # noqa: E402
import solve as solver  # noqa: E402


def about(axis, angle):
    """Turns about one axis, one for each angle."""
    x, y, z = axis
    k = np.array([[0, -z, y], [z, 0, -x], [-y, x, 0]], float)
    angle = np.asarray(angle, float)[..., None, None]
    return np.eye(3) + np.sin(angle) * k + (1 - np.cos(angle)) * (k @ k)


X, Y, Z = np.eye(3)


def dance(times):
    """Somebody who walks up and down, waves, looks around, and opens and closes both hands. X to the right, Y away and Z up."""
    count = len(times)
    out = np.zeros((count, COUNT, 3))
    put = lambda name, value: out.__setitem__((slice(None), AT[name]), value)  # noqa: E731
    pace, long = 0.6, 0.55
    # He goes to the camera and back, and each foot stands for half of the time.
    step = times / pace
    path = lambda it: 3.2 + 0.9 * np.sin(it * pace * 0.55)  # noqa: E731
    hips = np.stack([0.25 * np.sin(times * 0.5), path(step), 0.88 + 0.015 * np.cos(2 * np.pi * step)], -1)
    turn = about(Z, 0.25 * np.sin(times * 0.7))
    of = lambda at, turn=turn: np.einsum("nij,j->ni", turn, np.asarray(at, float))  # noqa: E731
    for side, sign, phase in (("left", 1, 0.0), ("right", -1, 0.5)):
        hip = hips + of([0.1 * sign, 0, 0])
        cycle = (step / 2 + phase) % 1
        index = np.floor(step / 2 + phase)
        spot = lambda n: np.stack([0.25 * np.sin((n - phase + 0.25) * 2 * pace * 0.5) + 0.1 * sign, path((n - phase + 0.25) * 2) , np.zeros(count)], -1)  # noqa: E731
        swing = np.clip((cycle - 0.55) / 0.45, 0, 1)
        eased = swing * swing * (3 - 2 * swing)
        foot = spot(index) + (spot(index + 1) - spot(index)) * eased[:, None] + Z * (0.12 * np.sin(np.pi * swing))[:, None]
        ankle = foot + Z * 0.08
        way = ankle - hip
        far = np.linalg.norm(way, axis=-1, keepdims=True)
        bend = np.sqrt(np.maximum(0.45**2 - (far / 2) ** 2, 1e-4))
        ahead = np.cross(np.broadcast_to(X, way.shape), way / far)
        knee = hip + way / 2 - ahead * np.sign(ahead[:, 1:2]) * bend
        put(f"{side}-hip", hip), put(f"{side}-knee", knee), put(f"{side}-ankle", ankle)
        put(f"{side}-heel", foot + Y * 0.05), put(f"{side}-big-toe", foot - Y * 0.2 - X * 0.03 * sign), put(f"{side}-small-toe", foot - Y * 0.16 + X * 0.05 * sign)
        lean = turn @ about(X, 0.08 * np.sin(times * 1.3))
        shoulder = hips + of([0.18 * sign, 0, 0.5], lean)
        put(f"{side}-shoulder", shoulder), put(f"{side}-acromion", hips + of([0.17 * sign, 0.01, 0.55], lean))
        upper = lean @ about(Y, -sign * (0.7 + 0.6 * np.sin(times * 1.1 + phase))) @ about(X, -0.5 + 0.4 * np.sin(times * 1.7 + phase * 3))
        elbow = shoulder + of([0, 0, -0.28], upper)
        lower = upper @ about(X, -0.9 - 0.7 * np.sin(times * 2.1 + phase))
        put(f"{side}-elbow", elbow), put(f"{side}-olecranon", elbow + of([0, 0.03, 0], upper)), put(f"{side}-cubital", elbow - of([0, 0.03, 0], upper))
        wrist = elbow + of([0, 0, -0.25], lower)
        hand = lower @ about(Z, 0.8 * np.sin(times * 0.9))
        put(f"{side}-wrist", wrist)
        closed = 0.75 + 0.75 * np.sin(times * 1.9 + phase * 2)
        for index_, finger in enumerate(FINGERS):
            root = [(-0.03, -0.03, -0.03), (-0.03, 0, -0.09), (-0.01, 0, -0.095), (0.01, 0, -0.09), (0.03, 0, -0.08)][index_]
            at, bent = wrist + of([root[0] * sign, root[1], root[2]], hand), hand
            put(f"{side}-{finger}-1", at)
            for joint, size in enumerate((0.04, 0.025, 0.02)):
                bent = bent @ about(X, closed * (0.4 if finger == "thumb" else 0.9))
                at = at + of([0, 0, -size], bent)
                put(f"{side}-{finger}-{joint + 2}", at)
    chest = turn @ about(X, 0.08 * np.sin(times * 1.3))
    put("neck", hips + of([0, 0.02, 0.56], chest))
    head = turn @ about(Z, 0.5 * np.sin(times * 1.5)) @ about(X, 0.2 * np.sin(times * 2.2))
    for name, at in {"nose": (0, -0.12, 0.16), "left-eye": (0.03, -0.1, 0.2), "right-eye": (-0.03, -0.1, 0.2), "left-ear": (0.075, 0, 0.18), "right-ear": (-0.075, 0, 0.18)}.items():
        put(name, out[:, AT["neck"]] + of(at, head))
    # The left of somebody who looks into the camera is on the right.
    return out


def wander(random, count, fps, seconds, shape):
    """Noise that goes slowly, about 1 large."""
    wide = max(1, int(fps * seconds))
    raw = random.normal(size=(count + 6 * wide, *shape))
    kernel = np.exp(-0.5 * (np.arange(-3 * wide, 3 * wide + 1) / wide) ** 2)
    smooth = np.apply_along_axis(lambda it: np.convolve(it, kernel / np.sqrt((kernel**2).sum()), "valid"), 0, raw)
    return smooth[:count]


def film(path, begin, fps, seconds, at, looks, focal, taken, seed, blind=None, flips=None):
    """What the model for single pictures says about a film: right in the picture, and wrong in depth, slowly and with a tremble."""
    random = np.random.default_rng(seed)
    times = begin + np.arange(int(seconds * fps)) / fps
    ahead = (np.array(looks) - at) / np.linalg.norm(np.array(looks) - at)
    right = np.cross(ahead, Z) / np.linalg.norm(np.cross(ahead, Z))
    turn = np.stack([right, np.cross(ahead, right), ahead])
    true = (dance(times) - at) @ turn.T
    size = np.array([1920, 1080])
    # What a finger does is small, and so is how wrong it is.
    fine = np.ones((COUNT, 1))
    fine[solver.FINE] = 0.25
    image = true[..., :2] / true[..., 2:] * focal + size / 2 + 3 * wander(random, len(times), fps, 0.3, (COUNT, 2)) * fine + random.normal(size=(len(times), COUNT, 2)) * 1.5
    middle = (true[:, AT["left-hip"]] + true[:, AT["right-hip"]]) / 2
    off = wander(random, len(times), fps, 0.6, (COUNT, 3)) * np.array([0.012, 0.012, 0.05]) + random.normal(size=(len(times), COUNT, 3)) * 0.006
    wrist = np.zeros((len(times), COUNT, 3))
    for hand in HANDS:
        wrist[:, hand[1:]] = off[:, hand[:1]] * (1 - 0.25)
    shape = true - middle[:, None] + off * fine + wrist
    stands = middle * [1, 1, taken / focal] + wander(random, len(times), fps, 0.5, (3,)) * [0.01, 0.01, 0.08]
    # Half a second without anybody.
    for it in (image, shape, stands):
        it[int(3 * fps):int(3.5 * fps)] = np.nan
    sure = np.ones(image.shape[:2])
    if blind:
        # A hand that it cannot see is somewhere else every few pictures, and it is as sure of it as of all the rest.
        hand, first, last = blind
        there = np.flatnonzero((times >= first) & (times < last))
        leaps = np.repeat(random.normal(size=(len(there), 1, 3)) * [0.15, 0.15, 0.1], 1, 1)[np.arange(len(there)) // 4]
        image[there[:, None], hand] += leaps[..., :2] * focal / true[there[:, None], hand][..., 2:]
        shape[there[:, None], hand] += leaps
    if flips:
        # A hand of which it only guesses how it is turned: the back of it is where the palm is, and the thumb at the other side.
        hand, first, last = flips
        there = np.flatnonzero((times >= first) & (times < last))
        guess = shape[there[:, None], hand]
        across = guess[:, 5:6] - guess[:, 17:18]
        across /= np.linalg.norm(across, axis=-1, keepdims=True)
        away = guess - guess[:, :1]
        shape[there[:, None], hand] = guess - 2 * (away * across).sum(-1, keepdims=True) * across
        image[there[:, None], hand] = (shape[there[:, None], hand] + middle[there, None])[..., :2] / true[there[:, None], hand][..., 2:] * focal + size / 2
    np.savez(path, sure=sure, at=times - begin, image=image, shape=shape, stands=stands, focal=np.full(len(times), taken), size=size)


class Solves(unittest.TestCase):
    def test_two_sides_find_the_motion(self):
        with tempfile.TemporaryDirectory() as folder:
            folder = Path(folder)
            # In front at the height of a table, and at 50 degrees to the side with another speed, another lens and a later start. Its sound
            # comes 90 ms after its pictures, so whoever goes by a clap is wrong by as much.
            film(folder / "front.npz", 0.0, 30, 9, [0, 0, 0.9], [0, 3, 0.9], 1450, 1560, 1)
            film(folder / "side.npz", 0.651, 25, 7.5, [2.6, 0.9, 1.1], [0.1, 3.2, 0.9], 1700, 1560, 2)
            times = np.arange(30, 225) / 30
            wanted = dance(times)

            def off(points, which=slice(None)):
                turn, step = solver.lay_over(points.reshape(-1, 3), wanted.reshape(-1, 3), np.ones(points.size // 3))
                return np.linalg.norm(points @ turn.T + step - wanted, axis=-1)[:, which].mean() * 1000

            one = solver.View(folder / "front.npz", 0, times)
            raw = off(one.shape + one.stands[:, None])
            both = [one, solver.View(folder / "side.npz", 0.651 - 0.09, times)]
            points, stands, cameras = solver.solve(both, 30, say=print)
            body, hands = off(points), off(points, solver.FINE)
            slid = [np.linalg.norm(np.diff(points[:, sole], axis=0), axis=-1).max(-1)[np.minimum(stands[1:, side], stands[:-1, side]).min(-1) > 0.9] for side, sole in enumerate(SOLES)]
            slid = np.concatenate(slid).mean() * 30 * 1000
            print(f"one picture at a time {raw:.0f} mm, solved {body:.1f} mm, fingers {hands:.1f} mm, a standing foot goes {slid:.0f} mm/s, {[(c['focal'], c['pixels'], c['late']) for c in cameras]}")
            self.assertLess(body, 20)
            self.assertAlmostEqual(cameras[1]["late"], -0.09, delta=0.012)
            self.assertLess(body, raw / 3)
            self.assertLess(hands, 20)
            self.assertLess(slid, 25)
            self.assertLess(np.percentile(np.abs(points[:, np.array(SOLES).reshape(-1), 2])[stands.reshape(len(points), -1) > 0.9], 95), 0.02)
            solver.write(folder / "solved.json", points, stands, cameras, 30, times[0])
            told = json.loads((folder / "solved.json").read_text())
            row = told["frames"][10]
            self.assertEqual((len(told["frames"]), len(row["world"]), [len(hand) for hand in row["hands"]]), (195, 33, [21, 21]))
            # His left side is on the right of the picture, his head is up and his nose is nearer than his neck.
            self.assertGreater(row["world"][11][0], row["world"][12][0])
            self.assertLess(row["world"][0][1], row["world"][11][1])
            self.assertAlmostEqual(row["hips"][2], 0.88, delta=0.06)

    def test_a_hand_that_one_camera_cannot_see_is_where_the_other_one_has_it(self):
        with tempfile.TemporaryDirectory() as folder:
            folder = Path(folder)
            film(folder / "front.npz", 0.0, 30, 7, [0, 0, 0.9], [0, 3, 0.9], 1450, 1560, 1)
            film(folder / "side.npz", 0.0, 30, 7, [2.6, 0.9, 1.1], [0.1, 3.2, 0.9], 1700, 1560, 2, blind=(HANDS[0], 5.0, 6.0))
            times = np.arange(120, 205) / 30
            wanted = dance(times)
            points, *_ = solver.solve([solver.View(folder / name, 0, times) for name in ("front.npz", "side.npz")], 30)
            turn, step = solver.lay_over(points.reshape(-1, 3), wanted.reshape(-1, 3), np.ones(points.size // 3))
            off = np.linalg.norm(points @ turn.T + step - wanted, axis=-1) * 1000
            blind = (times >= 5) & (times < 6)
            print(f"a hand that one of two cameras sees {off[blind][:, HANDS[0]].mean():.0f} mm, at most {off[blind][:, HANDS[0][0]].max():.0f}, and the other one {off[blind][:, HANDS[1]].mean():.0f}")
            self.assertLess(off[blind][:, HANDS[0]].mean(), 45)

    def test_a_hand_that_one_camera_has_the_wrong_way_around_does_not_flip(self):
        with tempfile.TemporaryDirectory() as folder:
            folder = Path(folder)
            film(folder / "front.npz", 0.0, 30, 7, [0, 0, 0.9], [0, 3, 0.9], 1450, 1560, 1, flips=(HANDS[0], 4.6, 7.0))
            film(folder / "side.npz", 0.0, 30, 7, [2.6, 0.9, 1.1], [0.1, 3.2, 0.9], 1700, 1560, 2)
            # Neither of them counts for much, as with small hands that turn away.
            for name, sure in (("front.npz", 0.03), ("side.npz", 0.1)):
                file = dict(np.load(folder / name))
                file["sure"][:, HANDS[0]] = sure
                np.savez(folder / name, **file)
            times = np.arange(130, 200) / 30
            points, *_ = solver.solve([solver.View(folder / name, 0, times) for name in ("front.npz", "side.npz")], 30)
            turn, _ = solver.lay_over(points.reshape(-1, 3), dance(times).reshape(-1, 3), np.ones(points.size // 3))
            across = lambda body: body[:, HANDS[0][5]] - body[:, HANDS[0][17]]  # noqa: E731
            same = (across(points @ turn.T) * across(dance(times))).sum(-1)
            print(f"the wrong way around in {(same < 0).sum()} of {len(times)} pictures")
            self.assertEqual((same < 0).sum(), 0)

    def test_a_camera_that_takes_more_pictures_counts_as_much(self):
        with tempfile.TemporaryDirectory() as folder:
            folder = Path(folder)
            film(folder / "front.npz", 0.0, 30, 7, [0, 0, 0.9], [0, 3, 0.9], 1450, 1560, 1)
            film(folder / "side.npz", 0.0, 60, 7, [2.6, 0.9, 1.1], [0.1, 3.2, 0.9], 1700, 1560, 2)
            views = [solver.View(folder / name, 0, np.arange(120, 200) / 30) for name in ("front.npz", "side.npz")]
            for much in solver.calmer(views):
                self.assertGreater(much.mean(), 0.95)

    def test_what_leaps_at_one_end_or_before_a_gap_says_nothing_of_the_other(self):
        at = np.r_[np.arange(10), np.arange(60, 70)] / 30
        values = np.zeros((20, 1))
        values[[9, 19]] = 1.0
        self.assertEqual(np.flatnonzero(solver.spread(values, at, 2)[:, 0]).tolist(), [7, 8, 9, 17, 18, 19])

    def test_what_is_behind_a_body_is_hidden(self):
        # From straight ahead, with one hand before the belly and one behind the back.
        times = np.zeros(3)
        body = dance(times)
        hips = (body[:, AT["left-hip"]] + body[:, AT["right-hip"]]) / 2
        for hand, away in ((HANDS[0], -0.25), (HANDS[1], 0.25)):
            body[:, hand] += (hips + [0, away, 0.2] - body[:, hand[0]])[:, None]
        behind = solver.hidden(np.stack([body[..., 0], 1.2 - body[..., 2], body[..., 1]], -1))
        self.assertLess(behind[:, HANDS[0][0]].max(), 0.1)
        self.assertGreater(behind[:, HANDS[1][0]].min(), 0.9)
        feet = np.array(SOLES).reshape(-1)
        self.assertLess(behind[:, feet].max(), 0.1)

    def test_a_clock_that_is_a_little_off_and_a_gap(self):
        values, there = solver.resample(np.array([0.0, 0.1, 0.2, 0.9]), np.array([[0.0], [1.0], [2.0], [9.0]]), np.array([0.05, 0.15, 0.5, 1.5]))
        self.assertEqual(there.tolist(), [True, True, False, False])
        np.testing.assert_allclose(values[:2, 0], [0.5, 1.5])


if __name__ == "__main__":
    unittest.main()
