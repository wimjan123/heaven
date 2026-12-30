"""A door that nobody holds any more, with a closer on it. Its weight keeps it going, the spring of the closer brings it back, and the oil in
there brakes it. So how far it swings on and when it falls shut follows from how somebody let go of it. Needs numpy only.

`closer` in the shape of a door says what is on it:
`weighs` kilograms and `wide` metres of the leaf, `spring` what the closer pulls with while the door is shut and at 90 degrees, in newton metres,
`sweeps` and `latches` the degrees per second that its two valves let through, the second one within `from` degrees, `checks` the angle
from which the oil also brakes a door that somebody throws open, and `stops` the angle at which it meets the bumper on the floor.
"""

from functools import lru_cache

import numpy as np

STEP = 1 / 2400         # Seconds.
LASTS = 30              # Seconds after which any door is shut.
RUBS = 0.9              # Newton metres in the hinges.
BACK = 0.18             # How much of its speed the frame gives back.
BOUNCES = 0.3           # And the rubber of the bumper.
PLAY = 0.12             # Degrees that a door can move once the bolt is in.


@lru_cache(maxsize=64)
def _swing(weighs, wide, spring, sweeps, latches, near, checks, stops, angle, speed):
    heavy = weighs * wide**2 / 3
    turn, goes, caught, out = np.radians(angle), np.radians(speed), False, []
    stops = np.radians(stops)
    shut = None
    for step in range(round(LASTS / STEP)):
        out.append(turn)
        open_ = np.degrees(turn)
        pulls = spring[0] + (spring[1] - spring[0]) * min(open_ / 90, 1.3)
        if goes < 0:
            # Oil through a hole brakes with the square of the speed. Each valve is set to a speed at which that and the spring are equal.
            share = min(max((open_ - near) / 3 + 0.5, 0), 1)
            limit = np.radians(latches + (sweeps - latches) * share)
            brakes = pulls * (goes / limit) ** 2 + RUBS
        else:
            hard = min(max((open_ - checks) / 12, 0), 1.5)
            brakes = -(goes * (0.8 + 60 * hard) + (RUBS if goes > 0 else 0))
        goes += (brakes - pulls) / heavy * STEP
        turn += goes * STEP
        if turn >= stops:
            turn, goes = stops, -goes * BOUNCES
        if turn <= 0:
            shut = step * STEP if shut is None else shut
            turn, goes, caught = 0.0, -goes * BACK, True
        elif caught and turn > np.radians(PLAY):
            turn, goes = np.radians(PLAY), min(goes, 0.0)
        if caught and abs(goes) < 1e-3 and turn < 1e-5:
            break
    return np.degrees(out), shut


def _of(closer, angle, speed):
    spring = tuple(map(float, closer["spring"]))
    return _swing(closer["weighs"], closer["wide"], spring, closer["sweeps"], closer["latches"], closer["from"], closer["checks"], closer["stops"], round(float(angle), 4), round(float(speed), 3))


def swing(closer, angle, speed, passed):
    """Degrees that it is open, so many seconds after somebody let go of it at an angle with a speed. More than zero is open."""
    turns, _ = _of(closer, angle, speed)
    return np.interp(np.maximum(passed, 0), np.arange(len(turns)) * STEP, turns)


def shuts(closer, angle, speed):
    """Seconds until it touches its frame."""
    return _of(closer, angle, speed)[1]
