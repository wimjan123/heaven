"""One motion out of films of the same body from one or more sides.

    python tools/mocap/solve.py body.npz side.npz --offset 6.651 --out solved.json

Each .npz comes from watch.py: where the 70 points are in every picture, and what they look like in 3D to a model that sees only that
picture. No single picture knows depth. So this looks for the one body that fits all pictures at once: its bones keep their length, it does
not tremble, and a foot that stands stays where it is. Where the cameras stand it finds out from the body itself. Needs torch.

`--offset` is the second of the first film at which the other one begins, for each further film. Everything is in the time of the first film.
"""
import argparse
import json
import math
import os
from pathlib import Path
import sys

import numpy as np
import torch

sys.path.insert(0, str(Path(__file__).resolve().parent))
from points import AT, BONES, COUNT, HANDS, POSE, SOLES, TIES  # noqa: E402

# Half of how thick each part of a body is, in metres, for what it hides from a camera. Fingers go with the hand.
THICK = [(("left-shoulder", "left-hip"), 0.09), (("right-shoulder", "right-hip"), 0.09), (("neck", "left-hip"), 0.09), (("neck", "right-hip"), 0.09),
         (("left-ear", "right-ear"), 0.09)]
for _side in ("left", "right"):
    THICK += [((f"{_side}-shoulder", f"{_side}-elbow"), 0.045), ((f"{_side}-elbow", f"{_side}-wrist"), 0.035), ((f"{_side}-wrist", f"{_side}-middle-2"), 0.04),
              ((f"{_side}-hip", f"{_side}-knee"), 0.07), ((f"{_side}-knee", f"{_side}-ankle"), 0.05)]
# What can be behind something else, and how much is left of a point that is. The model says where it is all the same, and is as sure of it.
LIMBS = {side: {"arm": [AT[f"{side}-elbow"], AT[f"{side}-wrist"], *hand[1:]], "leg": [AT[f"{side}-{it}"] for it in ("knee", "ankle", "heel", "big-toe", "small-toe")]}
         for side, hand in zip(("left", "right"), HANDS)}
BEHIND = 0.1
# A guess jumps from one place to another. What gets faster by less than this, in metres a second in each second, is not a leap, and so much is
# left of one that is.
HASTY = 30.0
LEAPS = 0.01
# The focal length of the camera in a laptop against how wide its picture is.
LENS = 0.78
FINE = sorted({index for hand in HANDS for index in hand[1:]})


def resample(at, values, times):
    """What was seen at `at` as it was at `times`, on a straight line between two pictures. Also says where there was anything near."""
    after = np.clip(np.searchsorted(at, times), 1, len(at) - 1)
    before = after - 1
    gap = at[after] - at[before]
    share = np.clip((times - at[before]) / np.maximum(gap, 1e-6), 0, 1)
    shape = (-1,) + (1,) * (values.ndim - 1)
    there = (gap < 0.25) & (times >= at[0] - 1e-3) & (times <= at[-1] + 1e-3)
    return values[before] * (1 - share.reshape(shape)) + values[after] * share.reshape(shape), there


def lay_over(source, target, weights):
    """The turn and the step that bring points onto others."""
    w = weights / weights.sum()
    a, b = (source * w[:, None]).sum(0), (target * w[:, None]).sum(0)
    u, _, v = np.linalg.svd((source - a).T @ ((target - b) * w[:, None]))
    flip = np.diag([1, 1, np.sign(np.linalg.det(v.T @ u.T))])
    turn = v.T @ flip @ u.T
    return turn, b - turn @ a


def turn_of(vector):
    """Rotation vectors to matrices."""
    angle = vector.norm(dim=-1, keepdim=True).clamp_min(1e-9)
    x, y, z = (vector / angle).unbind(-1)
    zero = torch.zeros_like(x)
    k = torch.stack([zero, -z, y, z, zero, -x, -y, x, zero], -1).reshape(*vector.shape[:-1], 3, 3)
    sin, cos = angle[..., None].sin(), angle[..., None].cos()
    return torch.eye(3, dtype=vector.dtype, device=vector.device) + sin * k + (1 - cos) * (k @ k)


