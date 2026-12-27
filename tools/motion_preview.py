#!/usr/bin/env python3
"""Render 3-angle diagnostic contact sheets (PNG/SVG) and videos (MP4) from Heaven Engine motion traces.

Expected input: JSON exported by `cargo run -p heaven-clip --example inspect_take`.

Examples:
    python3 tools/motion_preview.py trace.json --sheet contact_sheet.png
    python3 tools/motion_preview.py trace.json --sheet sheet.png --video preview.mp4
    python3 tools/motion_preview.py --compare raw.json tracked.json --sheet compare.png
"""

from __future__ import annotations

import argparse
from dataclasses import dataclass
import json
import math
from pathlib import Path
import shutil
import subprocess
import sys
from typing import Any
from xml.sax.saxutils import escape as xml_escape

try:
    from PIL import Image, ImageDraw, ImageFont

    HAS_PIL = True
except ImportError:
    HAS_PIL = False


# ---------------------------------------------------------------------------
# Color palette (high-contrast dark diagnostic studio theme)
# ---------------------------------------------------------------------------

BG_CANVAS = (17, 20, 26)
BG_HEADER = (23, 28, 37)
BG_CARD = (24, 29, 38)
BG_VIEW = (19, 23, 31)
BORDER_CARD = (45, 54, 70)
BORDER_VIEW = (36, 44, 58)

GRID_MINOR = (34, 41, 54)
GRID_MAJOR = (52, 63, 82)
GROUND_LINE = (84, 102, 128)

TEXT_PRIMARY = (238, 242, 248)
TEXT_MUTED = (148, 163, 184)
TEXT_DIM = (100, 116, 139)

COL_CENTER = (226, 232, 240)
COL_HEAD = (255, 213, 79)
COL_LEFT = (56, 189, 248)
COL_LEFT_DIM = (38, 118, 158)
COL_RIGHT = (251, 146, 60)
COL_RIGHT_DIM = (160, 94, 44)

COL_CONTACT_ON = (34, 197, 94)
COL_CONTACT_RING = (134, 239, 172)
COL_PENETRATE = (239, 68, 68)
COL_COM = (234, 179, 8)
COL_COM_TRAIL_ALL = (92, 78, 30)
COL_ZMP = (232, 121, 249)

COL_AXIS_X = (239, 83, 80)
COL_AXIS_Y = (102, 187, 106)
COL_AXIS_Z = (66, 165, 245)

STATUS_OK = (34, 197, 94)
STATUS_WARN = (245, 158, 11)
STATUS_BAD = (239, 68, 68)
STATUS_INFO = (56, 189, 248)

BADGE_A = (56, 189, 248)
BADGE_B = (168, 85, 247)


# ---------------------------------------------------------------------------
# Trace loading & geometry helpers
# ---------------------------------------------------------------------------


def load_trace(path: str | Path) -> dict[str, Any]:
    data = json.loads(Path(path).read_text(encoding="utf-8"))
    if not isinstance(data, dict) or "frames" not in data or "skeleton" not in data:
        raise ValueError(f"{path} is not a valid motion trace JSON (missing 'frames' or 'skeleton')")
    if not data["frames"]:
        raise ValueError(f"{path} contains zero frames")
    return data


def bone_side(name: str) -> str:
    low = name.lower()
    if low.endswith("_l") or low.endswith(".l") or low.startswith("left"):
        return "l"
    if low.endswith("_r") or low.endswith(".r") or low.startswith("right"):
        return "r"
    return "c"


def is_fine_finger(name: str) -> bool:
    low = name.lower()
    return any(low.startswith(f) for f in ("thumb_", "index_", "middle_", "ring_", "pinky_")) and ("_02_" in low or "_03_" in low)


def is_finger(name: str) -> bool:
    low = name.lower()
    return any(low.startswith(f) for f in ("thumb_", "index_", "middle_", "ring_", "pinky_"))


def build_edges(skeleton: dict[str, Any]) -> list[tuple[int, int, str, bool]]:
    """Return list of (parent_idx, child_idx, side, is_finger_bone) excluding root->pelvis tether."""
    names: list[str] = skeleton["names"]
    parents: list[int | None] = skeleton["parents"]
    edges: list[tuple[int, int, str, bool]] = []
    for idx, parent in enumerate(parents):
        if parent is None:
            continue
        pname = names[parent].lower()
        cname = names[idx].lower()
        if pname == "root" or is_fine_finger(cname):
            continue
        side = bone_side(cname)
        edges.append((parent, idx, side, is_finger(cname)))
    return edges


def compute_z_bounds(traces: list[dict[str, Any]]) -> tuple[float, float]:
    """Compute consistent vertical bounds across one or more traces."""
    ground_z = min(float(t.get("ground_z", 0.0)) for t in traces)
    z_min = ground_z - 0.12
    z_max = ground_z + 1.85
    for trace in traces:
        for frame in trace["frames"]:
            for pt in frame["bones"]:
                z = float(pt[2])
                if z < z_min:
                    z_min = z - 0.08
                if z > z_max:
                    z_max = z + 0.14
    return (z_min, max(z_max, z_min + 1.2))


def sample_indices(frame_count: int, count: int) -> list[int]:
    """Return `count` evenly spaced frame indices covering [0, frame_count - 1]."""
    if frame_count <= 0:
        return []
    count = max(1, min(count, frame_count))
    if count == 1:
        return [0]
    return [round(i * (frame_count - 1) / (count - 1)) for i in range(count)]


def frame_index_at_time(trace: dict[str, Any], time_s: float) -> int:
    frames = trace["frames"]
    if len(frames) <= 1:
        return 0
    fps = float(trace.get("fps", 30.0))
    idx = round(time_s * fps)
    return max(0, min(len(frames) - 1, idx))


def frame_zmp(trace: dict[str, Any], frame_idx: int) -> tuple[float, float, float] | None:
    """Extract optional per-frame ZMP ground point from either frame['physics'] or trace['physics']['frames']."""
    ground_z = float(trace.get("ground_z", 0.0))
    frame = trace["frames"][frame_idx]
    fphys = frame.get("physics")
    if isinstance(fphys, dict) and isinstance(fphys.get("zmp"), (list, tuple)) and len(fphys["zmp"]) >= 2:
        zmp = fphys["zmp"]
        return (float(zmp[0]), float(zmp[1]), float(zmp[2]) if len(zmp) >= 3 else ground_z)
    tphys = trace.get("physics")
    if isinstance(tphys, dict):
        pframes = tphys.get("frames")
        if isinstance(pframes, list) and frame_idx < len(pframes) and isinstance(pframes[frame_idx], dict):
            zmp = pframes[frame_idx].get("zmp")
            if isinstance(zmp, (list, tuple)) and len(zmp) >= 2:
                return (float(zmp[0]), float(zmp[1]), float(zmp[2]) if len(zmp) >= 3 else ground_z)
    return None


# ---------------------------------------------------------------------------
# 3D -> 2D projections (Heaven Engine: +X Left, -Y Ahead, +Z Up)
# ---------------------------------------------------------------------------


@dataclass(frozen=True)
class Viewport:
    x: float
    y: float
    w: float
    h: float


