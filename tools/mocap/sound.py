"""How much later one film began than another, by what both of them hear."""
import subprocess

import numpy as np

RATE = 8000
STEP = 40


def listen(path):
    asked = ["-map", "0:a:0", "-ac", "1", "-ar", str(RATE), "-af", "aresample=async=1:first_pts=0", "-f", "f32le", "-"]
    got = subprocess.run(["ffmpeg", "-v", "error", "-nostdin", "-i", str(path), *asked], capture_output=True, check=True).stdout
    return np.frombuffer(got, np.float32)


def rises(sound):
    """How much louder it gets in each 5 ms. Two microphones hardly agree about anything else."""
    rows = sound[:len(sound) // STEP * STEP].reshape(-1, STEP).astype(float)
    loud = np.log(rows.std(1) + 1e-4)
    loud = np.convolve(loud, np.ones(3) / 3, "same")
    up = np.maximum(np.diff(loud, prepend=loud[:1]), 0)
    return (up - up.mean()) / (up.std() + 1e-9)


def offset(first, other):
    """The second of the first sound at which the other one begins, and how far that one stands out against the next best."""
    a, b = rises(first), rises(other)
    size = 1 << int(np.ceil(np.log2(len(a) + len(b))))
    fits = np.fft.irfft(np.fft.rfft(a, size) * np.conj(np.fft.rfft(b, size)), size)
    shifts = np.arange(size)
    shifts[shifts >= len(a)] -= size
    # At least five seconds together, or a third of the shorter one, and few seconds together do not win by chance.
    both = np.minimum(len(a), shifts + len(b)) - np.maximum(0, shifts)
    least = min(5 * RATE // STEP, min(len(a), len(b)) // 3)
    score = np.where(both >= least, fits / np.sqrt(np.maximum(both, 1)), -np.inf)
    best = int(np.argmax(score))
    near = np.abs(shifts - shifts[best]) < 0.25 * RATE / STEP
    second = np.max(np.where(near, -np.inf, score))
    # Too short to compare it with any other moment is not sure at all.
    return shifts[best] * STEP / RATE, float(score[best] / max(second, 1e-9)) if np.isfinite(second) else 0.0
