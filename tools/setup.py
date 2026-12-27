"""Prepare the local Linux SDK for Heaven Engine: Slang shader compiler, optional NVIDIA DLSS, and optional extra tools.

    python3 tools/setup.py                   download Slang (and DLSS when an NVIDIA driver is present)
    python3 tools/setup.py --check           verify the SDK and build prerequisites offline without downloading
    python3 tools/setup.py --no-dlss         Slang only
    python3 tools/setup.py --windows         also download Windows DLSS libraries and cargo-xwin
    python3 tools/setup.py --extras          also download sccache, cargo-nextest, and Arch Vulkan validation layers

SDK path precedence matches crates/heaven-asset/src/home.rs and crates/heaven-gpu/build.rs:
    --sdk-dir -> HEAVEN_SDK -> $HEAVEN_HOME/sdk -> ${XDG_CACHE_HOME:-~/.cache}/heaven-engine/sdk
"""

import argparse
import hashlib
import io
import os
from pathlib import Path
import platform
import shutil
import subprocess
import sys
import tarfile
import tempfile
import time
import urllib.request

SLANG = "2026.24.2"
DLSS = "310.9.16"
# Drivers older than 590 (such as 580.82 on cloud GPUs) reject 2026-signed NGX models.
OLDER = "310.4.0"
HEADERS = ("", "_defs", "_defs_dlssd", "_defs_vk", "_helpers", "_helpers_dlssd", "_helpers_dlssd_vk", "_helpers_vk", "_params", "_params_dlssd", "_vk")

XWIN = "0.25.0"
SCCACHE = "0.23.0"
NEXTEST = "0.9.152"

SUMS = {
    "slang": "3f44ec49175057f46ec4391d632c0ee32088e44c84b621694f744684cf39bafc",
    "sccache": "14a7dbbc66390341a5107c442d01e2c79b384d9730eaa5e480c7fbb75133fecb",
    "nextest": "521c5f790ed07ee69d0a88403d9d86a8c8ab27977f12fc73f22aa4e7e14a0f71",
    "xwin": "0f09f9df77889309550cf868f38172b3adc103f6509078c1130c145fc3016a85",
    "lib/libnvidia-ngx-dlssd.so.310.9.16": "a5d59de18841f15779039dda567a15dd723ba737915f489271fdb5f109fbfb96",
    "lib/libnvidia-ngx-dlssd.so.310.4.0": "950eb2fe1421595f778e80cc068e5f55f0d0dd253debbcbcfe12a3197789bb98",
    "lib/libnvsdk_ngx.a": "d3c50bb0d9624fc35e502a8e929b8fc1e2b505017ebdb84c0d5b627e11a235df",
    "include/nvsdk_ngx_defs_dlssd.h": "2e97fe1595b1334f71b51724f2cb67496e8c296a7a2eec5606da53055882e716",
    "include/nvsdk_ngx_defs.h": "ea23f33497cd274860d1c25a97644fce807dcb0037c594547203343103fad03e",
    "include/nvsdk_ngx_defs_vk.h": "0a24d0861ace7d6b9362a67b7f08bea1b33ea123c5ce730b19133de8a891d031",
    "include/nvsdk_ngx.h": "dc38e7467cf415379c9d12ae1b6e4a494c453ed92720fb53e92aecb523e7b848",
    "include/nvsdk_ngx_helpers_dlssd.h": "a25fdda925b479dfe869593aeba311ef08793da54e0391f2fe2fe756cbef5532",
    "include/nvsdk_ngx_helpers_dlssd_vk.h": "11df8fbda532a97fe867c8ef2b40058b49b7898183710f3468e55b1eedb8f40b",
    "include/nvsdk_ngx_helpers.h": "5bcbadfe7478b802cf6d3aca4dc5ddd7d0889b99726e69c63f9e9bd555f44471",
    "include/nvsdk_ngx_helpers_vk.h": "c192bff72138f12f770db48e12c1d8f712dfc81ea0e8e055ebb27d8dd1b31623",
    "include/nvsdk_ngx_params_dlssd.h": "d41e3ba8f1d72583b55273092c99bf426dc4a0d46de827229e25d5b1325a370e",
    "include/nvsdk_ngx_params.h": "943bc8cc5cdae03b6303016fbad3183636f2335ae27a2d18776798c3b4efabbc",
    "include/nvsdk_ngx_vk.h": "2d364ce7132881eb669e9498fd570d74cba563b1fbebc82c235f8e1ad2dd8b6d",
    "LICENSE.txt": "d4216e39ebef5f9b50a6712ebb37beeb5379862a67733a9999c651f21592aaf0",
    "lib/nvsdk_ngx_s.lib": "7b9a5239c1145af5f645ab472aa066f9ea79db36ac819562312aae69d65f3765",
    "lib/nvngx_dlssd.dll": "b49435ae346f227feafe7bbe937d88277ea0ee7323975ec06488f377fdb46cee",
}


