"""Generate assets/agx.heav from Blender's AgX (Medium High Contrast) view transform.

    blender -b --factory-startup -P tools/agx.py

Each LUT cell holds the display-encoded RGB colour for a linear light input.
Red varies fastest, spanning -10 to +7 stops around 0.18 middle grey, with cell 0 at black.
"""

import json
from pathlib import Path
import struct

import bpy
import numpy as np
import OpenImageIO as oiio

LOOK = "AgX - Medium High Contrast"
SIDE, LOW, HIGH = 48, -10.0, 7.0


def agx(rgb):
    """Evaluate linear sRGB colours through Blender's AgX view transform."""
    side = int(np.ceil(np.sqrt(len(rgb))))
    pixels = np.zeros((side * side, 4), np.float32)
    pixels[:, 3] = 1
    pixels[: len(rgb), :3] = rgb
    image = bpy.data.images.new("Light", side, side, float_buffer=True)
    image.pixels.foreach_set(pixels.ravel())
    scene = bpy.context.scene
    scene.view_settings.view_transform, scene.view_settings.look, scene.view_settings.exposure = "AgX", LOOK, 0
    scene.render.image_settings.file_format = "PNG"
    scene.render.image_settings.color_mode, scene.render.image_settings.color_depth = "RGB", "16"
    path = bpy.app.tempdir + "light.png"
    image.save_render(path, scene=scene)
    read = oiio.ImageBuf(path).get_pixels(oiio.FLOAT)[::-1, :, :3].reshape(-1, 3)[: len(rgb)]
    bpy.data.images.remove(image)
    return read


if __name__ == "__main__":
    steps = 0.18 * 2.0 ** np.linspace(LOW, HIGH, SIDE)
    steps[0] = 0
    blue, green, red = np.meshgrid(steps, steps, steps, indexing="ij")
    samples = np.stack([red, green, blue], -1).reshape(-1, 3).astype(np.float32)
    shown = agx(samples)
    texels = np.concatenate([np.clip(shown, 0, 1), np.ones((len(shown), 1))], 1)
    data = np.round(texels * 65535).astype("<u2").tobytes()
    header = json.dumps({"kind": "look", "side": SIDE, "low": LOW, "high": HIGH, "blobs": {"texels": {"at": 0, "count": SIDE**3, "type": "u16x4"}}}).encode()
    out = Path(__file__).resolve().parents[1] / "assets/agx.heav"
    out.write_bytes(b"HEAV" + struct.pack("<IQ", 1, len(header)) + header + bytes(-(16 + len(header)) % 64) + data)
    print(out, len(data), "grey becomes", shown[np.argmin(np.linalg.norm(samples - 0.18, axis=1))])