class Projector:
    """Projects world 3D points (+X left, -Y ahead, +Z up) into a 2D viewport."""

    def __init__(
        self,
        kind: str,
        vp: Viewport,
        center_xy: tuple[float, float],
        z_bounds: tuple[float, float],
        ground_z: float,
    ) -> None:
        self.kind = kind
        self.vp = vp
        self.cx, self.cy = center_xy
        self.z_min, self.z_max = z_bounds
        self.ground_z = ground_z
        self.z_mid = 0.5 * (self.z_min + self.z_max)
        self.z_span = max(0.5, self.z_max - self.z_min)

        # Shared pixel-per-meter vertical scale for orthographic views
        self.scale = (vp.h * 0.86) / self.z_span
        self.origin_x = vp.x + vp.w * 0.5
        self.origin_y = vp.y + vp.h * 0.5 + (self.z_mid - self.z_min) * self.scale - (self.z_span * 0.5 * self.scale)
        # Keep z_min at bottom margin and z_max at top margin cleanly
        self.base_y = vp.y + vp.h * 0.93

        # 3/4 perspective camera setup: elevated front-right-above looking toward character
        if kind == "persp":
            az = math.radians(36.0)
            el = math.radians(20.0)
            dist = self.z_span * 1.95
            self.target = (self.cx, self.cy, self.z_mid - 0.05)
            self.eye = (
                self.target[0] - dist * math.sin(az) * math.cos(el),
                self.target[1] - dist * math.cos(az) * math.cos(el),
                self.target[2] + dist * math.sin(el),
            )
            self.fwd = _norm(_sub(self.target, self.eye))
            self.right = _norm(_cross(self.fwd, (0.0, 0.0, 1.0)))
            self.up = _cross(self.right, self.fwd)
            fov_y = math.radians(36.0)
            self.focal = (vp.h * 0.5) / math.tan(fov_y * 0.5)
            self.persp_cx = vp.x + vp.w * 0.5
            self.persp_cy = vp.y + vp.h * 0.52

    def project(self, pt: tuple[float, float, float]) -> tuple[float, float, float] | None:
        """Return (screen_x, screen_y, depth) or None if behind camera."""
        x, y, z = pt
        if self.kind == "front":
            # Looking from -Y toward +Y: viewer right is +X (character left), depth is +Y
            sx = self.origin_x + (x - self.cx) * self.scale
            sy = self.base_y - (z - self.z_min) * self.scale
            return (sx, sy, y)
        if self.kind == "side":
            # Looking from -X toward +X: viewer right is -Y (ahead), depth is +X
            sx = self.origin_x + (-(y - self.cy)) * self.scale
            sy = self.base_y - (z - self.z_min) * self.scale
            return (sx, sy, x)
        # Perspective 3/4 view
        rel = _sub(pt, self.eye)
        depth = _dot(rel, self.fwd)
        if depth <= 0.15:
            return None
        rx = _dot(rel, self.right)
        ry = _dot(rel, self.up)
        sx = self.persp_cx + (rx / depth) * self.focal
        sy = self.persp_cy - (ry / depth) * self.focal
        return (sx, sy, depth)


def _sub(a: tuple[float, float, float], b: tuple[float, float, float]) -> tuple[float, float, float]:
    return (a[0] - b[0], a[1] - b[1], a[2] - b[2])


def _dot(a: tuple[float, float, float], b: tuple[float, float, float]) -> float:
    return a[0] * b[0] + a[1] * b[1] + a[2] * b[2]


def _cross(a: tuple[float, float, float], b: tuple[float, float, float]) -> tuple[float, float, float]:
    return (
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    )


def _norm(v: tuple[float, float, float]) -> tuple[float, float, float]:
    mag = math.sqrt(v[0] * v[0] + v[1] * v[1] + v[2] * v[2])
    if mag <= 1e-12:
        return (0.0, 0.0, 1.0)
    return (v[0] / mag, v[1] / mag, v[2] / mag)


def clip_line_to_rect(
    x0: float, y0: float, x1: float, y1: float, vp: Viewport
) -> tuple[float, float, float, float] | None:
    """Liang-Barsky line clipping against a viewport rectangle."""
    xmin, ymin, xmax, ymax = vp.x, vp.y, vp.x + vp.w, vp.y + vp.h
    dx, dy = x1 - x0, y1 - y0
    t0, t1 = 0.0, 1.0
    for p, q in ((-dx, x0 - xmin), (dx, xmax - x0), (-dy, y0 - ymin), (dy, ymax - y0)):
        if abs(p) < 1e-12:
            if q < 0.0:
                return None
        else:
            r = q / p
            if p < 0.0:
                if r > t1:
                    return None
                if r > t0:
                    t0 = r
            else:
                if r < t0:
                    return None
                if r < t1:
                    t1 = r
    return (x0 + t0 * dx, y0 + t0 * dy, x0 + t1 * dx, y0 + t1 * dy)


# ---------------------------------------------------------------------------
# Telemetry formatting & color coding
# ---------------------------------------------------------------------------


@dataclass(frozen=True)
class MetricPill:
    label: str
    value: str
    color: tuple[int, int, int]


def measure_pills(trace: dict[str, Any]) -> list[MetricPill]:
    m = trace.get("measure") or {}
    slide_med = float(m.get("slide_median_mm", 0.0))
    slide_max = float(m.get("slide_worst_mm", 0.0))
    below = float(m.get("ground_penetration_mm", 0.0))
    excess = float(m.get("joint_limit_excess_deg", 0.0))
    excess_bone = str(m.get("joint_limit_bone", ""))
    jolt = float(m.get("jolt_max_cm", 0.0))
    jolt_bone = str(m.get("jolt_bone", ""))

    slide_col = STATUS_OK if slide_max < 5.0 else (STATUS_WARN if slide_max < 20.0 else STATUS_BAD)
    below_col = STATUS_OK if below < 2.0 else (STATUS_WARN if below < 10.0 else STATUS_BAD)
    limit_col = STATUS_OK if excess <= 0.1 else (STATUS_WARN if excess < 15.0 else STATUS_BAD)
    jolt_col = STATUS_OK if jolt < 5.0 else (STATUS_WARN if jolt < 15.0 else STATUS_BAD)

    limit_txt = "OK" if excess <= 0.1 else f"{excess_bone} +{excess:.0f}deg"
    jolt_txt = f"{jolt:.1f} cm" + (f" ({jolt_bone.replace('the ', '')})" if jolt_bone else "")

    pills = [
        MetricPill("SLIDE", f"{slide_med:.1f} / {slide_max:.1f} mm", slide_col),
        MetricPill("GROUND", f"{below:.1f} mm", below_col),
        MetricPill("LIMITS", limit_txt, limit_col),
        MetricPill("JOLT", jolt_txt, jolt_col),
    ]

    phys = trace.get("physics")
    if isinstance(phys, dict):
        gf_mean = phys.get("ghost_force_mean_n")
        gf_max = phys.get("ghost_force_max_n")
        if gf_mean is not None or gf_max is not None:
            mean_s = f"{float(gf_mean):.1f}" if gf_mean is not None else "-"
            max_s = f"{float(gf_max):.1f}" if gf_max is not None else "-"
            gf_col = STATUS_OK if (gf_max is not None and float(gf_max) < 25.0) else STATUS_WARN
            pills.append(MetricPill("GHOST", f"{mean_s}/{max_s} N", gf_col))
        zmp_margin = phys.get("zmp_margin_min_mm")
        zmp_out = phys.get("zmp_outside_pct")
        if zmp_margin is not None or zmp_out is not None:
            parts = []
            if zmp_margin is not None:
                parts.append(f"{float(zmp_margin):.1f} mm")
            if zmp_out is not None:
                parts.append(f"{float(zmp_out):.0f}% out")
            zmp_col = STATUS_OK if (zmp_out is None or float(zmp_out) <= 5.0) else STATUS_WARN
            pills.append(MetricPill("ZMP", " / ".join(parts), zmp_col))

    return pills


