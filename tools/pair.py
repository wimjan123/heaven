"""Put two folders of pictures next to each other, with eight times their difference, and say how large it is.

    python3 tools/pair.py <folder> <folder> <folder for the pairs>
"""

from pathlib import Path
import sys

import numpy as np
from PIL import Image

one, two, out = map(Path, sys.argv[1:4])
out.mkdir(parents=True, exist_ok=True)
for path in sorted(one.glob("*.png")):
    if not (two / path.name).exists():
        continue
    a, b = (np.asarray(Image.open(p).convert("RGB")).astype(np.int16) for p in (path, two / path.name))
    far = np.abs(a - b).max(2)
    print(f"{path.stem}: brightness {a.mean():.2f} and {b.mean():.2f}, {far.mean():.2f} of 255 apart on average, {100 * (far > 8).mean():.2f}% of the pixels more than 8 and {100 * (far > 24).mean():.3f}% more than 24")
    shown = np.repeat(np.clip(far * 8, 0, 255)[..., None], 3, 2)
    Image.fromarray(np.concatenate([a, b, shown], 1).astype(np.uint8)).resize((a.shape[1], a.shape[0] // 3)).save(out / path.name)
