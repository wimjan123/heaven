"""Balance above moving feet. Metres, seconds, kg. Z points up.

The step planner chooses footholds. Solve the horizontal inverted pendulum
over the whole take so the body starts transferring *before* a foot leaves.
Use the first full-body pass to measure the mass offset, then solve the
limbs again around the loaded pelvis, keeping the support foot in place.
"""
import numpy as np

G = 9.81


def centre_of_mass(pos):
    """Segment masses as fractions of body mass, concentrated at their centres."""
    centre = 0.50 * (pos["pelvis"] + pos["spine_05"]) / 2 + 0.08 * pos["head"]
    for s in "lr":
        for near, far, share in (("thigh", "calf", 0.10), ("calf", "foot", 0.05),
                                 ("upperarm", "lowerarm", 0.03), ("lowerarm", "hand", 0.02)):
            centre += share * (pos[near + "_" + s] + pos[far + "_" + s]) / 2
        centre += 0.01 * pos["foot_" + s]
    return centre


def preview(t, pressure, height, grip):
    """Solve x'' = g (x - p) / h. The bounded solution is the two-sided
    exponential response to the centre of pressure p. Solve the finite
    differences with zero endpoint velocities. Nonuniform dt matters when
    the planner uses a sparse lead-in before a full-rate window.

    Beyond the friction cone the ground can transmit only mu times the
    normal force. Move the effective support towards the mass until the
    acceleration is attainable.
    """
    centre = _pendulum(t, pressure, height)
    contact = pressure
    for _ in range(64):
        delta = centre - pressure
        slip = np.maximum(0, 1 - grip * height / np.maximum(np.linalg.norm(delta, axis=1), 1e-8))
        next_contact = pressure + slip[:, None] * delta
        if np.max(np.abs(next_contact - contact)) < 1e-6:
            break
        contact = next_contact
        centre = _pendulum(t, contact, height)
    return centre, contact


def _pendulum(t, pressure, height):
    dt = np.diff(t)
    left, right = np.r_[dt[0], dt], np.r_[dt, dt[-1]]
    scale = 2 * height / (G * (left + right))
    lo, hi = -scale / left, -scale / right
    lo[0] = hi[-1] = 0
    diag = 1 - lo - hi
    # Eliminate every other neighbour in parallel. Each pass doubles the spacing.
    values = pressure.copy()
    step = 1
    while step < len(t):
        a, b = slice(step, None), slice(None, -step)
        l, r = lo[a] / diag[b], hi[b] / diag[a]
        before = values.copy()
        values[a] -= l[:, None] * before[b]
        values[b] -= r[:, None] * before[a]
        diag[a] -= l * hi[b]
        diag[b] -= r * lo[a]
        lo[a], hi[b] = -l * lo[b], -r * hi[a]
        lo[:step], hi[-step:] = 0, 0
        step *= 2
    return values / diag[:, None]


def spring(t, force, mass, stiffness, damping):
    """Implicit Euler for a loaded spring. Keep momentum across foot strikes."""
    out = np.zeros_like(force)
    v = np.zeros(force.shape[1])
    for i, dt in enumerate(np.diff(t), 1):
        v = (mass[i] * v + dt * (force[i] - stiffness * out[i - 1])) / (mass[i] + dt * (damping + dt * stiffness))
        out[i] = out[i - 1] + dt * v
    return out


def balance(t, pos, mass, loads, active, feet, holds, ground, strides, grip):
    """Pelvis correction and load response for planted feet and two hand loads."""
    shift = np.zeros((len(t), 3))
    hands = {s: np.zeros_like(shift) for s in "lr"}
    load = loads["l"] + loads["r"]
    pressure = (feet[0] + feet[1]) / 2
    on = holds[0] + holds[1]
    share = np.divide(holds[0], on, out=np.full_like(on, 0.5), where=on > 0)
    pressure += (feet[0] - feet[1]) * (share - 0.5)[:, None]

    centre = centre_of_mass(pos)
    moment = sum(loads[s][:, None] * (pos["hand_" + s] - centre) for s in "lr")
    centre += moment / (mass + load)[:, None]
    floor = ground["l"] * share + ground["r"] * (1 - share)
    height = np.clip(centre[:, 2] - floor, 0.5, 1.4)
    # Keep unrelated poses outside the walking interval out of the preview.
    pressure = centre[:, :2] + active[:, None] * (pressure - centre[:, :2])
    target, contact = preview(t, pressure, height, grip)
    acceleration = G * (target - contact) / height[:, None]
    # Feet stay planted, so only part of the body follows a pelvis correction.
    offset = (target - centre[:, :2]) * (mass + load)[:, None] / (0.82 * mass + load)[:, None]
    offset *= np.minimum(1, 0.105 / np.maximum(np.linalg.norm(offset, axis=1, keepdims=True), 1e-8))
    shift[:, :2] = offset
    # Extra compression from the carried weight and the transfer onto a single leg.
    force = -G * (load + 0.095 * mass * (2 - np.minimum(on, 2)))
    shift[:, 2:] = spring(t, force[:, None], mass + load, 19000, 1450)
    shift *= active[:, None]

    for s, other in (("l", "r"), ("r", "l")):
        kg = loads[s]
        if not kg.any():
            continue
        # A carried load lags the shoulder under acceleration. The arm
        # counters the opposite leg with less excursion under a heavy load.
        drive = np.zeros_like(shift)
        drive[:, :2] = 16 * (strides[other] - strides[s]) - kg[:, None] * acceleration
        drive[:, 2] = -kg * G * 0.18
        travel = spring(t, drive, kg + 2.5, 420, 58)
        w = np.clip(kg / 0.4, 0, 1)
        hands[s] = np.clip(travel, -0.055, 0.055) * (active * (w**3 * (10 - 15 * w + 6 * w * w)))[:, None]
    return shift, hands


def buckle(elapsed, height, speed, mass, contact):
    """Vertical knee collapse with passive leg resistance and unilateral knee contact.

    A planted shin folds under the thigh. Contact is the height of the pelvis
    with the knees down. Use the same substeps for a whole shot or a window.
    """
    dt = 1 / 480
    count = int(np.ceil(max(0, elapsed.max()) / dt))
    z = np.empty(count + 1)
    z[0] = height
    for i in range(count):
        # The legs resist flexion. Once the knees touch, clothing and soft
        # tissue absorb the impact. Neither can pull the body into the floor.
        v = (speed - G * dt) / (1 + 520 * dt / mass)
        if z[i] + v * dt < contact:
            k, c = 62000, 2700
            v = max(v, (mass * v + dt * k * (contact - z[i])) / (mass + dt * (c + dt * k)))
        z[i + 1] = z[i] + dt * v
        speed = v
    return np.interp(elapsed, np.arange(count + 1) * dt, z)


def swings(after, rate, calm, begins, speed):
    whole = 2 * np.pi * rate
    own = whole * np.sqrt(1 - calm**2)
    return np.exp(-calm * whole * after) * (begins * np.cos(own * after) + (speed + calm * whole * begins) / own * np.sin(own * after))

def lifted(at, left, right, t, start, end):
    """Translation of a level load carried at two points. The midpoint
    follows the grip until the release solver takes over, including the
    two samples it needs for the initial velocity."""
    grip = (left + right) * 0.5
    first, last = (int(np.argmin(abs(t - when))) for when in (start, end))
    return at + (grip[np.clip(np.arange(len(t)), first, last)] - grip[first])