# ---------------------------------------------------------------------------
# Abstract drawing surface (shared by Pillow PNG and pure-stdlib SVG backends)
# ---------------------------------------------------------------------------


def rgb_hex(c: tuple[int, int, int]) -> str:
    return f"#{c[0]:02x}{c[1]:02x}{c[2]:02x}"


class DrawSurface:
    def rect(
        self,
        x: float,
        y: float,
        w: float,
        h: float,
        fill: tuple[int, int, int] | None = None,
        outline: tuple[int, int, int] | None = None,
        width: float = 1.0,
        radius: float = 0.0,
    ) -> None:
        raise NotImplementedError

    def line(
        self,
        x0: float,
        y0: float,
        x1: float,
        y1: float,
        color: tuple[int, int, int],
        width: float = 1.0,
    ) -> None:
        raise NotImplementedError

    def dashed_line(
        self,
        x0: float,
        y0: float,
        x1: float,
        y1: float,
        color: tuple[int, int, int],
        width: float = 1.0,
        dash: float = 5.0,
    ) -> None:
        dx, dy = x1 - x0, y1 - y0
        length = math.hypot(dx, dy)
        if length < 1e-3:
            return
        steps = max(1, int(length / dash))
        for i in range(0, steps, 2):
            t0 = i / steps
            t1 = min(1.0, (i + 1) / steps)
            self.line(x0 + dx * t0, y0 + dy * t0, x0 + dx * t1, y0 + dy * t1, color, width)

    def circle(
        self,
        cx: float,
        cy: float,
        r: float,
        fill: tuple[int, int, int] | None = None,
        outline: tuple[int, int, int] | None = None,
        width: float = 1.0,
    ) -> None:
        raise NotImplementedError

    def diamond(
        self,
        cx: float,
        cy: float,
        r: float,
        fill: tuple[int, int, int] | None = None,
        outline: tuple[int, int, int] | None = None,
        width: float = 1.0,
    ) -> None:
        pts = [(cx, cy - r), (cx + r, cy), (cx, cy + r), (cx - r, cy)]
        self.polygon(pts, fill=fill, outline=outline, width=width)

    def polygon(
        self,
        pts: list[tuple[float, float]],
        fill: tuple[int, int, int] | None = None,
        outline: tuple[int, int, int] | None = None,
        width: float = 1.0,
    ) -> None:
        raise NotImplementedError

    def text(
        self,
        x: float,
        y: float,
        s: str,
        color: tuple[int, int, int],
        size: int = 12,
        mono: bool = False,
        bold: bool = False,
        anchor: str = "lt",
    ) -> None:
        raise NotImplementedError

    def text_width(self, s: str, size: int = 12, mono: bool = False, bold: bool = False) -> float:
        return len(s) * size * (0.62 if mono else 0.56)


class PilSurface(DrawSurface):
    """High-DPI Pillow canvas with optional supersampling for crisp anti-aliased graphics."""

    _FONT_CACHE: dict[tuple[bool, bool, int], Any] = {}
    _FONT_PATHS = {
        (False, False): [
            "/usr/share/fonts/TTF/DejaVuSans.ttf",
            "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
            "/usr/share/fonts/noto/NotoSans-Regular.ttf",
        ],
        (False, True): [
            "/usr/share/fonts/TTF/DejaVuSans-Bold.ttf",
            "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf",
            "/usr/share/fonts/TTF/DejaVuSans.ttf",
        ],
        (True, False): [
            "/usr/share/fonts/TTF/DejaVuSansMono.ttf",
            "/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf",
        ],
        (True, True): [
            "/usr/share/fonts/TTF/DejaVuSansMono-Bold.ttf",
            "/usr/share/fonts/truetype/dejavu/DejaVuSansMono-Bold.ttf",
            "/usr/share/fonts/TTF/DejaVuSansMono.ttf",
        ],
    }

    def __init__(self, width: int, height: int, scale: int = 2) -> None:
        if not HAS_PIL:
            raise RuntimeError("Pillow (PIL) is required for PNG/MP4 rendering")
        self.width = width
        self.height = height
        self.scale = max(1, scale)
        self.img = Image.new("RGB", (width * self.scale, height * self.scale), BG_CANVAS)
        self.draw = ImageDraw.Draw(self.img)

    @classmethod
    def _font(cls, size: int, mono: bool, bold: bool) -> Any:
        key = (mono, bold, size)
        if key in cls._FONT_CACHE:
            return cls._FONT_CACHE[key]
        for candidate in cls._FONT_PATHS[(mono, bold)]:
            if Path(candidate).is_file():
                font = ImageFont.truetype(candidate, size=size)
                cls._FONT_CACHE[key] = font
                return font
        font = ImageFont.load_default()
        cls._FONT_CACHE[key] = font
        return font

    def _s(self, v: float) -> float:
        return v * self.scale

    def rect(
        self,
        x: float,
        y: float,
        w: float,
        h: float,
        fill: tuple[int, int, int] | None = None,
        outline: tuple[int, int, int] | None = None,
        width: float = 1.0,
        radius: float = 0.0,
    ) -> None:
        box = [self._s(x), self._s(y), self._s(x + w), self._s(y + h)]
        w_px = max(1, round(self._s(width)))
        if radius > 0.0:
            self.draw.rounded_rectangle(box, radius=self._s(radius), fill=fill, outline=outline, width=w_px)
        else:
            self.draw.rectangle(box, fill=fill, outline=outline, width=w_px)

    def line(
        self,
        x0: float,
        y0: float,
        x1: float,
        y1: float,
        color: tuple[int, int, int],
        width: float = 1.0,
    ) -> None:
        w_px = max(1, round(self._s(width)))
        self.draw.line([self._s(x0), self._s(y0), self._s(x1), self._s(y1)], fill=color, width=w_px)

    def circle(
        self,
        cx: float,
        cy: float,
        r: float,
        fill: tuple[int, int, int] | None = None,
        outline: tuple[int, int, int] | None = None,
        width: float = 1.0,
    ) -> None:
        box = [self._s(cx - r), self._s(cy - r), self._s(cx + r), self._s(cy + r)]
        w_px = max(1, round(self._s(width)))
        self.draw.ellipse(box, fill=fill, outline=outline, width=w_px)

    def polygon(
        self,
        pts: list[tuple[float, float]],
        fill: tuple[int, int, int] | None = None,
        outline: tuple[int, int, int] | None = None,
        width: float = 1.0,
    ) -> None:
        spts = [(self._s(px), self._s(py)) for px, py in pts]
        self.draw.polygon(spts, fill=fill, outline=outline)
        if outline is not None and width > 1.0:
            w_px = max(1, round(self._s(width)))
            self.draw.line(spts + [spts[0]], fill=outline, width=w_px)

    def text(
        self,
        x: float,
        y: float,
        s: str,
        color: tuple[int, int, int],
        size: int = 12,
        mono: bool = False,
        bold: bool = False,
        anchor: str = "lt",
    ) -> None:
        font = self._font(max(8, round(size * self.scale)), mono=mono, bold=bold)
        self.draw.text((self._s(x), self._s(y)), s, fill=color, font=font, anchor=anchor)

    def text_width(self, s: str, size: int = 12, mono: bool = False, bold: bool = False) -> float:
        font = self._font(max(8, round(size * self.scale)), mono=mono, bold=bold)
        bbox = self.draw.textbbox((0, 0), s, font=font)
        return (bbox[2] - bbox[0]) / self.scale

    def finalize(self) -> Any:
        if self.scale == 1:
            return self.img
        return self.img.resize((self.width, self.height), Image.Resampling.LANCZOS)


