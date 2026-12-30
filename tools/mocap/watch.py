"""Where 70 points of a body are in every picture of a film, by a model that looks at one picture at a time. Only for the graphics card.

    python tools/mocap/watch.py <folder for what comes out> <film>[:<focal length in pixels>[:<first second>:<last second>]] ...

Writes <name of the film>.npz for solve.py. It keeps a part for every 200 pictures, so it goes on where it was when it is started again.

Below MOCAP_MODELS it expects `yolox_m.onnx` (YOLOX, Apache-2.0), which finds the person, and `cache` and `weights` with SAM 3D Body for
fastforks-core 0.5.1. Whoever downloads those accepts the SAM License of Meta first. It never downloads anything itself: these films show a
real person, so run it without a network, as run.sh does.
"""
from concurrent.futures import ThreadPoolExecutor
import json
import os
from pathlib import Path
import queue
import subprocess
import sys
import threading
import time

import numpy as np

PART = 200
TOGETHER = 8
# A box is calmed over this many pictures, so many on each side, and gets a little wider.
SMOOTH, REACH, WIDER = 3.0, 10, 1.15
# It looks for a box in one of so many pictures, which takes longer than all the rest of them together.
EVERY = 2
# A hand of fewer pixels than this is a guess.
SMALL = 24
LEFT_HAND, RIGHT_HAND, HIPS = slice(42, 63), slice(21, 42), slice(9, 11)
# What is kept of each picture, and its shape.
KEEPS = {"image": (70, 2), "shape": (70, 3), "stands": (3,), "sure": (70,), "hands": (2,), "used": (2,)}


def probe(spec):
    """The film, its focal length when somebody knows it, when each picture is, how large it is, and from which picture to which."""
    path, focal, first, last = (spec.split(":") + [""] * 3)[:4]
    path = Path(path).expanduser()
    asked = ["-select_streams", "v:0", "-show_entries", "stream=width,height:packet=pts_time", "-of", "json", str(path)]
    said = json.loads(subprocess.run(["ffprobe", "-v", "error", *asked], capture_output=True, check=True).stdout)
    at = np.array(sorted(float(it["pts_time"]) for it in said["packets"]))
    size = said["streams"][0]["width"], said["streams"][0]["height"]
    begin = int(np.searchsorted(at, float(first) - 1e-6)) if first else 0
    end = int(np.searchsorted(at, float(last) + 1e-6)) if last else len(at)
    return path, float(focal) if focal else None, at, size, begin, end


def pictures(path, size, first):
    wide, high = size
    much = wide * high * 3
    asked = ["-map", "0:v:0", "-vf", f"select=gte(n\\,{first})", "-fps_mode", "passthrough", "-enc_time_base", "demux", "-f", "rawvideo", "-pix_fmt", "rgb24", "-"]
    reads = subprocess.Popen(["ffmpeg", "-v", "error", "-nostdin", "-threads", "4", "-i", str(path), *asked], stdout=subprocess.PIPE, bufsize=much)
    try:
        while len(got := reads.stdout.read(much)) == much:
            yield np.frombuffer(got, np.uint8).reshape(high, wide, 3)
    finally:
        reads.kill()
        reads.wait()


def save(to, **what):
    """Whole or not at all."""
    half = to.with_name("." + to.name)
    np.savez_compressed(half, **what)
    os.replace(half, to)


def spare():
    free = next(int(line.split()[1]) for line in open("/proc/meminfo") if line.startswith("MemAvailable")) / 1e6
    if free < 1.5:
        print(f"Stopped: only {free:.2f} GB of memory is left. What is done is kept, so start it again later", flush=True)
        os._exit(3)


def parts(folder, kind, begin, end):
    """Every part that has something between those pictures: from, to and its file."""
    firsts = range(begin - begin % PART, end, PART)
    return [(max(it, begin), min(it + PART, end), folder / f"{kind}-{max(it, begin):05d}-{min(it + PART, end):05d}.npz") for it in firsts]


