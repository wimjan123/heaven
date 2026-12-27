"""Fast structural checks for Heaven Engine: architecture, docs, SDK setup tests, rustfmt, optional clippy, and the optional
handling gate, which works out every scene of heaven-bench and holds its numbers against benchmarks/handling.json.

    python3 tools/check.py
    python3 tools/check.py --clippy
    python3 tools/check.py --handling
"""

import argparse
from pathlib import Path
import subprocess
import sys

ROOT = Path(__file__).resolve().parents[1]


def run(cmd, cwd=ROOT, label=None):
    print(f"==> {label or ' '.join(cmd)}", flush=True)
    return subprocess.run(cmd, cwd=cwd).returncode == 0


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--clippy", action="store_true", help="also run cargo clippy --workspace --all-targets -- -D warnings")
    parser.add_argument("--handling", action="store_true", help="also run the handling gate of heaven-bench. It needs no graphics card")
    args = parser.parse_args(argv)

    ok = True
    ok = run([sys.executable, "-m", "unittest", "discover", "-s", "tests", "-p", "test_*.py"], label="architecture and doc checks") and ok
    ok = run([sys.executable, "-m", "unittest", "discover", "-s", "tools", "-p", "test_*.py"], label="tools tests") and ok
    if subprocess.run(["cargo", "fmt", "--version"], cwd=ROOT, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL).returncode == 0:
        ok = run(["cargo", "fmt", "--check"], label="cargo fmt --check") and ok
    else:
        print("==> cargo fmt --check (skipped: cargo-fmt component not installed)", flush=True)
    if args.clippy:
        ok = run(["cargo", "clippy", "--workspace", "--all-targets", "--", "-D", "warnings"], label="cargo clippy") and ok
    if args.handling:
        ok = run(["cargo", "run", "-q", "-p", "heaven-bench", "--", "gate"], label="handling gate") and ok
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