class SvgSurface(DrawSurface):
    """Pure-stdlib SVG renderer (zero external dependencies)."""

    def __init__(self, width: int, height: int) -> None:
        self.width = width
        self.height = height
        self.elems: list[str] = [
            f'<svg xmlns="http://www.w3.org/2000/svg" width="{width}" height="{height}" viewBox="0 0 {width} {height}">',
            f'<rect width="{width}" height="{height}" fill="{rgb_hex(BG_CANVAS)}"/>',
        ]

    def rect(
        self,
        x: float,
        y: float,
        w: float,
        h: float,
        fill: tuple[int, int, int] | None = None,
        outline: tuple[int, int, int] | None = None,
        width: float = 1.0,
        radius: float = 0.0,
    ) -> None:
        f = rgb_hex(fill) if fill is not None else "none"
        s = f' stroke="{rgb_hex(outline)}" stroke-width="{width:.2f}"' if outline is not None else ""
        r = f' rx="{radius:.1f}" ry="{radius:.1f}"' if radius > 0 else ""
        self.elems.append(f'<rect x="{x:.1f}" y="{y:.1f}" width="{w:.1f}" height="{h:.1f}" fill="{f}"{s}{r}/>')

    def line(
        self,
        x0: float,
        y0: float,
        x1: float,
        y1: float,
        color: tuple[int, int, int],
        width: float = 1.0,
    ) -> None:
        self.elems.append(
            f'<line x1="{x0:.1f}" y1="{y0:.1f}" x2="{x1:.1f}" y2="{y1:.1f}" '
            f'stroke="{rgb_hex(color)}" stroke-width="{width:.2f}" stroke-linecap="round"/>'
        )

    def circle(
        self,
        cx: float,
        cy: float,
        r: float,
        fill: tuple[int, int, int] | None = None,
        outline: tuple[int, int, int] | None = None,
        width: float = 1.0,
    ) -> None:
        f = rgb_hex(fill) if fill is not None else "none"
        s = f' stroke="{rgb_hex(outline)}" stroke-width="{width:.2f}"' if outline is not None else ""
        self.elems.append(f'<circle cx="{cx:.1f}" cy="{cy:.1f}" r="{r:.1f}" fill="{f}"{s}/>')

    def polygon(
        self,
        pts: list[tuple[float, float]],
        fill: tuple[int, int, int] | None = None,
        outline: tuple[int, int, int] | None = None,
        width: float = 1.0,
    ) -> None:
        pstr = " ".join(f"{px:.1f},{py:.1f}" for px, py in pts)
        f = rgb_hex(fill) if fill is not None else "none"
        s = f' stroke="{rgb_hex(outline)}" stroke-width="{width:.2f}"' if outline is not None else ""
        self.elems.append(f'<polygon points="{pstr}" fill="{f}"{s}/>')

    def text(
        self,
        x: float,
        y: float,
        s: str,
        color: tuple[int, int, int],
        size: int = 12,
        mono: bool = False,
        bold: bool = False,
        anchor: str = "lt",
    ) -> None:
        family = "DejaVu Sans Mono, monospace" if mono else "DejaVu Sans, sans-serif"
        weight = "bold" if bold else "normal"
        h_align = {"l": "start", "m": "middle", "r": "end"}.get(anchor[0], "start")
        v_offset = {"t": size * 0.82, "m": size * 0.32, "b": -size * 0.1}.get(anchor[1] if len(anchor) > 1 else "t", size * 0.82)
        self.elems.append(
            f'<text x="{x:.1f}" y="{y + v_offset:.1f}" fill="{rgb_hex(color)}" font-family="{family}" '
            f'font-size="{size}" font-weight="{weight}" text-anchor="{h_align}">{xml_escape(s)}</text>'
        )

    def to_string(self) -> str:
        return "\n".join(self.elems) + "\n</svg>\n"


# ---------------------------------------------------------------------------
# View drawing (ground grid, axes, CoM trail, skeleton, foot contacts, ZMP)
# ---------------------------------------------------------------------------


def draw_clipped_3d_line(
    surf: DrawSurface,
    proj: Projector,
    a: tuple[float, float, float],
    b: tuple[float, float, float],
    color: tuple[int, int, int],
    width: float = 1.0,
    dashed: bool = False,
) -> None:
    pa = proj.project(a)
    pb = proj.project(b)
    if pa is None or pb is None:
        return
    clipped = clip_line_to_rect(pa[0], pa[1], pb[0], pb[1], proj.vp)
    if clipped is None:
        return
    if dashed:
        surf.dashed_line(*clipped, color, width=width, dash=4.5)
    else:
        surf.line(*clipped, color, width=width)


def draw_ground_and_axes(surf: DrawSurface, proj: Projector) -> None:
    vp = proj.vp
    gz = proj.ground_z

    if proj.kind in ("front", "side"):
        # Vertical world-anchored grid lines every 0.25m, major every 1.0m
        half_m = (vp.w * 0.52) / proj.scale
        center_axis = proj.cx if proj.kind == "front" else -proj.cy
        start_step = math.floor((center_axis - half_m) * 4.0)
        end_step = math.ceil((center_axis + half_m) * 4.0)
        for step in range(start_step, end_step + 1):
            val = step * 0.25
            is_major = step % 4 == 0
            sx = proj.origin_x + (val - center_axis) * proj.scale
            if vp.x + 1 <= sx <= vp.x + vp.w - 1:
                surf.line(sx, vp.y + 1, sx, vp.y + vp.h - 1, GRID_MAJOR if is_major else GRID_MINOR, width=1.0)
                if is_major and vp.h >= 160:
                    surf.text(sx + 3, vp.y + vp.h - 13, f"{val:.0f}m", TEXT_DIM, size=9, mono=True)

        # Horizontal height lines every 0.25m, highlighted ground plane at Z = gz
        z_start = math.floor((proj.z_min - gz) * 4.0)
        z_end = math.ceil((proj.z_max - gz) * 4.0)
        for step in range(z_start, z_end + 1):
            z = gz + step * 0.25
            sy = proj.base_y - (z - proj.z_min) * proj.scale
            if vp.y + 1 <= sy <= vp.y + vp.h - 1:
                if step == 0:
                    surf.line(vp.x + 1, sy, vp.x + vp.w - 1, sy, GROUND_LINE, width=1.6)
                else:
                    is_major = step % 4 == 0
                    surf.line(vp.x + 1, sy, vp.x + vp.w - 1, sy, GRID_MAJOR if is_major else GRID_MINOR, width=1.0)
                    if is_major and step > 0 and vp.w >= 180 and sy >= vp.y + 34:
                        surf.text(vp.x + 4, sy - 11, f"{z:.1f}m", TEXT_DIM, size=9, mono=True)
    else:
        # 3/4 perspective world-anchored ground grid around character
        base_x = math.floor(proj.cx * 4.0) * 0.25
        base_y = math.floor(proj.cy * 4.0) * 0.25
        span = 1.5
        steps = int(span * 4)
        for i in range(-steps, steps + 1):
            gx = base_x + i * 0.25
            is_major = round(gx * 4) % 4 == 0
            col = GROUND_LINE if abs(gx) < 1e-4 else (GRID_MAJOR if is_major else GRID_MINOR)
            draw_clipped_3d_line(surf, proj, (gx, base_y - span, gz), (gx, base_y + span, gz), col, width=1.2 if is_major else 0.8)
        for j in range(-steps, steps + 1):
            gy = base_y + j * 0.25
            is_major = round(gy * 4) % 4 == 0
            col = GROUND_LINE if abs(gy) < 1e-4 else (GRID_MAJOR if is_major else GRID_MINOR)
            draw_clipped_3d_line(surf, proj, (base_x - span, gy, gz), (base_x + span, gy, gz), col, width=1.2 if is_major else 0.8)

        # World coordinate axis triad placed cleanly in the lower-left of the perspective view
        ax0 = (proj.cx - 0.92, proj.cy + 0.55, gz)
        axis_len = 0.28
        for delta, col, lbl in (
            ((axis_len, 0.0, 0.0), COL_AXIS_X, "+X"),
            ((0.0, -axis_len, 0.0), COL_AXIS_Y, "-Y"),
            ((0.0, 0.0, axis_len), COL_AXIS_Z, "+Z"),
        ):
            tip = (ax0[0] + delta[0], ax0[1] + delta[1], ax0[2] + delta[2])
            draw_clipped_3d_line(surf, proj, ax0, tip, col, width=1.8)
            pt = proj.project(tip)
            if pt and vp.x + 8 <= pt[0] <= vp.x + vp.w - 16 and vp.y + 8 <= pt[1] <= vp.y + vp.h - 8:
                surf.text(pt[0] + 2, pt[1] - 5, lbl, col, size=9, mono=True, bold=True)


