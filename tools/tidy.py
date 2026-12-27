"""Prune old Cargo build artifacts when target/ grows above 3 GB.

    python3 tools/tidy.py target [--look]

Below 3 GB everything stays. Above it, removes artifacts in order: builds older than the two newest per crate,
test binaries, older incremental sessions, and finally full profile caches. Skips deletion while Cargo or a built
binary from that target directory is running.
"""
from collections import defaultdict
import fcntl
import os
from pathlib import Path
import shutil
import sys

ENOUGH, KEEP = 3_000_000_000, 2


def size(folder):
    """Of what is only here. The programs that cargo puts beside `build` are the same files once more."""
    total, seen = 0, set()
    for at, _, names in os.walk(folder):
        for name in names:
            about = os.lstat(os.path.join(at, name))
            if about.st_ino not in seen:
                seen.add(about.st_ino)
                total += about.st_size
    return total


def steps(profile):
    """What may go, the least useful first."""
    kinds = defaultdict(list)
    for unit in profile.glob("build/heaven*/*/"):
        time = unit / "fingerprint/invoked.timestamp"
        if time.exists():
            names = sorted(it.name for it in time.parent.iterdir() if it.suffix != ".json" and not it.name.startswith(("dep-", "output-", "invoked")))
            kinds[unit.parent.name, *names].append((time.stat().st_mtime, unit))
    # One folder for each version of a crate, with what makes the next build of it quick.
    halves = defaultdict(list)
    for folder in profile.glob("incremental/*-*/"):
        halves[folder.name.rsplit("-", 1)[0]].append((folder.stat().st_mtime, folder))
    yield [unit for units in [*kinds.values(), *halves.values()] for _, unit in sorted(units, reverse=True)[KEEP:]]
    yield [unit for names, units in kinds.items() if names[-1].startswith("test-") for _, unit in units]
    yield [folder for rows in halves.values() for _, folder in sorted(rows, reverse=True)[1:]]
    yield [profile / "incremental", profile / "build", profile / "deps", profile / ".fingerprint"]


def busy(target):
    """Whether something runs that was built here, or a cargo that goes through its tests."""
    for number in filter(str.isdigit, os.listdir("/proc")):
        try:
            program = Path(os.readlink(f"/proc/{number}/exe"))
            if program.is_relative_to(target) or program.name == "cargo" and Path(os.readlink(f"/proc/{number}/cwd")).is_relative_to(target.parent):
                return True
        except OSError:  # It ended, or it is not ours.
            pass
    return False


def tidy(target, look=False):
    """How many bytes went."""
    target = target.resolve()
    whole = left = size(target)
    if whole > ENOUGH and not look and busy(target):
        return 0
    for lock in sorted(target.glob("**/.cargo-lock")) if whole > ENOUGH else ():
        with lock.open("a") as file:
            try:
                fcntl.flock(file, fcntl.LOCK_EX | fcntl.LOCK_NB)
            except BlockingIOError:
                continue
            gone = set()
            for folders in steps(lock.parent):
                for folder in folders:
                    if left > ENOUGH and folder.is_dir() and folder not in gone:
                        left -= size(folder) - sum(size(it) for it in gone if it.is_relative_to(folder))
                        gone.add(folder)
                        if not look:
                            shutil.rmtree(folder, ignore_errors=True)
    if left < whole:
        print(f"{'Would throw' if look else 'Threw'} {(whole - left) / 1e9:.1f} of {whole / 1e9:.1f} GB of old build files away", file=sys.stderr)
    return whole - left


if __name__ == "__main__":
    tidy(Path(sys.argv[1]), "--look" in sys.argv)