def vector_of(turn):
    """The other way around."""
    angle = math.acos(float(np.clip((np.trace(turn) - 1) / 2, -1, 1)))
    if angle < 1e-6:
        return np.zeros(3)
    axis = np.array([turn[2, 1] - turn[1, 2], turn[0, 2] - turn[2, 0], turn[1, 0] - turn[0, 1]])
    if angle > math.pi - 1e-3:
        values, vectors = np.linalg.eigh((turn + turn.T) / 2)
        axis = vectors[:, np.argmax(values)]
        return axis * angle
    return axis / np.linalg.norm(axis) * angle


def loose(square, far):
    """A square that stops growing once something is `far` too far off to be a matter of noise."""
    return far * far * (torch.sqrt(1 + square / (far * far)) - 1) * 2


def hidden(points):
    """How much of each point is behind another part of the same body, from 0 to 1, for a camera at zero. A limb never hides itself."""
    out = np.zeros(points.shape[:2])
    along = np.linspace(0, 1, 9)[:, None]
    for side, limbs in LIMBS.items():
        for limb, which in limbs.items():
            goes = points[:, which]
            far = np.linalg.norm(goes, axis=-1, keepdims=True)
            way = goes / np.maximum(far, 1e-6)
            for (a, b), thick in THICK:
                own = a.startswith(side) and (("hip" in a or "knee" in a) if limb == "leg" else not b.endswith("hip") and "ear" not in a and "hip" not in a and "knee" not in a)
                if own or limb == "leg" and "ear" in a:
                    continue
                part = points[:, None, AT[a]] * (1 - along) + points[:, None, AT[b]] * along
                # As far as just before the point, so that a hand that lies on something is not behind it.
                reach = np.clip(np.einsum("npk,nqk->npq", way, part), 0, np.maximum(far - 0.06, 0))
                off = np.linalg.norm(part[:, None] - way[:, :, None] * reach[..., None], axis=-1).min(-1)
                out[:, which] = np.maximum(out[:, which], np.clip((thick + 0.015 - off) / 0.03, 0, 1))
    return out


def spread(values, at, near):
    """The most of what is at so many pictures before and after each one, but not at the other side of a gap."""
    out = values.copy()
    for by in range(1, min(near, len(at) - 1) + 1):
        close = (at[by:] - at[:-by] < 0.25 + by / 60)[:, None]
        out[by:] = np.maximum(out[by:], np.where(close, values[:-by], 0))
        out[:-by] = np.maximum(out[:-by], np.where(close, values[by:], 0))
    return out


def hastes(image, points, there, times, focal):
    """How suddenly each point gets faster or slower around each moment, in metres a second in each second. On the same moments for every
    camera, because what trembles from one picture to the next looks faster to one that takes more of them."""
    out = np.zeros(points.shape[:2])
    if len(times) > 2:
        gap = times[1] - times[0]
        # In metres, by how far away that point is.
        found = np.linalg.norm(image[2:] - 2 * image[1:-1] + image[:-2], axis=-1) / gap**2 * np.maximum(points[1:-1, :, 2], 0.2) / focal
        out[1:-1] = np.where((there[2:] & there[1:-1] & there[:-2])[:, None], found, 0)
        out = spread(out, times, max(1, round(0.13 / gap)))
    return out


def calmer(views):
    """How much of each camera remains where a point leaps about in its films and in that of another one it does not. A quick hand is quick in
    all of them."""
    out = []
    for index, view in enumerate(views):
        others = [np.where(it.there[:, None] & (it.sure > 0.1), it.haste, np.inf) for at, it in enumerate(views) if at != index]
        calm = np.maximum(np.min(others, 0) * 1.5, HASTY) if others else np.inf
        out.append(np.clip((calm / np.maximum(view.haste, 1e-6)) ** 3, LEAPS, 1))
    return out