def draw_view(
    surf: DrawSurface,
    vp: Viewport,
    kind: str,
    trace: dict[str, Any],
    frame_idx: int,
    edges: list[tuple[int, int, str, bool]],
    z_bounds: tuple[float, float],
    view_label: str,
) -> None:
    surf.rect(vp.x, vp.y, vp.w, vp.h, fill=BG_VIEW, outline=BORDER_VIEW, width=1.0)

    frames = trace["frames"]
    frame = frames[frame_idx]
    ground_z = float(trace.get("ground_z", 0.0))
    pelvis = frame["pelvis"]
    center_xy = (float(pelvis[0]), float(pelvis[1]))

    proj = Projector(kind, vp, center_xy, z_bounds, ground_z)
    draw_ground_and_axes(surf, proj)

    # CoM ground trajectory trail (full clip faint, history up to current frame bright gold)
    com_trail: list[tuple[float, float, float]] = [
        (float(f["com_ground"][0]), float(f["com_ground"][1]), float(f["com_ground"][2])) for f in frames
    ]
    for i in range(1, len(com_trail)):
        col = COL_COM if i <= frame_idx else COL_COM_TRAIL_ALL
        w = 1.8 if i <= frame_idx else 1.1
        draw_clipped_3d_line(surf, proj, com_trail[i - 1], com_trail[i], col, width=w)

    # CoM vertical plumb line & ground projection diamond
    com3 = (float(frame["com"][0]), float(frame["com"][1]), float(frame["com"][2]))
    com_g = (float(frame["com_ground"][0]), float(frame["com_ground"][1]), float(frame["com_ground"][2]))
    draw_clipped_3d_line(surf, proj, com3, com_g, COL_COM, width=1.2, dashed=True)
    p_com_g = proj.project(com_g)
    if p_com_g and vp.x + 2 <= p_com_g[0] <= vp.x + vp.w - 2 and vp.y + 2 <= p_com_g[1] <= vp.y + vp.h - 2:
        surf.diamond(p_com_g[0], p_com_g[1], 4.2, fill=COL_COM, outline=BG_VIEW, width=1.0)

    # Optional per-frame ZMP marker if physics trace is present
    zmp = frame_zmp(trace, frame_idx)
    if zmp is not None:
        draw_clipped_3d_line(surf, proj, com_g, zmp, COL_ZMP, width=1.2, dashed=True)
        p_zmp = proj.project(zmp)
        if p_zmp and vp.x + 2 <= p_zmp[0] <= vp.x + vp.w - 2 and vp.y + 2 <= p_zmp[1] <= vp.y + vp.h - 2:
            surf.diamond(p_zmp[0], p_zmp[1], 4.5, fill=COL_ZMP, outline=TEXT_PRIMARY, width=1.0)

    # Skeleton bones (depth-sorted back to front)
    bones: list[list[float]] = frame["bones"]
    draw_list: list[tuple[float, tuple[float, float, float], tuple[float, float, float], tuple[int, int, int], float]] = []
    for p_idx, c_idx, side, finger_bone in edges:
        pa = (float(bones[p_idx][0]), float(bones[p_idx][1]), float(bones[p_idx][2]))
        pb = (float(bones[c_idx][0]), float(bones[c_idx][1]), float(bones[c_idx][2]))
        pr_a = proj.project(pa)
        pr_b = proj.project(pb)
        if pr_a is None or pr_b is None:
            continue
        depth = 0.5 * (pr_a[2] + pr_b[2])
        if side == "l":
            col = COL_LEFT_DIM if finger_bone else COL_LEFT
        elif side == "r":
            col = COL_RIGHT_DIM if finger_bone else COL_RIGHT
        else:
            col = COL_CENTER
        width = 1.1 if finger_bone else (2.7 if side == "c" else 2.5)
        draw_list.append((depth, pa, pb, col, width))

    # Larger depth = further away -> draw first
    draw_list.sort(key=lambda item: item[0], reverse=True)
    for _, pa, pb, col, width in draw_list:
        draw_clipped_3d_line(surf, proj, pa, pb, col, width=width)

    # Sole footprint bars (heel -> ball)
    soles = frame["soles"]
    for side_key, col in (("left", COL_LEFT), ("right", COL_RIGHT)):
        heel = tuple(float(v) for v in soles[f"{side_key}_heel"])
        ball = tuple(float(v) for v in soles[f"{side_key}_ball"])
        draw_clipped_3d_line(surf, proj, heel, ball, col, width=2.0)

    # Head circle & key joint dots
    key_bones = trace["skeleton"].get("key_bones", {})
    head_idx = key_bones.get("head")
    if head_idx is not None and head_idx < len(bones):
        hpt = proj.project((float(bones[head_idx][0]), float(bones[head_idx][1]), float(bones[head_idx][2]) + 0.06))
        if hpt and vp.x + 4 <= hpt[0] <= vp.x + vp.w - 4 and vp.y + 4 <= hpt[1] <= vp.y + vp.h - 4:
            hr = max(4.5, min(9.0, vp.h * 0.028))
            surf.circle(hpt[0], hpt[1], hr, fill=BG_VIEW, outline=COL_HEAD, width=2.0)

    # CoM 3D indicator
    p_com3 = proj.project(com3)
    if p_com3 and vp.x + 2 <= p_com3[0] <= vp.x + vp.w - 2 and vp.y + 2 <= p_com3[1] <= vp.y + vp.h - 2:
        surf.circle(p_com3[0], p_com3[1], 3.0, fill=COL_COM, outline=BG_VIEW, width=1.0)

    # Foot contact markers (heel & ball, bright green when Touch active, red if penetrating ground)
    touch = frame["touch"]
    for side_key, side_col in (("left", COL_LEFT), ("right", COL_RIGHT)):
        for part_key in ("heel", "ball"):
            full_key = f"{side_key}_{part_key}"
            pt = tuple(float(v) for v in soles[full_key])
            active = bool(touch.get(full_key, False))
            penetrating = pt[2] < ground_z - 0.002
            p2 = proj.project(pt)
            if p2 is None or not (vp.x + 3 <= p2[0] <= vp.x + vp.w - 3 and vp.y + 3 <= p2[1] <= vp.y + vp.h - 3):
                continue
            if penetrating:
                surf.circle(p2[0], p2[1], 5.8, fill=None, outline=COL_PENETRATE, width=1.6)
                surf.circle(p2[0], p2[1], 3.4, fill=COL_PENETRATE, outline=TEXT_PRIMARY, width=1.0)
            elif active:
                surf.circle(p2[0], p2[1], 5.6, fill=None, outline=COL_CONTACT_RING, width=1.3)
                surf.circle(p2[0], p2[1], 3.4, fill=COL_CONTACT_ON, outline=TEXT_PRIMARY, width=0.9)
            else:
                surf.circle(p2[0], p2[1], 2.8, fill=BG_VIEW, outline=side_col, width=1.3)

    # View label chip (top-left) and compact axis hint (top-right)
    surf.rect(vp.x + 6, vp.y + 5, 52 if kind != "persp" else 42, 16, fill=BG_HEADER, outline=BORDER_CARD, width=1.0, radius=3.0)
    surf.text(vp.x + 11, vp.y + 7, view_label, TEXT_PRIMARY, size=10, mono=True, bold=True)
    if kind == "front":
        surf.text(vp.x + vp.w - 6, vp.y + 7, "+X (L) ->  +Z Up", TEXT_DIM, size=9, mono=True, anchor="rt")
    elif kind == "side":
        surf.text(vp.x + vp.w - 6, vp.y + 7, "-Y (Fwd) ->  +Z Up", TEXT_DIM, size=9, mono=True, anchor="rt")