class Finder:
    """Where people are, as left, top, right, bottom and how sure. On the processor."""

    def __init__(self, path):
        import onnxruntime

        options = onnxruntime.SessionOptions()
        options.intra_op_num_threads = 6
        self.runs = onnxruntime.InferenceSession(str(path), options, providers=["CPUExecutionProvider"])
        asks = self.runs.get_inputs()[0]
        self.name, self.size = asks.name, asks.shape[2]
        cells = {step: np.stack(np.meshgrid(*[np.arange(self.size // step)] * 2), 2).reshape(-1, 2) for step in (8, 16, 32)}
        self.cells = np.concatenate(list(cells.values()))
        self.steps = np.concatenate([np.full((len(it), 1), step) for step, it in cells.items()])

    def largest(self, picture, sure=0.3):
        """The largest one. Somebody who performs stands in front of whoever else is there."""
        import cv2

        high, wide = picture.shape[:2]
        scale = min(self.size / high, self.size / wide)
        small = cv2.resize(picture[:, :, ::-1], None, fx=scale, fy=scale)
        whole = np.full((self.size, self.size, 3), 114, np.uint8)
        whole[:small.shape[0], :small.shape[1]] = small
        out = self.runs.run(None, {self.name: whole.transpose(2, 0, 1)[None].astype(np.float32)})[0][0]
        middle, half = (out[:, :2] + self.cells) * self.steps, np.exp(out[:, 2:4]) * self.steps / 2
        score = out[:, 4] * out[:, 5]
        found = np.concatenate([middle - half, middle + half], 1)[score > sure] / scale
        score = score[score > sure]
        if not len(found):
            return [np.nan] * 4 + [0]
        best = self.surest_of_the_largest(found, score)
        return [*found[best], score[best]]

    @staticmethod
    def surest_of_the_largest(found, score):
        """Many boxes are around the same person, so the surest one that is about as large as the largest."""
        area = np.prod(found[:, 2:] - found[:, :2], 1)
        sure = score >= 0.5 * score.max()
        large = sure & (area >= 0.6 * area[sure].max())
        return int(np.argmax(np.where(large, score, -1)))


def smooth(found, at):
    """The box at one picture, over those near it, by how sure each is. None where nobody was."""
    near = np.arange(max(0, at - REACH), min(len(found), at + REACH + 1))
    share = found[near, 4] * np.exp(-((near - at) / SMOOTH) ** 2 / 2)
    if share.sum() < 1e-3:
        return None
    box = (np.nan_to_num(found[near, :4]) * share[:, None]).sum(0) / share.sum()
    middle, half = (box[:2] + box[2:]) / 2, (box[2:] - box[:2]) / 2 * WIDER
    return np.concatenate([middle - half, middle + half]).astype(np.float32)


def ahead(makes, room=3):
    """Reads what comes next while the card works."""
    waits = queue.Queue(room)

    def go():
        try:
            for it in makes:
                waits.put(it)
            waits.put(None)
        except BaseException as why:  # noqa: BLE001, it is raised again on the other side
            waits.put(why)

    threading.Thread(target=go, daemon=True).start()
    while (it := waits.get()) is not None:
        if isinstance(it, BaseException):
            raise it
        yield it


def between(found):
    """Pictures that nobody looked at get what is halfway those beside them. `found` begins with one that somebody did look at."""
    out = list(found)
    for at, box in enumerate(found):
        if box is None:
            before = max(it for it in range(at) if found[it] is not None)
            after = next((it for it in range(at + 1, len(found)) if found[it] is not None), before)
            pair = np.array([found[before], found[after]], float)
            # Next to one with nobody in it, the other one says it.
            seen = pair[pair[:, 4] > 0]
            out[at] = (seen if len(seen) else pair[:1]).mean(0).tolist()
    return out


def find(finder, folder, path, size, begin, end):
    """A box for each picture of a film."""
    every = parts(folder, "boxes", begin, end)
    for first, last, to in every:
        if to.exists():
            continue
        spare()
        reads = pictures(path, size, first)
        found = between([finder.largest(picture) if at % EVERY == 0 else None for at, picture in zip(range(last - first), reads)])
        reads.close()
        if len(found) != last - first:
            raise RuntimeError(f"{path.name}: {last - first} pictures were expected from {first} on, and {len(found)} came")
        save(to, boxes=np.array(found, np.float32))
    return np.concatenate([np.load(to)["boxes"] for *_, to in every])


def stacks(path, size, first, last):
    rows = []
    for at, picture in zip(range(first, last), pictures(path, size, first)):
        rows.append(picture)
        if len(rows) == TOGETHER or at == last - 1:
            yield at - len(rows) + 1, np.stack(rows)
            rows = []


def kept(said, sure):
    """What solve.py needs of what the model says about one picture."""
    said = said.numpy()
    points, boxes = said["keypoints_3d"][0], said["hand_boxes"][0]
    middle, wide = points[HIPS].mean(0), boxes[:, 2] - boxes[:, 0]
    # The model is always sure of itself, so it goes by the box, and by whether it looked at a hand on its own.
    certain = np.full(70, sure)
    for side, hand in enumerate((LEFT_HAND, RIGHT_HAND)):
        if not said["hands_used"][0, side] or wide[side] < SMALL:
            certain[hand] *= 0.3
    return {
        "image": said["keypoints"][0],
        "shape": points - middle,
        "stands": middle + said["translation"][0],
        "sure": certain,
        "hands": wide,
        "used": said["hands_used"][0],
    }


def parted(out, path):
    """Where the parts of this film are. Another film with the same name has another size."""
    folder = out / "parts" / f"{path.stem}-{path.stat().st_size}"
    folder.mkdir(parents=True, exist_ok=True)
    return folder


def watch(model, out, told, found):
    path, known, at, size, begin, end = told
    folder, found = parted(out, path), found.result()
    focal = known or float(np.hypot(*size))
    lens = np.array([[focal, 0, size[0] / 2], [0, focal, size[1] / 2], [0, 0, 1]], np.float32)
    every = parts(folder, f"points-{focal:.0f}", begin, end)
    print(f"{path.name}: pictures {begin} to {end} of {len(at)}, focal {focal:.0f} ({'told' if known else 'a guess'})", flush=True)
    for first, last, to in every:
        if to.exists():
            continue
        began, count = time.time(), last - first
        rows = {name: np.full((count, *shape), 0.0 if name in ("sure", "hands", "used") else np.nan, np.float32) for name, shape in KEEPS.items()}
        got = 0
        for start, stack in ahead(stacks(path, size, first, last)):
            spare()
            got += len(stack)
            boxes = [smooth(found, start + it - begin) for it in range(len(stack))]
            there = [it for it, box in enumerate(boxes) if box is not None]
            if not there:
                continue
            said = model(stack[there], boxes=[boxes[it][None] for it in there], intrinsics=np.stack([lens] * len(there)))
            for it, one in zip(there, said):
                for name, value in kept(one, found[start + it - begin, 4]).items():
                    rows[name][start + it - first] = value
        if got != count:
            sys.exit(f"{path.name}: {count} pictures were expected from {first} on, and {got} came")
        save(to, **rows)
        print(f"  {last - begin} of {end - begin}, {count / (time.time() - began):.1f} a second", flush=True)
    done = [np.load(to) for *_, to in every]
    whole = {name: np.concatenate([it[name] for it in done]) for name in KEEPS}
    to = out / f"{path.stem}.npz"
    save(to, at=at[begin:end], focal=np.full(end - begin, focal, np.float32), size=np.array(size), known=np.array(bool(known)), **whole)
    print(f"{to.name}: {end - begin} pictures, nobody in {int(np.isnan(whole['stands'][:, 0]).sum())}", flush=True)
    return to


def models():
    if not (folder := os.environ.get("MOCAP_MODELS")):
        sys.exit("say in MOCAP_MODELS where the models are, see docs/mocap.md")
    folder = Path(folder).expanduser()
    os.environ.update(FASTFORKS_OFFLINE="1", FASTFORKS_CACHE=str(folder / "cache"), FASTFORKS_WEIGHTS_PATH=str(folder / "weights"))
    from fastforks import pose

    return pose.load("sam-3d-body-dinov3-h", mode="kernels"), Finder(folder / "yolox_m.onnx")


def main():
    if len(sys.argv) < 3:
        sys.exit(__doc__)
    os.umask(0o077)
    out = Path(sys.argv[1]).expanduser()
    out.mkdir(parents=True, exist_ok=True)
    films = [probe(spec) for spec in sys.argv[2:]]
    if len({told[0].stem for told in films}) < len(films):
        sys.exit("give every film a name of its own")
    model, finder = models()
    # The processor looks for the person in the next film while the card works on this one.
    with ThreadPoolExecutor(1) as looks:
        boxes = [looks.submit(find, finder, parted(out, path), path, size, begin, end) for path, _, _, size, begin, end in films]
        for told, found in zip(films, boxes):
            watch(model, out, told, found)


if __name__ == "__main__":
    main()