class View:
    """What one camera saw, at the times of the first one."""

    def __init__(self, path, offset, times):
        file = np.load(path)
        # Pictures in which nobody was are not there at all.
        file = {name: file[name] for name in file.files}
        some = np.isfinite(file["image"]).all((1, 2)) & np.isfinite(file["shape"]).all((1, 2)) & np.isfinite(file["stands"]).all(1)
        for name in ("image", "shape", "stands", "at", "focal", "sure"):
            if name in file:
                file[name] = file[name][some]
        if some.sum() < 2:
            sys.exit(f"nobody is in {Path(path).stem}")
        at = file["at"] + offset
        self.size = file["size"].astype(float)
        file.setdefault("sure", np.ones(file["image"].shape[:2]))
        self.file, self.at, self.times, self.late = file, at, times, 0.0
        self.focal = float(np.median(file["focal"]))
        self.known = bool(file["known"]) if "known" in file else False
        if not self.known:
            # The model takes a lens that is as long as the picture is from corner to corner. Those of laptops and phones look wider, and what
            # looks as large through one that looks wider is nearer.
            usual = LENS * self.size.max()
            self.file["stands"] = self.file["stands"] * [1, 1, usual / self.focal]
            self.focal = usual
        points = self.file["shape"] + self.file["stands"][:, None]
        behind = hidden(points)
        # Around the moments at which something goes away and comes back the model guesses as well.
        self.file["sure"] = self.file["sure"] * (1 - (1 - BEHIND) * spread(behind, self.at, 1))
        self.move(0.0)

    def move(self, by):
        """Looks again at what this camera saw, this many seconds later by its own clock than so far."""
        self.late += by
        for name in ("image", "shape", "stands", "sure"):
            value, self.there = resample(self.at, self.file[name].astype(float), self.times + self.late)
            setattr(self, name, value)
        self.haste = hastes(self.image, self.shape + self.stands[:, None], self.there, self.times, self.focal)