# ---------------------------------------------------------------------------
# HUD header, keyframe cards, timeline bar
# ---------------------------------------------------------------------------


def draw_pills_row(surf: DrawSurface, x: float, y: float, pills: list[MetricPill]) -> None:
    cur_x = x
    for pill in pills:
        lbl_w = surf.text_width(pill.label, size=10, mono=True, bold=True)
        val_w = surf.text_width(pill.value, size=11, mono=True, bold=True)
        box_w = lbl_w + val_w + 24
        surf.rect(cur_x, y, box_w, 24, fill=BG_VIEW, outline=pill.color, width=1.2, radius=4.0)
        surf.text(cur_x + 8, y + 6, pill.label, TEXT_MUTED, size=10, mono=True, bold=True)
        surf.text(cur_x + 15 + lbl_w, y + 5, pill.value, pill.color, size=11, mono=True, bold=True)
        cur_x += box_w + 8


def draw_legend(surf: DrawSurface, x: float, y: float) -> None:
    items = [
        (COL_LEFT, "Left limb"),
        (COL_RIGHT, "Right limb"),
        (COL_CENTER, "Spine"),
        (COL_CONTACT_ON, "Touch ON"),
        (COL_PENETRATE, "Penetration"),
        (COL_COM, "CoM ground"),
        (COL_ZMP, "ZMP"),
    ]
    cur_x = x
    for col, label in items:
        surf.circle(cur_x + 4, y + 6, 4.0, fill=col)
        surf.text(cur_x + 12, y, label, TEXT_MUTED, size=10)
        cur_x += 24 + surf.text_width(label, size=10)
    surf.text(cur_x + 8, y, "Axes: +X Left  -Y Ahead  +Z Up", TEXT_DIM, size=10, mono=True)


def draw_single_header(surf: DrawSurface, width: int, trace: dict[str, Any], title: str, subtitle: str) -> int:
    header_h = 98
    surf.rect(0, 0, width, header_h, fill=BG_HEADER)
    surf.line(0, header_h - 1, width, header_h - 1, BORDER_CARD, width=1.5)

    surf.text(16, 11, title, TEXT_PRIMARY, size=16, bold=True)
    surf.text(width - 16, 13, subtitle, TEXT_MUTED, size=11, mono=True, anchor="rt")

    draw_pills_row(surf, 16, 40, measure_pills(trace))
    draw_legend(surf, 16, 74)
    return header_h


def draw_compare_header(
    surf: DrawSurface,
    width: int,
    trace_a: dict[str, Any],
    trace_b: dict[str, Any],
    label_a: str,
    label_b: str,
    subtitle: str,
) -> int:
    header_h = 128
    surf.rect(0, 0, width, header_h, fill=BG_HEADER)
    surf.line(0, header_h - 1, width, header_h - 1, BORDER_CARD, width=1.5)

    surf.text(16, 10, f"Motion Compare:  {label_a}  vs  {label_b}", TEXT_PRIMARY, size=15, bold=True)
    surf.text(width - 16, 12, subtitle, TEXT_MUTED, size=11, mono=True, anchor="rt")

    # Row A pills
    surf.rect(16, 38, 26, 24, fill=BADGE_A, radius=4.0)
    surf.text(29, 43, "A", BG_CANVAS, size=12, mono=True, bold=True, anchor="mt")
    draw_pills_row(surf, 50, 38, measure_pills(trace_a))

    # Row B pills
    surf.rect(16, 68, 26, 24, fill=BADGE_B, radius=4.0)
    surf.text(29, 73, "B", TEXT_PRIMARY, size=12, mono=True, bold=True, anchor="mt")
    draw_pills_row(surf, 50, 68, measure_pills(trace_b))

    draw_legend(surf, 16, 104)
    return header_h


def draw_contact_badges(surf: DrawSurface, right_x: float, y: float, touch: dict[str, Any]) -> None:
    """Draw compact L:[H B] R:[H B] contact indicator pills right-aligned at right_x."""
    groups = [
        ("R", COL_RIGHT, bool(touch.get("right_heel")), bool(touch.get("right_ball"))),
        ("L", COL_LEFT, bool(touch.get("left_heel")), bool(touch.get("left_ball"))),
    ]
    cur_x = right_x
    for side_lbl, side_col, heel_on, ball_on in groups:
        for tag, on in (("B", ball_on), ("H", heel_on)):
            cur_x -= 18
            bg = COL_CONTACT_ON if on else BG_VIEW
            fg = BG_CANVAS if on else TEXT_DIM
            surf.rect(cur_x, y, 16, 15, fill=bg, outline=COL_CONTACT_RING if on else BORDER_CARD, width=1.0, radius=3.0)
            surf.text(cur_x + 8, y + 2, tag, fg, size=9, mono=True, bold=True, anchor="mt")
            cur_x -= 3
        cur_x -= 15
        surf.text(cur_x + 12, y + 2, f"{side_lbl}:", side_col, size=10, mono=True, bold=True, anchor="rt")
        cur_x -= 8


def draw_triplet_card(
    surf: DrawSurface,
    x: float,
    y: float,
    w: float,
    h: float,
    trace: dict[str, Any],
    frame_idx: int,
    edges: list[tuple[int, int, str, bool]],
    z_bounds: tuple[float, float],
    badge: tuple[str, tuple[int, int, int]] | None = None,
) -> None:
    surf.rect(x, y, w, h, fill=BG_CARD, outline=BORDER_CARD, width=1.2, radius=6.0)
    top_h = 26
    frame = trace["frames"][frame_idx]
    tx = x + 10
    if badge is not None:
        btxt, bcol = badge
        surf.rect(tx, y + 5, 20, 16, fill=bcol, radius=3.0)
        surf.text(tx + 10, y + 7, btxt, BG_CANVAS if bcol == BADGE_A else TEXT_PRIMARY, size=10, mono=True, bold=True, anchor="mt")
        tx += 26
    surf.text(tx, y + 6, f"F{frame['index']:03d}  t={frame['time_s']:.2f}s", TEXT_PRIMARY, size=11, mono=True, bold=True)
    draw_contact_badges(surf, x + w - 8, y + 5, frame["touch"])

    pad = 6
    gap = 6
    vw = (w - 2 * pad - 2 * gap) / 3.0
    vh = h - top_h - pad
    vy = y + top_h
    for idx, (kind, lbl) in enumerate((("front", "FRONT"), ("side", "SIDE"), ("persp", "3/4"))):
        vx = x + pad + idx * (vw + gap)
        draw_view(surf, Viewport(vx, vy, vw, vh), kind, trace, frame_idx, edges, z_bounds, lbl)


