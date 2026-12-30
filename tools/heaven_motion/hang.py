"""A thing that hangs from one point and swings there.

Its weight, the way it was let go and the way its point goes on decide how it swings. The staging says where that point is and when it
begins to hang, and nothing after that. It is worked out in small steps ahead of time, so a scene always gets the same answer.
"""
import numpy as np

STEP = 1 / 480
GRAVITY = np.array([0, 0, -9.81])

def turned(way):
    """The matrix of a turn: a vector along its axis, as long as its angle."""
    angle = np.linalg.norm(way)
    if angle < 1e-12:
        return np.eye(3)
    x, y, z = way / angle
    k = np.array([[0, -z, y], [z, 0, -x], [-y, x, 0]])
    return np.eye(3) + np.sin(angle) * k + (1 - np.cos(angle)) * k @ k


def turn_of(m):
    """And back."""
    angle = np.arccos(np.clip((np.trace(m) - 1) / 2, -1, 1))
    way = np.array([m[2, 1] - m[1, 2], m[0, 2] - m[2, 0], m[1, 0] - m[0, 1]])
    size = np.linalg.norm(way)
    return way / size * angle if size > 1e-9 else np.zeros(3)


def swing(t, pivot, given, start, rest=None, until=np.inf, *, length, damping, twist, limit, rebound):
    """How it lies at every moment of `t`, as matrices whose Z is up when it hangs still.

    `pivot` is where its point is at those moments, and `given` how it lay in the hand that had it before `start`. With `rest`, it hangs on
    something upright: it knocks against that at its own +Y side, and its loop turns back to lie as `rest`. After `until` nobody sees it any more."""
    out = given.copy()
    if rest is not None:
        rest = np.broadcast_to(rest, given.shape)
    begin = int(np.searchsorted(t, start - 1e-6))
    if begin >= len(t) or (begin == 0 and t[0] > start + 0.1):
        # It has hung here for a while already.
        if rest is not None and begin < len(t):
            out[:] = rest
        return out
    now, spin = given[begin].copy(), np.zeros(3)
    if begin > 0 and t[begin] > t[begin - 1]:
        spin = turn_of(given[begin] @ given[begin - 1].T) / (t[begin] - t[begin - 1])
    speed = np.gradient(pivot, t, axis=0) if len(t) > 1 else np.zeros_like(pivot)
    pushes = np.gradient(speed, t, axis=0) if len(t) > 1 else np.zeros_like(pivot)
    # From here on its point stays where it is.
    moves = np.flatnonzero(np.abs(pivot - pivot[-1]).max(1) > 1e-6)
    stands = moves[-1] + 2 if len(moves) else 0
    for i in range(begin + 1, len(t)):
        if t[i] > until + 0.5:
            out[i:] = now
            break
        if rest is not None and i > stands and np.linalg.norm(spin) < 0.004 and np.linalg.norm(turn_of(rest[i] @ now.T)) < 0.002:
            # It hangs still, and goes on doing that.
            out[i:] = rest[i:]
            break
        span = t[i] - t[i - 1]
        count = max(int(np.ceil(span / STEP)), 1)
        h = span / count
        for k in range(count):
            push = pushes[i - 1] + (pushes[i] - pushes[i - 1]) * (k + 0.5) / count
            down = -now[:, 2]
            spin = spin + np.cross(down, GRAVITY - push) / length * h
            if rest is not None:
                off = turn_of(rest[i] @ now.T)[2]
                spin[2] += off * twist * h
            spin = spin * np.exp(-damping * h)
            now = turned(spin * h) @ now
            if rest is not None:
                # The grip goes straight down behind it, at its own +Y, and it does not come through that.
                into = np.arcsin(np.clip(now[2, 1], -1, 1)) - np.arcsin(limit)
                if into > 0:
                    axis = np.cross(now[:, 1], [0, 0, 1])
                    axis /= max(np.linalg.norm(axis), 1e-9)
                    now = turned(-axis * into) @ now
                    spin = spin - axis * max(spin @ axis, 0) * (1 + rebound)
        u, _, v = np.linalg.svd(now)
        now = u @ v
        out[i] = now
    return out
