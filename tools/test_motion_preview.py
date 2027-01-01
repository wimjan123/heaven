"""Fast, self-contained unit tests for tools/motion_preview.py."""

from __future__ import annotations

import contextlib
import io
import json
import math
from pathlib import Path
import sys
import tempfile
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parent))
import motion_preview as mp  # noqa: E402


def make_synthetic_trace(
    *,
    frames: int = 12,
    fps: float = 30.0,
    with_physics: bool = False,
    slide_mm: float = 1.2,
    below_mm: float = 0.0,
    source: str = "synthetic_walk",
) -> dict:
    """Build a minimal valid motion trace matching inspect_take.rs JSON output."""
    names = [
        "root",
        "pelvis",
        "spine_01",
        "head",
        "thigh_l",
        "calf_l",
        "foot_l",
        "ball_l",
        "thigh_r",
        "calf_r",
        "foot_r",
        "ball_r",
        "upperarm_l",
        "lowerarm_l",
        "hand_l",
        "index_01_l",
        "index_02_l",
        "upperarm_r",
        "lowerarm_r",
        "hand_r",
    ]
    parents = [
        None,
        0,
        1,
        2,
        1,
        4,
        5,
        6,
        1,
        8,
        9,
        10,
        2,
        12,
        13,
        14,
        15,
        2,
        17,
        18,
    ]
    frame_rows = []
    physics_frames = []
    for i in range(frames):
        t = i / fps
        y = -0.7 * t
        x_sway = 0.03 * math.sin(2.0 * math.pi * i / max(1, frames - 1))
        l_lift = 0.08 * max(0.0, math.sin(2.0 * math.pi * i / max(1, frames - 1)))
        r_lift = 0.08 * max(0.0, -math.sin(2.0 * math.pi * i / max(1, frames - 1)))
        bones = [
            [0.0, 0.0, 0.0],
            [x_sway, y, 0.92],
            [x_sway, y, 1.35],
            [x_sway, y, 1.65],
            [x_sway + 0.09, y, 0.87],
            [x_sway + 0.09, y - 0.02, 0.47],
            [0.09, y - 0.04, 0.08 + l_lift],
            [0.09, y - 0.17, 0.01 + l_lift],
            [x_sway - 0.09, y, 0.87],
            [x_sway - 0.09, y + 0.02, 0.47],
            [-0.09, y + 0.04, 0.08 + r_lift],
            [-0.09, y - 0.09, 0.01 + r_lift],
            [x_sway + 0.17, y, 1.40],
            [x_sway + 0.17, y + 0.02, 1.12],
            [x_sway + 0.17, y - 0.02, 0.88],
            [x_sway + 0.17, y - 0.03, 0.80],
            [x_sway + 0.17, y - 0.03, 0.76],
            [x_sway - 0.17, y, 1.40],
            [x_sway - 0.17, y - 0.02, 1.12],
            [x_sway - 0.17, y - 0.06, 0.88],
        ]
        l_touch = l_lift < 0.005
        r_touch = r_lift < 0.005
        frame_rows.append(
            {
                "index": i,
                "time_s": round(t, 5),
                "bones": bones,
                "pelvis": bones[1],
                "com": [x_sway, y, 0.96],
                "com_ground": [x_sway, y, 0.0],
                "heading_rad": 0.0,
                "soles": {
                    "left_heel": [0.09, y - 0.04, l_lift - below_mm / 1000.0],
                    "left_ball": [0.09, y - 0.17, l_lift],
                    "right_heel": [-0.09, y + 0.04, r_lift],
                    "right_ball": [-0.09, y - 0.09, r_lift],
                },
                "touch": {
                    "bits": (5 if l_touch else 0) | (10 if r_touch else 0),
                    "left_heel": l_touch,
                    "left_ball": l_touch,
                    "right_heel": r_touch,
                    "right_ball": r_touch,
                },
            }
        )
        physics_frames.append({"zmp": [x_sway * 0.8, y, 0.0], "ghost_force_n": 12.5})

    physics = (
        {
            "ghost_force_mean_n": 11.4,
            "ghost_force_max_n": 19.8,
            "zmp_margin_min_mm": 18.5,
            "zmp_outside_pct": 0.0,
            "frames": physics_frames,
        }
        if with_physics
        else None
    )

    return {
        "version": 1,
        "source": source,
        "fps": fps,
        "frame_count": frames,
        "duration_s": round((frames - 1) / fps, 5),
        "ground_z": 0.0,
        "axes": {"left": "+X", "ahead": "-Y", "up": "+Z"},
        "touches_inferred": False,
        "skeleton": {
            "names": names,
            "parents": parents,
            "key_bones": {
                "root": 0,
                "pelvis": 1,
                "chest": 2,
                "head": 3,
                "foot_l": 6,
                "ball_l": 7,
                "foot_r": 10,
                "ball_r": 11,
            },
        },
        "measure": {
            "slide_median_mm": slide_mm * 0.5,
            "slide_worst_mm": slide_mm,
            "slide_worst_s": 0.2,
            "ground_penetration_mm": below_mm,
            "joint_limit_excess_deg": 0.0,
            "joint_limit_bone": "",
            "jolt_max_cm": 3.4,
            "jolt_bone": "the left foot",
            "jolt_at_s": 0.13,
            "summary": "synthetic summary",
        },
        "physics": physics,
        "frames": frame_rows,
    }