def solve(views, fps, rounds=(500, 700), device="cpu", say=lambda text: None):
    """Gives the points for each time in metres, on axes with X to the right of the first camera, Y away from it and Z up, with the ground at
    zero. Also where the cameras are, and how well it all fits."""
    count = len(views[0].there)
    tensor = lambda it: torch.tensor(np.asarray(it), dtype=torch.float32, device=device)  # noqa: E731
    first = views[0]
    points = first.shape + first.stands[:, None]
    # The model sees sizes right and distances only as well as it knows the lens, so the cameras are laid over each other by the body itself.
    turns, steps = [np.eye(3)], [np.zeros(3)]
    for view in views[1:]:
        both = np.flatnonzero(first.there & view.there)
        rough = np.stack([lay_over(first.shape[i], view.shape[i], np.ones(COUNT))[0] for i in both[:: max(1, len(both) // 200)]])
        u, _, v = np.linalg.svd(rough.sum(0))
        turn = u @ np.diag([1, 1, np.sign(np.linalg.det(u @ v))]) @ v
        turns.append(turn)
        steps.append(np.median(view.stands[both] - first.stands[both] @ turn.T, axis=0))
    # A hand begins as the camera has it that counts the most for it. One that begins as a guess, with the palm the other way, never turns over.
    counts = np.stack([view.sure * view.there[:, None] * calm for view, calm in zip(views, calmer(views))])
    held = np.stack([view.shape @ turn for view, turn in zip(views, turns)])
    for hand in HANDS:
        best = held[counts[:, :, hand].mean(-1).argmax(0), np.arange(count)][:, hand]
        points[:, hand] = points[:, hand[:1]] + best - best[:, :1]
    body = tensor(points).requires_grad_()
    spin = tensor([vector_of(turn) for turn in turns[1:]]).reshape(-1, 3).requires_grad_()
    step = tensor(steps[1:]).reshape(-1, 3).requires_grad_()
    lens = torch.zeros(len(views), device=device, requires_grad=True)
    late = torch.zeros(max(len(views) - 1, 1), device=device, requires_grad=True)
    edges = torch.tensor([[AT[a], AT[b]] for a, b in BONES + TIES], device=device)
    bones = len(BONES)
    with torch.no_grad():
        seen = [tensor(view.shape) for view in views]
        spans = [(it[:, edges[:, 0]] - it[:, edges[:, 1]]) for it in seen]
        lengths = torch.stack([it.norm(dim=-1).median(0).values for it in spans]).mean(0)
    size = lengths[:bones].log().detach().clone().requires_grad_()
    image, sure, rate = [], [], []

    def look():
        image[:] = [tensor(view.image) for view in views]
        sure[:] = [tensor(view.sure * view.there[:, None] * calm) for view, calm in zip(views, calmer(views))]
        rate[:] = [torch.gradient(it, dim=0)[0] * fps for it in image]
        spans[:] = [it[:, edges[:, 0]] - it[:, edges[:, 1]] for it in (tensor(view.shape) for view in views)]

    look()
    middle = [tensor(view.size / 2) for view in views]
    fine = torch.zeros(COUNT, dtype=torch.bool, device=device)
    fine[FINE] = True
    # How far off each kind of thing may be: pixels in a picture of 1080 rows, and metres.
    pixels = torch.where(fine, 8.0, 7.0)
    shapes = torch.where(fine[edges].any(-1), 0.012, 0.05)
    # The model never sees a finger that no hand could make, and two cameras that do not quite agree on such small things do. So how a hand is
    # shaped counts for more than where each part of it is in the picture.
    like_hands = torch.where(fine[edges].any(-1), 4.0, 1.0)
    jolts = torch.where(fine, 14.0, 9.0) / fps**2
    soles = torch.tensor(SOLES, device=device).reshape(-1)
    deep = tensor([1.0, 1.0, 2.5])
    parts = {}
    hands = torch.tensor(HANDS, device=device)
    palms = tensor([1.0, -1.0])[:, None]

    def bent():
        """How far fingers bend in ways that no finger does. Two cameras that do not agree otherwise turn a part of one over between them."""
        hand = body[:, hands]
        unit = lambda it: it / it.norm(dim=-1, keepdim=True).clamp_min(1e-4)  # noqa: E731
        ahead = unit((hand[:, :, 5] + hand[:, :, 17]) / 2 - hand[:, :, 0])
        out = unit(torch.linalg.cross(ahead, hand[:, :, 5] - hand[:, :, 17])) * palms
        side = torch.linalg.cross(out, ahead)
        # The four fingers from their roots: three parts each.
        roots = hand[:, :, 5:].reshape(*hand.shape[:2], 4, 4, 3)
        first, second, third = unit(roots[..., 1:, :] - roots[..., :-1, :]).unbind(-2)
        dot = lambda a, b: (a * b).sum(-1)  # noqa: E731
        ahead, out, side = ahead[:, :, None], out[:, :, None], side[:, :, None]
        over = lambda it: it.clamp_min(0).square()  # noqa: E731
        # The root goes no further back than so, nor aside, and into the palm until it stands straight on it.
        wrong = over(-0.35 - dot(first, out)) + over(-0.2 - dot(first, ahead)) + over(dot(first, side).abs() - 0.45)
        # What comes after it only bends to the palm, and never flat back onto the part before.
        for before, after in ((first, second), (second, third)):
            turns = dot(torch.linalg.cross(before, after), unit(torch.linalg.cross(ahead, out)).expand_as(before))
            wrong = wrong + over(-0.2 - turns) + over(-0.4 - dot(before, after))
        return (wrong / 0.1**2).sum() / count

    def misfit(stands, up, ground):
        rotations = torch.cat([torch.eye(3, device=device)[None], turn_of(spin)])
        shifts = torch.cat([torch.zeros(1, 3, device=device), step])
        total = 0
        for index, view in enumerate(views):
            local = body @ rotations[index].T + shifts[index]
            focal = view.focal * lens[index].exp()
            flat = local[..., :2] / local[..., 2:].clamp_min(0.2) * focal + middle[index]
            wanted = image[index] + (rate[index] * late[index - 1] if index else 0)
            off = ((flat - wanted) * (1080 / min(view.size)) / pixels[:, None]).square().sum(-1)
            fits = (loose(off, 3.0) * sure[index]).sum() / count
            # One picture is right about what is beside something, and much less so about what is behind it.
            ways = (local[:, edges[:, 0]] - local[:, edges[:, 1]] - spans[index]) / shapes[:, None] / deep
            weight = torch.minimum(sure[index][:, edges[:, 0]], sure[index][:, edges[:, 1]])
            like = (loose(ways.square().sum(-1), 2.0) * weight * like_hands).sum() / count
            parts[f"pixels {index}"], parts[f"shape {index}"] = fits, like
            total = total + fits + 0.15 * like
            # A lens that nobody measured is about what the model took it for.
            total = total + (lens[index] / (0.02 if view.known else 0.25)).square() * 20
        long = (body[:, edges[:bones, 0]] - body[:, edges[:bones, 1]]).norm(dim=-1)
        parts["length"] = ((long - size.exp()) / 0.004).square().sum() / count * 0.2
        # Trouble in a picture only makes a bone look longer, so this is no more than a hint.
        parts["size"] = ((size - lengths[:bones].log()) / 0.3).square().sum() * 0.5
        jolt = (body[2:] - 2 * body[1:-1] + body[:-2]) / jolts[:, None]
        parts["jolt"] = loose(jolt.square().sum(-1), 3.0).sum() / count
        parts["bent"] = bent()
        total = total + parts["length"] + parts["size"] + parts["jolt"] + parts["bent"] + (late * 1000 / 100).square().sum()
        if stands is not None:
            feet = body[:, soles]
            slides = (feet[1:] - feet[:-1]) * fps / 0.03
            parts["slides"] = (loose(slides.square().sum(-1), 4.0) * torch.minimum(stands[1:], stands[:-1])).sum() / count
            high = (feet @ up - ground) / 0.01
            parts["ground"] = (loose(high.square(), 4.0) * stands).sum() / count
            total = total + parts["slides"] + parts["ground"]
        return total

    @torch.no_grad()
    def rescale():
        """Everything larger or smaller at once looks the same in every picture, so only the size of the body itself says how large it is, and
        small steps of single points take forever to get there."""
        rotations = torch.cat([torch.eye(3, device=device)[None], turn_of(spin)])
        found = body[:, edges[:, 0]] - body[:, edges[:, 1]]
        above = below = 0
        for index in range(len(views)):
            local, weight = found @ rotations[index].T / deep, torch.minimum(sure[index][:, edges[:, 0]], sure[index][:, edges[:, 1]])[..., None]
            above, below = above + (local * spans[index] / deep * weight).sum(), below + (local * local * weight).sum()
        by = above / below
        body.mul_(by), step.mul_(by), size.add_(by.log())

    def improve(steps_, stands=None, up=None, ground=None):
        ways = [{"params": [body], "lr": 0.012}, {"params": [spin, step], "lr": 0.004}, {"params": [lens, size], "lr": 0.003}, {"params": [late], "lr": 0.002}]
        tries = torch.optim.Adam(ways, betas=(0.9, 0.98))
        slower = torch.optim.lr_scheduler.LambdaLR(tries, lambda it: min(1, (it + 5) / 25) * (0.02 + 0.98 * (0.5 + 0.5 * math.cos(math.pi * min(1, it / steps_)))))
        for turn in range(steps_):
            if turn % 100 == 0:
                rescale()
            tries.zero_grad()
            misfit(stands, up, ground).backward()
            tries.step()
            slower.step()

    improve(rounds[0])
    # What a clock is off by shows as a straight line in the pictures, and only nearly so. So it looks again at another time until nothing
    # is left of it.
    for _ in range(6):
        off = late.detach().cpu().numpy()[:len(views) - 1]
        if not len(off) or np.abs(off).max() < 0.002:
            break
        for view, by in zip(views[1:], off):
            view.move(float(by))
        with torch.no_grad():
            late.zero_()
        look()
        improve(rounds[0] // 4)
    say("first round " + ", ".join(f"{name} {float(value.detach()):.2f}" for name, value in parts.items()))
    up, ground, stands = floor(body.detach().cpu().numpy(), fps)
    for turn in range(2):
        improve(rounds[1] // 2, tensor(stands), tensor(up), float(ground))
        up, ground, stands = floor(body.detach().cpu().numpy(), fps)
    say("last round " + ", ".join(f"{name} {float(value.detach()):.2f}" for name, value in parts.items()))

    # Upright, with the ground at zero and away from the first camera ahead.
    away = np.array([0.0, 0.0, 1.0]) - up * up[2]
    away /= np.linalg.norm(away)
    axes = np.stack([np.cross(away, up), away, up])
    found = body.detach().cpu().numpy() @ axes.T - np.array([0, 0, ground])
    rotations = turn_of(spin).detach().cpu().numpy()
    cameras = [{"turn": axes.tolist(), "at": [0.0, 0.0, -float(ground)]}]
    for index in range(len(views) - 1):
        at = -rotations[index].T @ step[index].detach().cpu().numpy()
        cameras.append({"turn": (axes @ rotations[index].T).tolist(), "at": (axes @ at - np.array([0, 0, ground])).tolist()})
    for index, camera in enumerate(cameras):
        camera["focal"] = float(views[index].focal * lens[index].detach().exp())
        camera["late"] = float(late[index - 1].detach()) if index else 0.0
        camera["pixels"] = misses(found, views[index], camera, fps)
        camera["late"] += views[index].late
    return found, stands.reshape(count, 2, 3), cameras


def misses(points, view, camera, fps):
    """How many pixels the middle point is off in the pictures of a camera."""
    turn, at = np.array(camera["turn"]), np.array(camera["at"])
    local = (points - at) @ turn
    flat = local[..., :2] / local[..., 2:] * camera["focal"] + view.size / 2
    # Where he was when that camera looked, which is a little earlier or later than its clock says.
    wanted = view.image + np.gradient(view.image, axis=0) * fps * camera["late"]
    off = np.linalg.norm(flat - wanted, axis=-1)[view.there]
    return round(float(np.median(off)), 2) if off.size else None


def floor(points, fps):
    """Which way is up, how high the ground is that way, and how much each point of a sole stands on it."""
    feet = points[:, np.array(SOLES).reshape(-1)]
    speed = np.linalg.norm(np.gradient(feet, axis=0), axis=-1) * fps
    # A body stands upright on average. That is enough to find what is low, and what is low and still says the rest.
    spine = points[:, AT["neck"]] - (points[:, AT["left-hip"]] + points[:, AT["right-hip"]]) / 2
    legs = (points[:, AT["left-hip"]] + points[:, AT["right-hip"]] - points[:, AT["left-ankle"]] - points[:, AT["right-ankle"]]) / 2
    up = np.median(spine / np.linalg.norm(spine, axis=-1, keepdims=True) + legs / np.linalg.norm(legs, axis=-1, keepdims=True), axis=0)
    up /= np.linalg.norm(up)
    ground = None
    for _ in range(6):
        high = feet @ up
        ground = np.percentile(high[speed < np.percentile(speed, 40)], 20) if ground is None else ground
        near = (speed < 0.25) & (np.abs(high - ground) < 0.06)
        if near.sum() < 20:
            break
        flat = feet[near]
        centre = flat.mean(0)
        spread = np.linalg.svd(flat - centre, full_matrices=False)
        # Feet that stay on one spot lie on a line or a point, which says nothing about the slope.
        if spread[1][1] / math.sqrt(len(flat)) > 0.05:
            normal = spread[2][2] * np.sign(spread[2][2] @ up)
            if normal @ up > math.cos(math.radians(25)):
                up = normal
        ground = float(np.median(flat @ up))
    high = feet @ up - ground
    stands = np.clip((0.35 - speed) / 0.2, 0, 1) * np.clip((0.07 - np.abs(high)) / 0.03, 0, 1)
    # A heel begins to come up long before it is far off the ground, and the ankle shows it first. Whoever keeps it down any longer pulls the
    # whole body down with it at every step.
    for side, name in enumerate(("left", "right")):
        ankle = points[:, AT[f"{name}-ankle"]] @ up
        heel = side * 3
        flat = stands[:, heel:heel + 3].min(-1) > 0.9
        if flat.sum() > 5:
            stands[:, heel] *= np.clip((0.022 - (ankle - np.median(ankle[flat]))) / 0.01, 0, 1)
    # A touch of one picture is none.
    wide = min(max(3, round(fps * 0.1)), len(stands) - 1) | 1
    kernel = np.ones(wide) / wide
    stands = np.stack([np.convolve(row, kernel, "same") for row in stands.T], 1)
    return up, ground, stands


def write(path, points, stands, cameras, fps, begins):
    """The motion as Regie reads it: like pose.json, but from both sides and in its place."""
    middle = (points[:, AT["left-hip"]] + points[:, AT["right-hip"]]) / 2
    # Right, down and away, as a camera has it.
    local = lambda it: np.stack([it[..., 0], -it[..., 2], it[..., 1]], -1).round(4).tolist()  # noqa: E731
    rows = []
    for index, body in enumerate(points):
        body = body - middle[index]
        rows.append({"at": round(begins + index / fps, 4), "world": local(body[POSE]), "hands": [local(body[hand]) for hand in HANDS],
                     "hips": middle[index].round(4).tolist(), "stands": [[round(float(foot[0]), 2), round(float(foot[1:].max()), 2)] for foot in stands[index]]})
    about = ("One body out of every film of this recording. For each picture: world has the 33 points of MediaPipe Pose in metres from the middle of "
             "the hips, with y down and z away from the first camera, hands the 21 points of the left and the right hand likewise, hips where the "
             "middle of the hips is with z up from the ground, and stands how sure it is that the heel and the ball of the left and of the right foot are on the ground.")
    # Whole or not at all, and only for its owner.
    half = Path(path).with_name("." + Path(path).name)
    half.unlink(missing_ok=True)
    with open(os.open(half, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600), "w") as file:
        json.dump({"about": about, "fps": fps, "cameras": cameras, "frames": rows}, file)
    os.replace(half, path)


def main():
    asks = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    asks.add_argument("films", nargs="+", type=Path)
    asks.add_argument("--offset", type=float, action="append", default=[])
    asks.add_argument("--fps", type=float, default=30)
    asks.add_argument("--zero", type=float, default=0, help="the second of the first film at which the recording begins")
    asks.add_argument("--range", type=float, nargs=2, help="seconds of the recording")
    asks.add_argument("--out", type=Path, required=True)
    asks.add_argument("--device", default="cuda" if torch.cuda.is_available() else "cpu")
    told = asks.parse_args()
    if len(told.offset) != len(told.films) - 1:
        asks.error("give one --offset for every film after the first")
    at = np.load(told.films[0])["at"] - told.zero
    begin, end = told.range or (at[0], at[-1])
    times = np.arange(math.ceil(max(begin, at[0]) * told.fps), math.floor(min(end, at[-1]) * told.fps) + 1) / told.fps
    views = [View(path, offset - told.zero, times) for path, offset in zip(told.films, [0.0] + told.offset)]
    # It begins and ends where every camera sees somebody. A gap in between is filled by what comes before and after it.
    # Before and after that is only a guess of one of them, such as when somebody walks up to a camera to stop it.
    seen = np.flatnonzero(np.all([view.there for view in views], 0))
    if not len(seen):
        sys.exit("nobody is in all of the films at once in these seconds")
    if seen[0] > 0 or seen[-1] < len(times) - 1:
        times = times[seen[0]:seen[-1] + 1]
        views = [View(path, offset - told.zero, times) for path, offset in zip(told.films, [0.0] + told.offset)]
    if len(times) < told.fps:
        sys.exit("all of the films see somebody for less than a second")
    points, stands, cameras = solve(views, told.fps, device=told.device, say=print)
    write(told.out, points, stands, cameras, told.fps, times[0])
    for path, camera in zip(told.films, cameras):
        print(f"{path.name}: {camera['pixels']} pixels off, focal {camera['focal']:.0f}, {camera['late'] * 1000:+.0f} ms, at {np.round(camera['at'], 2).tolist()}")


if __name__ == "__main__":
    main()
