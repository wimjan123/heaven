"""The motion of a whole recording of Regie, from the film of its camera and of any other camera that looked along.

    MOCAP_MODELS=<folder> tools/mocap/run.sh <python> tools/mocap/take.py <folder of the recording> [--also <film>[:<focal length>]] ...

Writes `solved.json` in Results, where Regie finds it and plays it on whoever performs. Only reads the recording. When each other film began
it hears from the sound, so clap once when all cameras run. `--at` says it for a film that has none.
"""
import argparse
import json
import os
from pathlib import Path
import subprocess
import sys

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import sound  # noqa: E402

# Below this another moment fits nearly as well.
SURE = 1.3
# Seconds of the film before and after the recording that it looks at as well.
AROUND = 0.5


def main():
    asks = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    asks.add_argument("take", type=Path)
    asks.add_argument("--also", action="append", default=[], help="another film of the same moment")
    asks.add_argument("--at", action="append", type=float, default=[], help="the second of the first film at which each of those begins")
    asks.add_argument("--out", type=Path, help="another folder than the one in Results, to try something without touching what is there")
    told = asks.parse_args()
    os.umask(0o077)
    folder = told.take.expanduser().resolve()
    about = json.loads((folder / "take.json").read_text())
    if not about.get("camera"):
        sys.exit("this recording has no film of a body")
    if folder.parents[1].name != "Regie":
        sys.exit("a recording is in <recordings>/Regie/<scene>/<date>, and what is made of it goes in <recordings>/Results")
    out = told.out.expanduser().resolve() if told.out else folder.parents[2] / "Results" / folder.name
    first = folder / about["camera"]["file"]
    zero = -about["camera"]["begins"]
    if told.at and len(told.at) != len(told.also):
        asks.error("give --at for every other film, or for none")
    others = [(spec, Path(spec.split(":")[0]).expanduser()) for spec in told.also]
    offsets = told.at
    if others and not offsets:
        heard = sound.listen(first)
        for _, path in others:
            offset, sure = sound.offset(heard, sound.listen(path))
            print(f"{path.name} begins {offset:.2f} s into {first.name}, {sure:.1f} times as sure as any other moment", flush=True)
            if sure < SURE:
                sys.exit("that is not sure enough. Look for a moment that both films show, and say it with --at")
            offsets.append(offset)
    begin, end = max(zero - AROUND, 0.0), zero + about["seconds"] + AROUND
    specs = [f"{first}::{begin:.3f}:{end:.3f}"]
    for (spec, path), offset in zip(others, offsets):
        focal = spec.split(":")[1] if ":" in spec else ""
        if not focal:
            print(f"{path.name}: no focal length, so solve.py estimates it, which costs about 2 cm. See docs/mocap.md", flush=True)
        specs.append(f"{path}:{focal}:{max(begin - offset, 0.0):.3f}:{max(end - offset, 0.0):.3f}")
    python = [sys.executable]
    subprocess.run([*python, str(HERE / "watch.py"), str(out), *specs], check=True)
    seen = [str(out / f"{path.stem}.npz") for path in [first, *[path for _, path in others]]]
    laid = [f"--offset={offset}" for offset in offsets]
    solved = out / "solved.json"
    subprocess.run([*python, str(HERE / "solve.py"), *seen, *laid, f"--zero={zero}", "--range", "0", str(about["seconds"]), "--out", str(solved)], check=True)
    print(f"{solved} is there" + ("" if told.out else ". Regie plays it with Bekijk"))


if __name__ == "__main__":
    main()