def draw_timeline(surf: DrawSurface, x: float, y: float, w: float, h: float, trace: dict[str, Any], frame_idx: int) -> None:
    """Draw a scrub timeline bar showing left/right stance contact intervals across the clip."""
    surf.rect(x, y, w, h, fill=BG_CARD, outline=BORDER_CARD, width=1.0, radius=4.0)
    frames = trace["frames"]
    n = max(1, len(frames))
    pad_l = 44
    pad_r = 12
    bar_x = x + pad_l
    bar_w = max(10.0, w - pad_l - pad_r)
    row_h = (h - 14) / 2.0

    for row_idx, (label, col, h_key, b_key) in enumerate(
        (
            ("LEFT", COL_LEFT, "left_heel", "left_ball"),
            ("RIGHT", COL_RIGHT, "right_heel", "right_ball"),
        )
    ):
        ry = y + 5 + row_idx * (row_h + 4)
        surf.text(x + 8, ry + 1, label, col, size=9, mono=True, bold=True)
        surf.rect(bar_x, ry, bar_w, row_h, fill=BG_VIEW, outline=BORDER_VIEW, width=0.8)
        seg_w = bar_w / n
        for i, f in enumerate(frames):
            t = f["touch"]
            if t.get(h_key) or t.get(b_key):
                fill = COL_CONTACT_ON if (t.get(h_key) and t.get(b_key)) else COL_CONTACT_RING
                surf.rect(bar_x + i * seg_w, ry + 1, max(1.5, seg_w + 0.5), row_h - 2, fill=fill)

    # Current playhead
    px = bar_x + (frame_idx / max(1, n - 1)) * bar_w
    surf.line(px, y + 2, px, y + h - 2, COL_COM, width=2.0)


# ---------------------------------------------------------------------------
# Sheet & video builders
# ---------------------------------------------------------------------------


def make_surface(width: int, height: int, is_svg: bool, supersample: int) -> DrawSurface:
    if is_svg:
        return SvgSurface(width, height)
    if not HAS_PIL:
        raise SystemExit("Pillow (PIL) is not installed; use a .svg output path or install Pillow for PNG/MP4.")
    return PilSurface(width, height, scale=supersample)


def save_surface(surf: DrawSurface, output: Path) -> None:
    output.parent.mkdir(parents=True, exist_ok=True)
    if isinstance(surf, SvgSurface):
        output.write_text(surf.to_string(), encoding="utf-8")
    elif isinstance(surf, PilSurface):
        surf.finalize().save(output)
    else:
        raise TypeError(f"Unsupported surface type: {type(surf)}")


def render_single_sheet(
    trace: dict[str, Any],
    output: Path,
    num_frames: int = 6,
    width: int = 2040,
    title: str | None = None,
) -> tuple[int, int]:
    is_svg = output.suffix.lower() == ".svg"
    indices = sample_indices(len(trace["frames"]), num_frames)
    cols = 2 if len(indices) >= 4 else 1
    rows = math.ceil(len(indices) / cols)
    pad = 14
    gap = 12
    card_w = (width - 2 * pad - (cols - 1) * gap) / cols
    card_h = max(290, round(card_w * 0.34))
    header_h = 98
    height = header_h + pad + rows * card_h + (rows - 1) * gap + pad

    surf = make_surface(width, height, is_svg=is_svg, supersample=2)
    clip_title = title or f"Heaven Motion Inspect  |  {Path(str(trace.get('source', 'clip'))).name}"
    subtitle = f"{trace['frame_count']} frames  |  {trace['duration_s']:.2f} s  |  {trace['fps']:.1f} fps  |  {len(indices)} keyframes"
    draw_single_header(surf, width, trace, clip_title, subtitle)

    edges = build_edges(trace["skeleton"])
    z_bounds = compute_z_bounds([trace])

    for slot, frame_idx in enumerate(indices):
        r = slot // cols
        c = slot % cols
        cx = pad + c * (card_w + gap)
        cy = header_h + pad + r * (card_h + gap)
        draw_triplet_card(surf, cx, cy, card_w, card_h, trace, frame_idx, edges, z_bounds)

    save_surface(surf, output)
    return (width, height)


def render_compare_sheet(
    trace_a: dict[str, Any],
    trace_b: dict[str, Any],
    output: Path,
    num_frames: int = 6,
    width: int = 2040,
    label_a: str | None = None,
    label_b: str | None = None,
) -> tuple[int, int]:
    is_svg = output.suffix.lower() == ".svg"
    dur = max(float(trace_a.get("duration_s", 0.0)), float(trace_b.get("duration_s", 0.0)))
    count = max(1, num_frames)
    times = [0.0] if count == 1 else [i * dur / (count - 1) for i in range(count)]

    pad = 14
    gap = 12
    card_w = (width - 2 * pad - gap) / 2.0
    card_h = max(275, round(card_w * 0.32))
    header_h = 128
    height = header_h + pad + len(times) * card_h + (len(times) - 1) * gap + pad

    lbl_a = label_a or Path(str(trace_a.get("source", "trace_a"))).name
    lbl_b = label_b or Path(str(trace_b.get("source", "trace_b"))).name

    surf = make_surface(width, height, is_svg=is_svg, supersample=2)
    subtitle = f"A: {trace_a['duration_s']:.2f}s @ {trace_a['fps']:.0f}fps   |   B: {trace_b['duration_s']:.2f}s @ {trace_b['fps']:.0f}fps"
    draw_compare_header(surf, width, trace_a, trace_b, lbl_a, lbl_b, subtitle)

    edges_a = build_edges(trace_a["skeleton"])
    edges_b = build_edges(trace_b["skeleton"])
    z_bounds = compute_z_bounds([trace_a, trace_b])

    for row, t in enumerate(times):
        ry = header_h + pad + row * (card_h + gap)
        idx_a = frame_index_at_time(trace_a, t)
        idx_b = frame_index_at_time(trace_b, t)
        draw_triplet_card(surf, pad, ry, card_w, card_h, trace_a, idx_a, edges_a, z_bounds, badge=("A", BADGE_A))
        draw_triplet_card(surf, pad + card_w + gap, ry, card_w, card_h, trace_b, idx_b, edges_b, z_bounds, badge=("B", BADGE_B))

    save_surface(surf, output)
    return (width, height)


def _open_ffmpeg(output: Path, width: int, height: int, fps: float) -> subprocess.Popen[bytes]:
    ffmpeg = shutil.which("ffmpeg")
    if ffmpeg is None:
        raise SystemExit("ffmpeg not found on PATH; install ffmpeg to render MP4 videos (PNG/SVG contact sheets work without it).")
    output.parent.mkdir(parents=True, exist_ok=True)
    cmd = [
        ffmpeg,
        "-y",
        "-loglevel",
        "error",
        "-f",
        "rawvideo",
        "-pix_fmt",
        "rgb24",
        "-s",
        f"{width}x{height}",
        "-r",
        f"{fps:.3f}",
        "-i",
        "-",
        "-c:v",
        "libx264",
        "-pix_fmt",
        "yuv420p",
        "-preset",
        "fast",
        "-crf",
        "20",
        "-movflags",
        "+faststart",
        str(output),
    ]
    return subprocess.Popen(cmd, stdin=subprocess.PIPE, stderr=subprocess.PIPE)


def _even(n: int) -> int:
    return n if n % 2 == 0 else n + 1


