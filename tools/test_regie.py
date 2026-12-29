"""Regie uses strip frames, including answer bridges. No game assets needed."""
import tempfile
import unittest
from pathlib import Path

from tools.regie import notes

PLAN = {"scene": "Take", "fps": 30, "frames": 130, "key": "version",
        "beats": [{"id": "hello", "in": 0, "out": 30}, {"id": "door", "in": 32, "out": 116}],
        "bridges": [{"from": 1, "to": 0, "in": 118, "out": 130}]}
SHOT = dict(eye=[1, 2, 3], forward=[0, 1, 0], up=[0, 0, 1], fov=75)
VIEW = dict(original=SHOT, view=SHOT | dict(eye=[1.25, 2, 3]), place="Studio")


class RegieTests(unittest.TestCase):
    def test_strip_and_holds(self):
        self.assertEqual(notes.timecode(30*60+17, 30), "01:00:17")
        self.assertEqual(notes.anchor(PLAN, 29), "hello +29f")
        self.assertEqual(notes.anchor(PLAN, 30), "tussen twee fragmenten")
        self.assertEqual(notes.anchor(PLAN, 32), "door +0f")
        self.assertEqual(notes.anchor(PLAN, 118), "overgang door naar hello")

    def test_local_round_trip_and_clipboard_include_reproducible_context(self):
        note = notes.make_note(PLAN, 29, 100, VIEW, {"right": .25}, [.1, .2, .3, .4])
        note["text"] = "Draai iets vóór de deur."
        with tempfile.TemporaryDirectory() as folder:
            path = Path(folder) / "Take.json"
            self.assertEqual(notes.read(path), [])
            notes.save(path, [note])
            self.assertEqual(notes.read(path), [note])
            text = notes.feedback(path.parent, [note], game="Sample Game", film_command="sample film")
            for match in ("Sample Game", "sample film", "00:00:29 tot 00:03:10", "hello +29f tot door +68f",
                          "10.00, 20.00, 30.00, 40.00", "1.25000", "Studio", note["id"]+".png",
                          note["text"], "BuildData/Story/Take/montage.json"):
                self.assertIn(match, text)

    def test_plain_marker_has_no_camera_instruction(self):
        note = notes.make_note(PLAN, 36, 36, VIEW, {})
        self.assertEqual(notes.span(note), "00:01:06")
        self.assertNotIn("Voorstel", notes.feedback(Path("/tmp"), [note]))


class RegieDesktopTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        try:
            from PySide6.QtWidgets import QApplication
        except ImportError:
            raise unittest.SkipTest("The optional Regie desktop needs PySide6")
        cls.app = QApplication.instance() or QApplication(["regie", "-platform", "offscreen"])

    def test_launcher_holds_the_notes_lock_until_exit(self):
        from unittest.mock import patch
        from PySide6.QtCore import QLockFile
        from tools.regie import __main__ as launcher

        with tempfile.TemporaryDirectory() as tmp, patch("tools.regie.window.Window") as window, \
                patch("PySide6.QtWidgets.QApplication") as app:
            root = Path(tmp)
            (root / "BuildData/Story/Take").mkdir(parents=True)
            (root / "BuildData/Story/Take/montage.json").write_text("{}\n")
            other = QLockFile(str(root / "Saved/Regie/.lock"))

            def running():
                self.assertFalse(other.tryLock(0))
                return 0

            app.return_value.exec.side_effect = running
            self.assertEqual(launcher.main(["--root", str(root), "--game", "Sample", "--viewer", "game", "regie-view"]), 0)
            window.return_value.show.assert_called_once()
            self.assertTrue(other.tryLock(0))
            try:
                with self.assertRaisesRegex(SystemExit, "Regie is al geopend"):
                    launcher.main(["--root", str(root), "--game", "Sample", "--viewer", "game", "regie-view"])
                window.return_value.show.assert_called_once()
            finally:
                other.unlock()

    def test_quality_switch_keeps_frame_camera_and_notes_and_resumes_playback(self):
        import json
        from unittest.mock import patch
        from PySide6.QtGui import QImage
        from tools.regie.renderer import Renderer
        from tools.regie.window import Window

        plan = PLAN | {"beats": [beat | {"kind": "Cue"} for beat in PLAN["beats"]]}
        with tempfile.TemporaryDirectory() as tmp, patch.object(Renderer, "start"):
            w = Window(Path(tmp), Path(tmp), {"Take": {}}, {"Take": []}, "Take",
                       viewer=["game", "regie-view"], game="Sample", film_command="sample film")
            self.addCleanup(w.close)
            renderer = w.renderer
            # Pre-size both memory-mapped slots to maximum 1080p size, matching regie-view.
            for slot_file in renderer.slot_files:
                slot_file.write_bytes(bytes(480 * 270 * 4))

            def deliver(width):
                request = renderer.busy
                height = width * 9 // 16
                slot = request["slot"]
                data = bytearray(480 * 270 * 4)
                data[:width * height * 4] = bytes([40, 80, 120, 255]) * (width * height)
                renderer.slot_files[slot].write_bytes(data)
                reply = VIEW | dict(frame=request["frame"], size=[width, height], slot=slot)
                with patch.object(renderer.process, "canReadLine", side_effect=[True, False]), \
                        patch.object(renderer.process, "readLine", return_value=b"REGIE " + json.dumps(reply).encode()):
                    renderer.receive()

            with patch.object(renderer.process, "write"):
                renderer.ready.emit(plan, "silent")
                self.assertEqual(renderer.busy["quality"], "fast")
                self.assertEqual(renderer.busy["slot"], 0)
                deliver(160)
                self.assertEqual(renderer.shown_slot, 0)
                w.seek(28)
                self.assertEqual(renderer.busy["slot"], 1)
                deliver(160)
                self.assertEqual(renderer.shown_slot, 1)
                w.mark.click()
                w.editor.setPlainText("Houd dit beeld vast")
                w.camera_tab.click()
                w.camera.controls["right"].setValue(.25)
                deliver(160)
                w.toggle()
                w.quality.setCurrentIndex(1)
                self.assertEqual(renderer.busy["quality"], "normal")
                self.assertFalse(w.timer.isActive())
                w.quality.setCurrentIndex(2)
                self.assertEqual(renderer.pending["quality"], "high")
                w.quality.setCurrentIndex(3)
                deliver(320)
                self.assertIsNone(w.view)
                self.assertEqual(
                    {k: v for k, v in renderer.busy.items() if k != "slot"},
                    dict(frame=28, camera={"right": .25}, still=True, quality="ultra"),
                )
                deliver(480)
                self.assertTrue(w.timer.isActive())
                self.assertEqual(w.frame, 28)
                self.assertEqual(w.active["text"], "Houd dit beeld vast")
                self.assertEqual(w.monitor.image.width(), 480)
                w.pause()
                deliver(480)
                w.camera.capture.click()
                self.assertEqual(QImage(str(Path(tmp) / (w.active["id"] + ".png"))).width(), 480)
                w.quality.setCurrentIndex(0)
                deliver(160)
                self.assertFalse(w.timer.isActive())
                self.assertEqual(w.monitor.image.width(), 160)
                self.assertIs(w.renderer, renderer)
                w.close()

    def test_select_in_timeline_edit_reopen_and_copy(self):
        from unittest.mock import patch
        from PySide6.QtCore import QPoint, Qt
        from PySide6.QtGui import QImage
        from PySide6.QtTest import QTest
        from tools.regie.renderer import Renderer
        from tools.regie.window import Window

        plan = PLAN | {"beats": [beat | {"kind": "Cue"} for beat in PLAN["beats"]]}
        image = QImage(160, 90, QImage.Format_RGBX8888)
        image.fill(Qt.black)

        def render(renderer, frame, camera, still, quality):
            renderer.picture.emit(VIEW | {"frame": frame}, image, {"camera": camera, "frame": frame, "quality": quality, "slot": 0})

        def open_window():
            book = {"Take": notes.read(folder / "Take.json")}
            w = Window(folder, folder, {"Take": {}}, book, "Take",
                       viewer=["game", "regie-view"], game="Sample", film_command="sample film")
            self.addCleanup(w.close)
            w.show()
            self.app.processEvents()
            return w

        with tempfile.TemporaryDirectory() as tmp, patch.object(Renderer, "request", render), \
                patch.object(Renderer, "start", lambda r: r.ready.emit(plan, "silent")):
            folder = Path(tmp)
            w = open_window()
            w.seek(28)
            w.mark.click()
            w.editor.setPlainText("Eerste versie")
            w.seek(40)
            QTest.mouseClick(w.timeline, Qt.LeftButton, Qt.NoModifier, QPoint(round(w.timeline.x(28)), 40))
            self.assertEqual(w.frame, 28)
            w.editor.setPlainText("Tweede versie")
            w.camera_tab.click()
            w.camera.controls["right"].setValue(.25)
            w.camera.capture.click()
            w.editor.setPlainText("Andere hoek")
            w.delete.click()
            self.assertEqual(len(w.entries), 1)
            w.undo.click()
            self.assertEqual(len(w.entries), 2)
            w.close()

            w = open_window()
            self.assertEqual(w.entries[0]["text"], "Tweede versie")
            self.assertEqual(w.entries[1]["camera"], {"right": .25})
            self.assertEqual(len(list(folder.glob("*.png"))), 2)
            w.copy.click()
            self.assertIn("Andere hoek", self.app.clipboard().text())
            self.assertIn("Sample", self.app.clipboard().text())
            w.close()

    def test_camera_navigation_uses_view_axes_and_respects_text_focus(self):
        import math
        from unittest.mock import patch
        from PySide6.QtCore import QPoint, QPointF, Qt
        from PySide6.QtGui import QImage, QWheelEvent
        from PySide6.QtTest import QTest
        from tools.regie.navigation import local_motion, world_up
        from tools.regie.renderer import Renderer
        from tools.regie.window import Window

        # Turning 90 degrees right makes local forward point along the original right axis.
        turned = local_motion({"pan": 90}, forward=1)
        self.assertAlmostEqual(turned.x(), 1.0, places=5)
        self.assertAlmostEqual(turned.y(), 0.0, places=5)
        self.assertAlmostEqual(turned.z(), 0.0, places=5)

        # World up stays vertical even when the original shot is tilted 30 degrees upward.
        pitched = dict(forward=[0, math.cos(math.radians(30)), math.sin(math.radians(30))],
                       up=[0, -math.sin(math.radians(30)), math.cos(math.radians(30))])
        up = world_up(pitched)
        self.assertAlmostEqual(up.x(), 0.0, places=5)
        self.assertAlmostEqual(up.y(), 0.5, places=5)
        self.assertAlmostEqual(up.z(), math.cos(math.radians(30)), places=5)

        plan = PLAN | {"beats": [beat | {"kind": "Cue"} for beat in PLAN["beats"]]}
        image = QImage(160, 90, QImage.Format_RGBX8888)
        image.fill(Qt.black)

        def render(renderer, frame, camera, still, quality):
            renderer.picture.emit(VIEW | {"frame": frame}, image, {"camera": camera, "frame": frame, "quality": quality, "slot": 0})

        with tempfile.TemporaryDirectory() as tmp, patch.object(Renderer, "request", render), \
                patch.object(Renderer, "start", lambda r: r.ready.emit(plan, "silent")):
            w = Window(Path(tmp), Path(tmp), {"Take": {}}, {"Take": []}, "Take",
                       viewer=["game", "regie-view"], game="Sample", film_command="sample film")
            self.addCleanup(w.close)
            w.show()
            self.app.processEvents()

            # C enters camera mode; right-drag turns; W moves in the turned direction.
            QTest.keyClick(w, Qt.Key_C)
            self.assertTrue(w.monitor.camera)
            center = w.monitor.rect().center()
            QTest.mousePress(w.monitor, Qt.RightButton, Qt.NoModifier, center)
            QTest.mouseMove(w.monitor, center + QPoint(600, 0))
            QTest.mouseRelease(w.monitor, Qt.RightButton, Qt.NoModifier, center + QPoint(600, 0))
            self.assertAlmostEqual(w.camera.values()["pan"], 90.0, places=1)

            QTest.keyPress(w, Qt.Key_W)
            QTest.qWait(70)
            QTest.keyRelease(w, Qt.Key_W)
            values = w.camera.values()
            self.assertGreater(values.get("right", 0), 0.05)
            self.assertAlmostEqual(values.get("forward", 0), 0.0, places=2)

            # E moves straight up in world space.
            QTest.keyPress(w, Qt.Key_E)
            QTest.qWait(50)
            QTest.keyRelease(w, Qt.Key_E)
            self.assertGreater(w.camera.values().get("up", 0), 0.05)

            # Ctrl + wheel zooms starting from the original shot FOV (75 -> 72).
            wheel = QWheelEvent(QPointF(center), QPointF(center), QPoint(0, 0), QPoint(0, 120),
                                Qt.NoButton, Qt.ControlModifier, Qt.NoScrollPhase, False)
            w.monitor.wheelEvent(wheel)
            self.assertEqual(w.camera.values()["fov"], 72.0)

            # Playback continues while steering the camera.
            w.toggle()
            self.assertTrue(w.timer.isActive())
            QTest.keyPress(w, Qt.Key_D)
            QTest.qWait(50)
            QTest.keyRelease(w, Qt.Key_D)
            self.assertTrue(w.timer.isActive())
            w.pause()

            # O toggles original preview, R resets.
            QTest.keyClick(w, Qt.Key_O)
            self.assertTrue(w.camera.original.isChecked())
            self.assertEqual(w.camera_values(), {})
            QTest.keyClick(w, Qt.Key_R)
            self.assertEqual(w.camera.values(), {})

            # Typing in a spinbox or feedback editor never moves the camera or switches tabs.
            spin = w.camera.controls["pan"]
            spin.setFocus()
            self.app.processEvents()
            QTest.keyClick(spin, Qt.Key_W)
            QTest.keyClick(spin, Qt.Key_C)
            self.assertTrue(w.monitor.camera)
            self.assertEqual(w.camera.values(), {})

            QTest.keyClick(w, Qt.Key_Escape)
            self.assertFalse(w.typing())
            w.mark.click()
            self.assertIs(w.focusWidget(), w.editor)
            QTest.keyClick(w.editor, Qt.Key_C)
            QTest.keyClick(w.editor, Qt.Key_W)
            self.assertFalse(w.monitor.camera)
            self.assertEqual(w.editor.toPlainText(), "cw")
            w.close()

    def test_hatching_area_and_timeline_range_avoid_blocking_refine_and_cache_pixmap(self):
        from unittest.mock import patch
        from PySide6.QtCore import QPoint, Qt
        from PySide6.QtGui import QImage
        from PySide6.QtTest import QTest
        from tools.regie.renderer import Renderer
        from tools.regie.window import Window

        plan = PLAN | {"beats": [beat | {"kind": "Cue"} for beat in PLAN["beats"]]}
        image = QImage(160, 90, QImage.Format_RGBX8888)
        image.fill(Qt.black)
        requests = []

        def render(renderer, frame, camera, still, quality):
            requests.append((frame, still))
            renderer.picture.emit(VIEW | {"frame": frame}, image, {"camera": camera, "frame": frame, "quality": quality, "slot": 0})

        with tempfile.TemporaryDirectory() as tmp, patch.object(Renderer, "request", render), \
                patch.object(Renderer, "start", lambda r: r.ready.emit(plan, "silent")):
            w = Window(Path(tmp), Path(tmp), {"Take": {}}, {"Take": []}, "Take",
                       viewer=["game", "regie-view"], game="Sample", film_command="sample film")
            self.addCleanup(w.close)
            w.show()
            self.app.processEvents()

            # Dragging an area on the monitor while playing pauses without a blocking still=True refine,
            # and reuses one cached QPixmap across mouse moves.
            w.toggle()
            requests.clear()
            r = w.monitor.bounds()
            start = QPoint(round(r.x() + 40), round(r.y() + 40))
            mid = QPoint(round(r.x() + 120), round(r.y() + 90))
            end = QPoint(round(r.x() + 180), round(r.y() + 130))
            QTest.mousePress(w.monitor, Qt.LeftButton, Qt.NoModifier, start)
            QTest.mouseMove(w.monitor, mid)
            w.monitor.grab()
            cached = w.monitor._pixmap
            self.assertIsNotNone(cached)
            QTest.mouseMove(w.monitor, end)
            w.monitor.grab()
            self.assertIs(w.monitor._pixmap, cached)
            self.assertEqual(requests, [])
            QTest.mouseRelease(w.monitor, Qt.LeftButton, Qt.NoModifier, end)
            self.assertIsNone(w.monitor._pixmap)
            self.assertEqual(len(w.entries), 1)
            self.assertIsNotNone(w.entries[0]["area"])

            # Dragging a range on the timeline skips duplicate frames and does not trigger still=True mid-drag.
            w.toggle()
            requests.clear()
            w.range.setChecked(True)
            x1 = round(w.timeline.x(10))
            x2 = round(w.timeline.x(40))
            QTest.mousePress(w.timeline, Qt.LeftButton, Qt.NoModifier, QPoint(x1, 45))
            QTest.mouseMove(w.timeline, QPoint(x1, 45))
            self.assertEqual(requests, [(10, False)])
            QTest.mouseMove(w.timeline, QPoint(x2, 45))
            self.assertEqual(requests, [(10, False), (40, False)])
            QTest.mouseRelease(w.timeline, Qt.LeftButton, Qt.NoModifier, QPoint(x2, 45))
            self.assertEqual(len(w.entries), 2)
            self.assertEqual((w.entries[1]["start"], w.entries[1]["end"]), (10, 40))
            w.close()