def fetch(url):
    print("  ", url)
    for wait in (2, 8, 30, None):
        try:
            with urllib.request.urlopen(url, timeout=120) as answer:
                return answer.read()
        except OSError as wrong:
            if wait is None or getattr(wrong, "code", 500) < 500:
                raise
            time.sleep(wait)


def verify(data, name):
    if hashlib.sha256(data).hexdigest() != SUMS[name]:
        sys.exit(f"Unexpected checksum for {name}. Nothing was replaced.")


def sdk_dir(explicit=None):
    if explicit is not None:
        path = Path(explicit)
    elif os.environ.get("HEAVEN_SDK"):
        path = Path(os.environ["HEAVEN_SDK"])
    elif os.environ.get("HEAVEN_HOME"):
        path = Path(os.environ["HEAVEN_HOME"]) / "sdk"
    else:
        base = Path(os.environ["XDG_CACHE_HOME"]) if os.environ.get("XDG_CACHE_HOME") else Path.home() / ".cache"
        path = base / "heaven-engine/sdk"
    if not path.is_absolute():
        sys.exit("Use absolute paths for --sdk-dir, HEAVEN_SDK, HEAVEN_HOME, and XDG_CACHE_HOME so Cargo and runtime see the same SDK.")
    return path


def verify_slang(folder):
    for name in ("bin/slangc", "include/slang.h", "include/slang-com-ptr.h", "include/slang-com-helper.h", "lib/libslang-compiler.so"):
        if not (folder / name).is_file():
            sys.exit(f"Missing {folder / name}. Run tools/setup.py with a clean SDK directory to rebuild an incomplete Slang SDK.")
    version = subprocess.check_output([folder / "bin/slangc", "-version"], stderr=subprocess.STDOUT, text=True)
    if version.strip() != SLANG:
        sys.exit(f"Expected Slang {SLANG} in {folder}, got {version.strip()}")


def slang(sdk, check):
    folder = sdk / f"slang-{SLANG}"
    if folder.exists():
        verify_slang(folder)
        return
    if check:
        sys.exit(f"Missing Slang SDK in {folder}. Run python3 tools/setup.py")
    data = fetch(f"https://github.com/shader-slang/slang/releases/download/v{SLANG}/slang-{SLANG}-linux-x86_64.tar.gz")
    verify(data, "slang")
    sdk.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=sdk, prefix=".slang-") as work:
        staging = Path(work) / "sdk"
        with tarfile.open(fileobj=io.BytesIO(data)) as archive:
            archive.extractall(staging, filter="data")
        verify_slang(staging)
        staging.rename(folder)


def driver():
    """Return the major NVIDIA driver version, or 0 when unavailable."""
    if not shutil.which("nvidia-smi"):
        return 0
    said = subprocess.run(["nvidia-smi", "--query-gpu=driver_version", "--format=csv,noheader"], capture_output=True, text=True).stdout
    return int(said.split(".")[0]) if said[:1].isdigit() else 0


def dlss(sdk, check, driver_major, windows=False):
    network = OLDER if driver_major in range(1, 590) else DLSS
    runtime = f"libnvidia-ngx-dlssd.so.{network}"
    folder = sdk / "dlss"
    for other in (folder / "lib").glob("libnvidia-ngx-dlssd.so.*"):
        if other.name != runtime:
            sys.exit(f"Unexpected DLSS runtime {other}. Choose a clean SDK directory for driver {driver_major}.")
    wanted = {f"include/nvsdk_ngx{name}.h": f"include/nvsdk_ngx{name}.h" for name in HEADERS}
    wanted |= {
        "LICENSE.txt": "LICENSE.txt",
        "lib/Linux_x86_64/libnvsdk_ngx.a": "lib/libnvsdk_ngx.a",
        f"lib/Linux_x86_64/rel/{runtime}": f"lib/{runtime}",
    }
    if windows:
        wanted |= {
            "lib/Windows_x86_64/x64/nvsdk_ngx_s.lib": "lib/nvsdk_ngx_s.lib",
            "lib/Windows_x86_64/rel/nvngx_dlssd.dll": "lib/nvngx_dlssd.dll",
        }
    for source, target in wanted.items():
        path = folder / target
        if path.is_file():
            verify(path.read_bytes(), target)
            continue
        if check:
            sys.exit(f"Missing {path}. Run python3 tools/setup.py --dlss" + (" --windows" if windows else ""))
        version = network if target.endswith(runtime) else DLSS
        resource = f"NVIDIA/DLSS/v{version}/{source}"
        data = fetch(f"https://raw.githubusercontent.com/{resource}")
        if data.startswith(b"version https://git-lfs"):
            data = fetch(f"https://media.githubusercontent.com/media/{resource}")
        verify(data, target)
        path.parent.mkdir(parents=True, exist_ok=True)
        with tempfile.TemporaryDirectory(dir=path.parent, prefix=".dlss-") as work:
            staging = Path(work) / path.name
            staging.write_bytes(data)
            staging.rename(path)