class MotionPreviewTests(unittest.TestCase):
    def test_projections_respect_heaven_engine_axes(self):
        vp = mp.Viewport(0, 0, 300, 300)
        z_bounds = (-0.1, 1.9)

        # Front view: +X (character left) maps to larger screen_x; +Z maps to smaller screen_y (up).
        front = mp.Projector("front", vp, (0.0, 0.0), z_bounds, 0.0)
        p0 = front.project((0.0, 0.0, 0.5))
        p_left = front.project((0.5, 0.0, 0.5))
        p_up = front.project((0.0, 0.0, 1.5))
        assert p0 and p_left and p_up
        self.assertGreater(p_left[0], p0[0])
        self.assertLess(p_up[1], p0[1])

        # Side view: -Y (ahead) maps to larger screen_x; +Z maps up.
        side = mp.Projector("side", vp, (0.0, 0.0), z_bounds, 0.0)
        s0 = side.project((0.0, 0.0, 0.5))
        s_ahead = side.project((0.0, -0.5, 0.5))
        s_up = side.project((0.0, 0.0, 1.5))
        assert s0 and s_ahead and s_up
        self.assertGreater(s_ahead[0], s0[0])
        self.assertLess(s_up[1], s0[1])

        # Perspective view: character points are in front of camera; point behind camera returns None.
        persp = mp.Projector("persp", vp, (0.0, 0.0), z_bounds, 0.0)
        self.assertIsNotNone(persp.project((0.0, 0.0, 1.0)))
        behind = (persp.eye[0] - persp.fwd[0] * 2.0, persp.eye[1] - persp.fwd[1] * 2.0, persp.eye[2] - persp.fwd[2] * 2.0)
        self.assertIsNone(persp.project(behind))

    def test_edges_skip_root_tether_and_fine_finger_tips(self):
        trace = make_synthetic_trace()
        edges = mp.build_edges(trace["skeleton"])
        names = trace["skeleton"]["names"]
        pairs = {(names[p], names[c]) for p, c, _, _ in edges}
        self.assertNotIn(("root", "pelvis"), pairs)
        self.assertNotIn(("index_01_l", "index_02_l"), pairs)
        self.assertIn(("pelvis", "spine_01"), pairs)
        self.assertIn(("thigh_l", "calf_l"), pairs)
        self.assertIn(("hand_l", "index_01_l"), pairs)

    def test_measure_pills_include_optional_physics_and_zmp(self):
        plain = make_synthetic_trace(with_physics=False)
        plain_labels = [p.label for p in mp.measure_pills(plain)]
        self.assertEqual(plain_labels, ["SLIDE", "GROUND", "LIMITS", "JOLT"])
        self.assertIsNone(mp.frame_zmp(plain, 0))

        with_phys = make_synthetic_trace(with_physics=True)
        phys_labels = [p.label for p in mp.measure_pills(with_phys)]
        self.assertEqual(phys_labels, ["SLIDE", "GROUND", "LIMITS", "JOLT", "GHOST", "ZMP"])
        zmp = mp.frame_zmp(with_phys, 2)
        self.assertIsNotNone(zmp)
        self.assertEqual(len(zmp), 3)

    def test_svg_single_and_compare_sheets_render_without_pillow(self):
        with tempfile.TemporaryDirectory() as tmp:
            tmp_path = Path(tmp)
            trace_a = make_synthetic_trace(source="raw_clip", slide_mm=18.5, below_mm=6.0)
            trace_b = make_synthetic_trace(source="tracked_clip", with_physics=True, slide_mm=0.4, below_mm=0.0)

            svg_single = tmp_path / "single.svg"
            w, h = mp.render_single_sheet(trace_b, svg_single, num_frames=4, width=1200)
            self.assertEqual(w, 1200)
            self.assertGreater(h, 400)
            text = svg_single.read_text(encoding="utf-8")
            self.assertIn("<svg ", text)
            self.assertIn("FRONT", text)
            self.assertIn("SIDE", text)
            self.assertIn("3/4", text)
            self.assertIn("GHOST", text)
            self.assertIn("ZMP", text)

            svg_cmp = tmp_path / "compare.svg"
            cw, ch = mp.render_compare_sheet(trace_a, trace_b, svg_cmp, num_frames=3, width=1200, label_a="Raw", label_b="Tracked")
            self.assertEqual(cw, 1200)
            self.assertGreater(ch, 500)
            ctext = svg_cmp.read_text(encoding="utf-8")
            self.assertIn("Raw", ctext)
            self.assertIn("Tracked", ctext)

    @unittest.skipUnless(mp.HAS_PIL, "Pillow not installed")
    def test_png_single_and_compare_sheets_via_cli(self):
        with tempfile.TemporaryDirectory() as tmp:
            tmp_path = Path(tmp)
            a_path = tmp_path / "a.json"
            b_path = tmp_path / "b.json"
            a_path.write_text(json.dumps(make_synthetic_trace(source="before", slide_mm=15.0)), encoding="utf-8")
            b_path.write_text(json.dumps(make_synthetic_trace(source="after", with_physics=True, slide_mm=0.2)), encoding="utf-8")

            single_png = tmp_path / "single.png"
            with contextlib.redirect_stdout(io.StringIO()):
                rc = mp.main([str(b_path), "--sheet", str(single_png), "--frames", "4", "--width", "1000"])
            self.assertEqual(rc, 0)
            raw = single_png.read_bytes()
            self.assertTrue(raw.startswith(b"\x89PNG\r\n\x1a\n"))
            self.assertGreater(len(raw), 4000)

            cmp_png = tmp_path / "compare.png"
            with contextlib.redirect_stdout(io.StringIO()):
                rc = mp.main(["--compare", str(a_path), str(b_path), "--sheet", str(cmp_png), "--frames", "2", "--width", "1000"])
            self.assertEqual(rc, 0)
            craw = cmp_png.read_bytes()
            self.assertTrue(craw.startswith(b"\x89PNG\r\n\x1a\n"))
            self.assertGreater(len(craw), 4000)

    @unittest.skipUnless(mp.HAS_PIL, "Pillow not installed")
    def test_missing_ffmpeg_still_writes_sheet_and_fails_clearly(self):
        with tempfile.TemporaryDirectory() as tmp:
            tmp_path = Path(tmp)
            trace_path = tmp_path / "trace.json"
            trace_path.write_text(json.dumps(make_synthetic_trace()), encoding="utf-8")
            sheet_svg = tmp_path / "sheet.svg"
            video_mp4 = tmp_path / "out.mp4"

            with patch.object(mp.shutil, "which", return_value=None):
                with contextlib.redirect_stdout(io.StringIO()), self.assertRaisesRegex(SystemExit, "ffmpeg"):
                    mp.main([str(trace_path), "--sheet", str(sheet_svg), "--video", str(video_mp4), "--frames", "2", "--width", "900"])
            self.assertTrue(sheet_svg.is_file())
            self.assertFalse(video_mp4.exists())


if __name__ == "__main__":
    unittest.main()