def render_single_video(
    trace: dict[str, Any],
    output: Path,
    width: int = 1560,
    title: str | None = None,
) -> tuple[int, int, int]:
    if not HAS_PIL:
        raise SystemExit("Pillow (PIL) is required to render MP4 video frames.")
    width = _even(width)
    header_h = 98
    pad = 12
    timeline_h = 44
    card_h = _even(max(420, round(width * 0.34)))
    height = _even(header_h + pad + card_h + pad + timeline_h + pad)

    fps = max(1.0, float(trace.get("fps", 30.0)))
    edges = build_edges(trace["skeleton"])
    z_bounds = compute_z_bounds([trace])
    clip_title = title or f"Heaven Motion Inspect  |  {Path(str(trace.get('source', 'clip'))).name}"

    proc = _open_ffmpeg(output, width, height, fps)
    assert proc.stdin is not None
    try:
        for idx, frame in enumerate(trace["frames"]):
            surf = PilSurface(width, height, scale=1)
            subtitle = f"F{frame['index']:03d}/{trace['frame_count'] - 1:03d}  |  t={frame['time_s']:.2f}/{trace['duration_s']:.2f} s  |  {fps:.1f} fps"
            draw_single_header(surf, width, trace, clip_title, subtitle)
            draw_triplet_card(surf, pad, header_h + pad, width - 2 * pad, card_h, trace, idx, edges, z_bounds)
            draw_timeline(surf, pad, header_h + pad + card_h + pad, width - 2 * pad, timeline_h, trace, idx)
            proc.stdin.write(surf.finalize().tobytes())
        proc.stdin.close()
        stderr = proc.stderr.read().decode("utf-8", errors="replace") if proc.stderr else ""
        rc = proc.wait()
        if rc != 0:
            raise RuntimeError(f"ffmpeg failed (exit {rc}): {stderr.strip()}")
    finally:
        if proc.poll() is None:
            proc.kill()
            proc.wait()
    return (width, height, len(trace["frames"]))


def render_compare_video(
    trace_a: dict[str, Any],
    trace_b: dict[str, Any],
    output: Path,
    width: int = 1560,
    label_a: str | None = None,
    label_b: str | None = None,
) -> tuple[int, int, int]:
    if not HAS_PIL:
        raise SystemExit("Pillow (PIL) is required to render MP4 video frames.")
    width = _even(width)
    header_h = 128
    pad = 12
    gap = 10
    card_h = _even(max(360, round(width * 0.28)))
    height = _even(header_h + pad + 2 * card_h + gap + pad)

    fps = max(float(trace_a.get("fps", 30.0)), float(trace_b.get("fps", 30.0)), 1.0)
    dur = max(float(trace_a.get("duration_s", 0.0)), float(trace_b.get("duration_s", 0.0)))
    total_frames = max(1, round(dur * fps) + 1)

    edges_a = build_edges(trace_a["skeleton"])
    edges_b = build_edges(trace_b["skeleton"])
    z_bounds = compute_z_bounds([trace_a, trace_b])
    lbl_a = label_a or Path(str(trace_a.get("source", "trace_a"))).name
    lbl_b = label_b or Path(str(trace_b.get("source", "trace_b"))).name

    proc = _open_ffmpeg(output, width, height, fps)
    assert proc.stdin is not None
    try:
        for step in range(total_frames):
            t = min(dur, step / fps)
            idx_a = frame_index_at_time(trace_a, t)
            idx_b = frame_index_at_time(trace_b, t)
            surf = PilSurface(width, height, scale=1)
            subtitle = f"t={t:.2f}/{dur:.2f} s  |  {fps:.1f} fps"
            draw_compare_header(surf, width, trace_a, trace_b, lbl_a, lbl_b, subtitle)
            draw_triplet_card(surf, pad, header_h + pad, width - 2 * pad, card_h, trace_a, idx_a, edges_a, z_bounds, badge=("A", BADGE_A))
            draw_triplet_card(
                surf, pad, header_h + pad + card_h + gap, width - 2 * pad, card_h, trace_b, idx_b, edges_b, z_bounds, badge=("B", BADGE_B)
            )
            proc.stdin.write(surf.finalize().tobytes())
        proc.stdin.close()
        stderr = proc.stderr.read().decode("utf-8", errors="replace") if proc.stderr else ""
        rc = proc.wait()
        if rc != 0:
            raise RuntimeError(f"ffmpeg failed (exit {rc}): {stderr.strip()}")
    finally:
        if proc.poll() is None:
            proc.kill()
            proc.wait()
    return (width, height, total_frames)


# ---------------------------------------------------------------------------
# CLI entrypoint
# ---------------------------------------------------------------------------


def parse_args(argv: list[str] | None = None) -> argparse.Namespace:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("trace", nargs="?", help="Input motion trace JSON (single-clip mode)")
    parser.add_argument("--compare", nargs=2, metavar=("TRACE_A", "TRACE_B"), help="Side-by-side comparison of two motion trace JSON files")
    parser.add_argument("--sheet", type=Path, help="Output diagnostic contact sheet path (.png or .svg)")
    parser.add_argument("--video", type=Path, help="Optional output MP4 video path (requires ffmpeg)")
    parser.add_argument("--frames", type=int, default=6, help="Number of evenly spaced keyframes on the contact sheet (default: 6)")
    parser.add_argument("--width", type=int, default=2040, help="Contact sheet width in pixels (default: 2040)")
    parser.add_argument("--video-width", type=int, default=1560, help="Video width in pixels (default: 1560)")
    parser.add_argument("--title", type=str, default=None, help="Optional custom header title (single mode)")
    parser.add_argument("--label-a", type=str, default=None, help="Optional label for Trace A (compare mode)")
    parser.add_argument("--label-b", type=str, default=None, help="Optional label for Trace B (compare mode)")
    args = parser.parse_args(argv)

    if bool(args.trace) == bool(args.compare):
        parser.error("provide either a single <trace.json> or --compare <trace_a.json> <trace_b.json>")
    if args.sheet is None and args.video is None:
        parser.error("specify at least one of --sheet <out.png|svg> or --video <out.mp4>")
    if args.frames < 1:
        parser.error("--frames must be at least 1")
    return args


def main(argv: list[str] | None = None) -> int:
    args = parse_args(argv)

    if args.compare:
        trace_a = load_trace(args.compare[0])
        trace_b = load_trace(args.compare[1])
        if args.sheet is not None:
            w, h = render_compare_sheet(
                trace_a,
                trace_b,
                args.sheet,
                num_frames=args.frames,
                width=args.width,
                label_a=args.label_a,
                label_b=args.label_b,
            )
            print(f"Wrote compare sheet ({w}x{h}) -> {args.sheet}", flush=True)
        if args.video is not None:
            w, h, n = render_compare_video(
                trace_a,
                trace_b,
                args.video,
                width=args.video_width,
                label_a=args.label_a,
                label_b=args.label_b,
            )
            print(f"Wrote compare video ({w}x{h}, {n} frames) -> {args.video}", flush=True)
    else:
        trace = load_trace(args.trace)
        if args.sheet is not None:
            w, h = render_single_sheet(trace, args.sheet, num_frames=args.frames, width=args.width, title=args.title)
            print(f"Wrote contact sheet ({w}x{h}) -> {args.sheet}", flush=True)
        if args.video is not None:
            w, h, n = render_single_video(trace, args.video, width=args.video_width, title=args.title)
            print(f"Wrote video ({w}x{h}, {n} frames) -> {args.video}", flush=True)
    return 0


if __name__ == "__main__":
    sys.exit(main())