def sccache(sdk, check):
    folder = sdk / f"sccache-{SCCACHE}"
    if (folder / "sccache").is_file():
        return
    if check:
        sys.exit(f"Missing sccache in {folder}. Run python3 tools/setup.py --extras")
    name = f"sccache-v{SCCACHE}-x86_64-unknown-linux-musl"
    data = fetch(f"https://github.com/mozilla/sccache/releases/download/v{SCCACHE}/{name}.tar.gz")
    verify(data, "sccache")
    sdk.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=sdk, prefix=".sccache-") as work:
        with tarfile.open(fileobj=io.BytesIO(data)) as archive:
            archive.extract(f"{name}/sccache", work, filter="data")
        (Path(work) / name).rename(folder)


def nextest(sdk, check):
    folder = sdk / f"nextest-{NEXTEST}"
    if (folder / "cargo-nextest").is_file():
        return
    if check:
        sys.exit(f"Missing cargo-nextest in {folder}. Run python3 tools/setup.py --extras")
    data = fetch(f"https://github.com/nextest-rs/nextest/releases/download/cargo-nextest-{NEXTEST}/cargo-nextest-{NEXTEST}-x86_64-unknown-linux-musl.tar.gz")
    verify(data, "nextest")
    sdk.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=sdk, prefix=".nextest-") as work:
        staging = Path(work) / "out"
        staging.mkdir()
        with tarfile.open(fileobj=io.BytesIO(data)) as archive:
            archive.extract("cargo-nextest", staging, filter="data")
        staging.rename(folder)


def xwin(sdk, check):
    folder = sdk / f"cargo-xwin-{XWIN}"
    if (folder / "cargo-xwin").is_file():
        return
    if check:
        sys.exit(f"Missing cargo-xwin in {folder}. Run python3 tools/setup.py --windows")
    data = fetch(f"https://github.com/rust-cross/cargo-xwin/releases/download/v{XWIN}/cargo-xwin-v{XWIN}.x86_64-unknown-linux-musl.tar.gz")
    verify(data, "xwin")
    sdk.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=sdk, prefix=".xwin-") as work:
        staging = Path(work) / "out"
        staging.mkdir()
        with tarfile.open(fileobj=io.BytesIO(data)) as archive:
            archive.extract("cargo-xwin", staging, filter="data")
        staging.rename(folder)


def validation(sdk, check):
    """Unpack Arch's vulkan-validation-layers for HEAVEN_CHECK=1 when pacman is available."""
    folder = sdk / "validation"
    if folder.exists() or not shutil.which("pacman"):
        return
    if check:
        return
    url = subprocess.run(["pacman", "-Sp", "vulkan-validation-layers"], capture_output=True, text=True).stdout.split()
    if not url or not url[-1].startswith("http"):
        return
    sdk.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=sdk, prefix=".validation-") as work:
        staging = Path(work) / "out"
        staging.mkdir()
        subprocess.run(["tar", "--zstd", "-x", "-C", str(staging)], input=fetch(url[-1]), check=True)
        staging.rename(folder)


def programs(with_dlss, windows=False):
    if sys.platform != "linux" or platform.machine() != "x86_64":
        sys.exit("The bundled SDK setup supports Linux x86_64.")
    required = ["cargo", "rustc", "cc", "c++"]
    if windows:
        required.extend(["cmake", "ninja"])
    missing = [name for name in required if not shutil.which(name)]
    if missing:
        sys.exit("Missing build tools: " + ", ".join(missing))
    if with_dlss and subprocess.run(["c++", "-x", "c++", "-fsyntax-only", "-"], input=b"#include <vulkan/vulkan.h>\n", capture_output=True).returncode:
        sys.exit("The DLSS bridge requires Vulkan headers (vulkan/vulkan.h). Use --no-dlss for a Slang-only SDK.")


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--check", action="store_true", help="verify the SDK and build prerequisites offline without downloading")
    parser.add_argument("--dlss", action=argparse.BooleanOptionalAction, help="include the DLSS SDK (default when an NVIDIA driver is detected)")
    parser.add_argument("--windows", action="store_true", help="include Windows DLSS libraries and cargo-xwin")
    parser.add_argument("--extras", action="store_true", help="include sccache, cargo-nextest, and Arch Vulkan validation layers")
    parser.add_argument("--sdk-dir", type=Path, help="explicit absolute SDK directory (overrides HEAVEN_SDK and HEAVEN_HOME)")
    args = parser.parse_args(argv)
    sdk = sdk_dir(args.sdk_dir)
    major = driver()
    with_dlss = args.dlss if args.dlss is not None else major > 0
    programs(with_dlss, windows=args.windows)
    slang(sdk, args.check)
    if with_dlss:
        dlss(sdk, args.check, major, windows=args.windows)
    if args.windows:
        xwin(sdk, args.check)
    if args.extras:
        sccache(sdk, args.check)
        nextest(sdk, args.check)
        validation(sdk, args.check)
    parts = ["Slang"]
    if with_dlss:
        parts.append("DLSS")
    if args.windows:
        parts.append("Windows cross tools")
    if args.extras:
        parts.append("extras")
    print("Verified", ", ".join(parts), "in", sdk)


if __name__ == "__main__":
    main()
