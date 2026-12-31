"""Check architecture, docs, Python tools and Rust formatting in parallel.
Optionally run Clippy or compare the handling scenes against benchmarks/handling.json.

    python3 tools/check.py
    python3 tools/check.py --clippy
    python3 tools/check.py --handling
"""

import argparse
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
import subprocess
import sys

ROOT = Path(__file__).resolve().parents[1]


def run(cmd, cwd=ROOT, label=None):
    print(f"==> {label or ' '.join(cmd)}", flush=True)
    return subprocess.run(cmd, cwd=cwd).returncode == 0


def capture(cmd):
    return subprocess.run(cmd, cwd=ROOT, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, errors="replace")


def fast_checks():
    unittest = [sys.executable, "-m", "unittest"]
    checks = {
        "architecture and doc checks": [*unittest, "discover", "-s", "tests", "-p", "test_*.py"],
        "tools tests": [*unittest, "discover", "-s", "tools", "-p", "test_*.py"],
        # Discovery skips the mocap directory. The solver has its own optional Torch suite.
        "mocap audio and video tests": [*unittest, "tools.mocap.test_sound", "tools.mocap.test_watch"],
    }
    if capture(["cargo", "fmt", "--version"]).returncode == 0:
        checks["cargo fmt --check"] = ["cargo", "fmt", "--check"]
    else:
        print("==> cargo fmt --check (skipped: cargo-fmt component not installed)", flush=True)

    # Independent processes can run together. Print each report intact in a stable order.
    ok = True
    with ThreadPoolExecutor(max_workers=len(checks)) as pool:
        for label, result in zip(checks, pool.map(capture, checks.values()), strict=True):
            print(f"==> {label}\n{result.stdout}", end="", flush=True)
            if result.returncode:
                ok = False
    return ok


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--clippy", action="store_true", help="also run cargo clippy --workspace --all-targets -- -D warnings")
    parser.add_argument("--handling", action="store_true", help="also run the handling gate of heaven-bench. It needs no graphics card")
    args = parser.parse_args(argv)

    ok = fast_checks()
    if args.clippy:
        ok = run(["cargo", "clippy", "--workspace", "--all-targets", "--", "-D", "warnings"], label="cargo clippy") and ok
    if args.handling:
        ok = run(["cargo", "run", "-q", "-p", "heaven-bench", "--", "gate"], label="handling gate") and ok
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
