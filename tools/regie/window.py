"""Connect the player, manual camera and notes. All edits live outside BuildData."""
from PySide6.QtCore import QElapsedTimer, QSignalBlocker, QTimer, Qt, QUrl
from PySide6.QtGui import QColor
from PySide6.QtMultimedia import QAudioOutput, QMediaPlayer
from PySide6.QtWidgets import QApplication, QDoubleSpinBox, QLineEdit, QListWidgetItem, QMessageBox, QPlainTextEdit

from . import notes
from .layout import Layout, icon
from .navigation import Flight, local_motion, world_up
from .renderer import Renderer
from .widgets import GOLD, PURPLE, annotated


class Window(Layout):
    def __init__(self, root, folder, lines_by_scene, book, initial, *, viewer, game="Heaven", film_command="film", scene_sources=None):
        super().__init__(title=game)
        self.root, self.folder, self.lines_by_scene, self.book = root, folder, lines_by_scene, book
        self.viewer, self.game, self.film_command, self.scene_sources = list(viewer), game, film_command, scene_sources
        self.renderer = self.plan = self.active = None
        self.autoplay = self.dirty = False
        self.settle = 0
        self.audio = QAudioOutput(self)
        self.player = QMediaPlayer(self)
        self.player.setAudioOutput(self.audio)
        self.player.positionChanged.connect(self.sync_audio)
        self.timer = QTimer(self, timerType=Qt.PreciseTimer, interval=10)
        self.elapsed = QElapsedTimer()
        self.refine = QTimer(self, singleShot=True, interval=120)
        self.refine.timeout.connect(self.start_settle)
        self.flight = Flight(self)
        self.flight.moved.connect(self.fly)
        self.timer.timeout.connect(self.tick)
        for name in book:
            self.scene.addItem(name, name)
        self.scene.setCurrentIndex(list(book).index(initial))
        self.scene.currentIndexChanged.connect(self.open_scene)
        self.scene.activated.connect(lambda: self.setFocus())
        self.prev_scene.clicked.connect(lambda: self.scene.setCurrentIndex(self.scene.currentIndex()-1))
        self.next_scene.clicked.connect(lambda: self.scene.setCurrentIndex(self.scene.currentIndex()+1))
        self.retry.clicked.connect(self.open_scene)
        self.quality.currentIndexChanged.connect(self.change_quality)
        self.quality.activated.connect(lambda: self.setFocus())
        self.play.clicked.connect(self.toggle)
        self.prev.clicked.connect(lambda: self.seek(self.frame-1))
        self.step.clicked.connect(lambda: self.seek(self.frame+1))
        self.mute.toggled.connect(self.muted)
        self.rate.currentIndexChanged.connect(self.speed_changed)
        self.rate.activated.connect(lambda: self.setFocus())
        self.jump.activated.connect(lambda i: self.seek(self.plan["beats"][i]["in"]))
        self.jump.activated.connect(lambda: self.setFocus())
        self.zoom_in.clicked.connect(lambda: self.timeline.zoom(.5))
        self.zoom_out.clicked.connect(lambda: self.timeline.zoom(2))
        self.fit.clicked.connect(lambda: self.timeline.zoom(self.plan["frames"]))
        self.timeline.scrub.connect(self.seek)
        self.timeline.selected.connect(self.select)
        self.timeline.interval.connect(self.add_note)
        self.range.toggled.connect(self.arm_range)
        self.mark.clicked.connect(self.marker)
        self.items.itemClicked.connect(lambda item: self.select(self.entries[self.items.row(item)]))
        self.editor.textChanged.connect(self.edit)
        self.delete.clicked.connect(self.remove)
        self.undo.clicked.connect(self.restore)
        self.copy.clicked.connect(lambda: self.copy_feedback(False))
        self.copy_all.clicked.connect(lambda: self.copy_feedback(True))
        self.camera_tab.toggled.connect(self.mode)
        self.mode(False)
        self.monitor.toggle.connect(self.toggle)
        self.monitor.paused.connect(lambda: self.pause(refine=False))
        self.monitor.marked.connect(lambda area: self.add_note(self.frame, self.frame, area))
        self.monitor.moved.connect(self.drag)
        self.camera.changed.connect(self.adjust)
        for spin in self.camera.controls.values():
            spin.lineEdit().returnPressed.connect(self.setFocus)
        self.camera.original.clicked.connect(self.adjust)
        self.camera.reset.clicked.connect(self.reset_camera)
        self.camera.capture.clicked.connect(self.marker)
        self.open_scene()

    def open_scene(self):
        if self.dirty and not self.persist():
            with QSignalBlocker(self.scene):
                self.scene.setCurrentIndex(list(self.book).index(self.name))
            return
        self.close_scene()
        self.name = self.scene.currentData()
        self.entries = self.book[self.name]
        self.deleted = []
        self.pending_note = self.view = self.plan = None
        self.monitor.set_image(None)
        self.frame = 0
        self.monitor.start = None
        self.monitor.badge = ""
        self.monitor.message = f"{self.name} wordt voorbereid…"
        self.monitor.update()
        self.info.clear()
        self.beat.clear()
        self.jump.clear()
        self.clock.setText("00:00:00")
        self.total.clear()
        self.timeline.plan = None
        self.timeline.first = None
        self.timeline.notes = self.entries
        self.timeline.update()
        self.feedback_tab.setChecked(True)
        self.range.setChecked(False)
        self.camera.set_values({})
        self.set_active(None)
        self.enable_scene(False)
        self.prev_scene.setEnabled(self.scene.currentIndex() > 0)
        self.next_scene.setEnabled(self.scene.currentIndex()+1 < self.scene.count())
        self.status.setText("Scène laden…")
        self.renderer = Renderer(self.name, self.root, self.viewer)
        self.renderer.ready.connect(self.ready)
        self.renderer.picture.connect(self.picture)
        self.renderer.failed.connect(self.failure)
        self.renderer.progress.connect(self.progress)
        self.renderer.start()

    def close_scene(self):
        self.flight.stop()
        self.stop_settle()
        self.pause(refine=False)
        self.player.setSource(QUrl())
        self.monitor.set_image(None)
        if self.renderer:
            self.renderer.close()
            self.renderer = None

    def closeEvent(self, event):
        if self.dirty and not self.persist():
            event.ignore()
            return
        self.close_scene()

    def enable_scene(self, ready):
        if not ready:
            self.flight.stop()
            self.monitor.start = None
        for widget in (self.transport, self.tracks, self.pages, self.camera_tab, self.monitor):
            widget.setEnabled(ready)

    def progress(self, text):
        if not self.plan:
            self.monitor.message = f"{self.name}\n\n{text}"
            self.monitor.update()

    def failure(self, why):
        self.stop_settle()
        self.autoplay = False
        self.timer.stop()
        self.player.pause()
        self.plan = None
        self.monitor.set_image(None)
        self.enable_scene(False)
        self.monitor.message = "De scène kon niet worden getoond. Probeer opnieuw met de knop naast de scènenaam.\n\n" + why[-500:]
        self.monitor.update()
        self.status.setText("Laden mislukt")

    def ready(self, plan, audio_error):
        self.plan = self.timeline.plan = plan
        self.fps = plan["fps"]
        self.last = plan["frames"] - 1
        self.timeline.left = 0
        self.timeline.length = plan["frames"]
        self.total.setText("/  " + notes.timecode(plan["frames"], self.fps))
        self.mute.setEnabled(not audio_error)
        if not audio_error:
            self.mute.setToolTip("Geluid aan of uit")
            self.player.setSource(QUrl.fromLocalFile(self.renderer.audio))
        else:
            self.mute.setToolTip(audio_error)
        self.lines = self.lines_by_scene.get(self.name, {})
        for beat in plan["beats"]:
            self.jump.addItem(notes.timecode(beat["in"], self.fps) + "   " + beat["id"])
        self.set_frame(0, True)

    def change_quality(self):
        self.setFocus()
        if not self.plan:
            return
        self.stop_settle()
        if self.timer.isActive():
            self.autoplay = True
            self.pause(refine=False)
        # Keep the old image on screen, but wait for the new pixels before capturing a note.
        self.view = None
        self.enable_scene(False)
        self.status.setText("Kwaliteit aanpassen…")
        self.set_frame(self.frame, True)

    def picture(self, view, image, request):
        if not self.plan or request["quality"] != self.quality.currentData():
            return
        if self.timer.isActive():
            self.show_time(view["frame"])
        else:
            dragging = (self.timeline.first is not None or self.monitor.start is not None
                        or self.refine.isActive() or self.settle > 0 or bool(self.flight.held))
            current = self.frame == view["frame"] and self.camera_values() == request["camera"]
            if not current and (self.pending_note or not dragging):
                return
        if not self.view:
            self.enable_scene(True)
            self.status.setText("Lokaal opgeslagen" if self.entries else "Klaar")
            if not self.mute.isEnabled():
                self.status.setText("Geluid niet beschikbaar")
        self.monitor.message = ""
        self.view = view
        self.monitor.set_image(image)
        if "slot" in request and self.renderer:
            self.renderer.shown_slot = request["slot"]
        self.displayed_camera = request["camera"]
        self.monitor.badge = "Cameravoorstel" if request["camera"] else ""
        self.monitor.update()
        if self.pending_note:
            self.commit_note()
        if self.autoplay:
            self.autoplay = False
            self.toggle()
        elif (self.settle > 0 and not self.timer.isActive() and not self.pending_note
              and not self.flight.held and self.monitor.start is None and self.timeline.first is None):
            self.settle -= 1
            if not self.renderer.busy and not self.renderer.pending:
                self.renderer.request(self.frame, self.camera_values(), False, self.quality.currentData())

    def start_settle(self):
        if not self.plan or self.timer.isActive() or self.pending_note or self.flight.held or self.monitor.start is not None:
            return
        self.settle = 4
        if not self.renderer.busy:
            self.renderer.request(self.frame, self.camera_values(), False, self.quality.currentData())

    def stop_settle(self):
        self.refine.stop()
        self.settle = 0

    def camera_values(self):
        return {} if self.camera.original.isChecked() else self.camera.values()

    def set_frame(self, frame, still):
        self.show_time(frame)
        self.renderer.request(self.frame, self.camera_values(), still, self.quality.currentData())

    def show_time(self, frame):
        self.frame = min(self.last, max(0, frame))
        self.timeline.show_frame(self.frame)
        self.clock.setText(notes.timecode(self.frame, self.fps))
        self.info.setText(f"Beeld {self.frame}   ·   {self.fps} fps")
        index = next((i for i, b in enumerate(self.plan["beats"]) if b["in"] <= self.frame < b["out"]), -1)
        self.jump.setCurrentIndex(index)
        text = self.lines.get(self.plan["beats"][index]["id"], "") if index >= 0 else "Overgang"
        self.beat.setText(self.beat.fontMetrics().elidedText(text, Qt.ElideRight, self.beat.maximumWidth()))
        self.beat.setToolTip(text)
        self.monitor.area = self.active["area"] if self.active and self.active["start"] <= self.frame <= self.active["end"] else None

    def seek(self, frame):
        self.stop_settle()
        self.pause(refine=False)
        if self.active and not self.active["start"] <= frame <= self.active["end"]:
            self.set_active(None)
        self.set_frame(frame, self.timeline.first is None)

    def muted(self, muted):
        self.audio.setMuted(muted)
        self.mute.setIcon(icon("mute" if muted else "sound"))

    def speed_changed(self):
        if self.timer.isActive():
            self.pause()
            self.toggle()

    def limits(self):
        if self.loop.isChecked() and self.active and self.active["start"] < self.active["end"] <= self.last:
            return self.active["start"], self.active["end"]
        return 0, self.last

    def toggle(self):
        if self.timer.isActive():
            self.pause()
            return
        start, end = self.limits()
        if not start <= self.frame < end:
            self.set_frame(start, False)
        self.stop_settle()
        self.speed = float(self.rate.currentText()[:-1])
        self.origin = self.frame
        self.player.setPlaybackRate(self.speed)
        self.player.setPosition(round(self.frame * 1000 / self.fps))
        if self.mute.isEnabled():
            self.player.play()
        self.elapsed.start()
        self.timer.start()
        self.play.setIcon(icon("pause", "#102825"))
        self.setFocus()

    def sync_audio(self, ms):
        # Use the sound clock when available, interpolating between sparse position updates.
        if self.timer.isActive() and self.player.isPlaying():
            target = round(ms * self.fps / 1000)
            estimate = self.origin + self.elapsed.elapsed() * self.fps * self.speed / 1000
            if abs(target - estimate) > 2:
                self.origin = target
                self.elapsed.restart()

    def tick(self):
        frame = self.origin + int(self.elapsed.elapsed() * self.fps * self.speed / 1000)
        start, end = self.limits()
        if frame > end:
            self.pause()
            if self.loop.isChecked():
                self.set_frame(start, False)
                self.toggle()
            elif self.continuous.isChecked() and self.next_scene.isEnabled():
                self.autoplay = True
                self.next_scene.click()
            else:
                self.set_frame(end, True)
        elif (frame > self.frame or self.camera_values() != self.displayed_camera) and not self.renderer.busy:
            self.renderer.request(frame, self.camera_values(), False, self.quality.currentData())

    def pause(self, refine=True):
        if self.timer.isActive():
            self.timer.stop()
            self.player.pause()
            self.play.setIcon(icon("play", "#102825"))
            if refine:
                self.set_frame(self.view["frame"], True)

    def mode(self, camera):
        self.flight.stop()
        self.monitor.start = None
        self.pages.setCurrentIndex(int(camera))
        self.monitor.camera = camera
        self.monitor.setCursor(Qt.OpenHandCursor if camera else Qt.CrossCursor)
        self.range.setChecked(False)
        self.setFocus()

    def typing(self):
        return isinstance(self.focusWidget(), (QPlainTextEdit, QDoubleSpinBox, QLineEdit))

    def fly(self, right, forward, vertical):
        if not self.monitor.camera or not self.view or self.typing():
            self.flight.stop()
            return
        mods = QApplication.keyboardModifiers()
        boost = .2 if mods & Qt.ControlModifier else 4 if mods & Qt.ShiftModifier else 1
        step = local_motion(self.camera.values(), right, forward)
        if vertical:
            step += world_up(self.view["original"]) * vertical
        self.translate(step * (self.camera.metres_per_second() * boost))

    def translate(self, step):
        self.move_camera(dict(right=step.x(), forward=step.y(), up=step.z()))

    def drag(self, delta):
        if "fov" in delta:
            spin = self.camera.controls["fov"]
            if spin.value() == spin.minimum():
                delta["fov"] += self.view["original"]["fov"] - spin.value()
        elif "pan" not in delta:
            self.translate(local_motion(self.camera.values(), **delta))
            return
        self.move_camera(delta)

    def move_camera(self, delta):
        if self.camera.nudge(delta) and not self.timer.isActive():
            # During playback tick() already sends the latest pose with each new frame.
            self.settle = 0
            self.refine.start()
            self.renderer.request(self.frame, self.camera_values(), False, self.quality.currentData())

    def reset_camera(self):
        self.flight.stop()
        self.camera.set_values({})
        self.adjust()

    def adjust(self):
        self.flight.stop()
        self.stop_settle()
        if self.sender() is self.camera:
            self.camera.original.setChecked(False)
        if self.plan:
            self.pause(refine=False)
            self.set_frame(self.frame, True)

    def arm_range(self, enabled):
        self.timeline.ranging = enabled
        self.timeline.setCursor(Qt.CrossCursor if enabled else Qt.PointingHandCursor)
        self.hint.setText("Sleep van begin tot eind op de tijdlijn hieronder." if enabled else
                          "Sleep in beeld om een gebied te arceren. Shift + sleep op de tijdlijn voor een tijdvak.")

    def marker(self):
        self.add_note(self.frame, self.frame)

    def add_note(self, start, end, area=None):
        self.flight.stop()
        self.stop_settle()
        self.pause(refine=False)
        self.range.setChecked(False)
        self.pending_note = (start, end, self.camera_values(), area)
        if self.view["frame"] == start and self.displayed_camera == self.camera_values():
            if self.frame != start:
                self.set_frame(start, True)
            self.commit_note()
        else:
            self.status.setText("Beeld vastleggen…")
            self.enable_scene(False)
            self.set_frame(start, True)

    def commit_note(self):
        start, end, camera, area = self.pending_note
        self.pending_note = None
        self.enable_scene(True)
        note = notes.make_note(self.plan, start, end, self.view, camera, area)
        if not annotated(self.monitor.image, area).save(str(self.folder / (note["id"] + ".png"))):
            QMessageBox.warning(self, "Beeld niet opgeslagen", f"Controleer de vrije ruimte in {self.folder}.")
            return
        self.entries.append(note)
        self.entries.sort(key=lambda n: n["start"])
        self.feedback_tab.setChecked(True)
        self.set_active(note)
        self.persist()
        self.editor.setFocus()

    def select(self, note):
        if not self.plan:
            return
        self.pause(refine=False)
        self.feedback_tab.setChecked(True)
        self.camera.set_values(note["camera"])
        self.set_active(note)
        self.set_frame(note["start"], True)
        self.setFocus()
        if note["plan"] != self.plan["key"]:
            self.status.setText("Let op, dit plan is gewijzigd")
        elif not self.dirty:
            self.status.setText("Lokaal opgeslagen")

    def set_active(self, note):
        self.active = self.timeline.active = note
        self.monitor.area = note["area"] if note else None
        self.monitor.update()
        with QSignalBlocker(self.editor):
            self.editor.setPlainText(note["text"] if note else "")
        self.editor.setEnabled(note is not None)
        self.editor.setPlaceholderText("Wat wil je hier veranderen?" if note else "Plaats een marker om te schrijven.")
        self.edit_title.setText(notes.span(note) if note else "Nieuwe notitie")
        self.delete.setVisible(note is not None)
        self.refresh()

    def refresh(self):
        self.items.clear()
        for i, note in enumerate(self.entries):
            kind = "Camera" if note["camera"] else "Gebied" if note["area"] else "Tijdvak" if note["end"] > note["start"] else "Marker"
            text = " ".join(note["text"].split()) or note["at"]
            short = self.items.fontMetrics().elidedText(text, Qt.ElideRight, 252)
            item = QListWidgetItem(f"{notes.span(note)}   ·   {kind}\n{short}")
            item.setForeground(QColor(PURPLE if note["camera"] else GOLD))
            self.items.addItem(item)
            if note is self.active:
                self.items.setCurrentRow(i)
        self.counter.setText(f"Notities   {len(self.entries)}")
        self.undo.setVisible(bool(self.deleted))
        self.copy.setEnabled(bool(self.entries))
        self.copy_all.setEnabled(any(self.book.values()))
        self.timeline.update()

    def edit(self):
        if self.active:
            self.active["text"] = self.editor.toPlainText()
            self.refresh()
            self.persist()

    def remove(self):
        self.entries.remove(self.active)
        self.deleted.append(self.active)
        self.set_active(None)
        self.persist()

    def restore(self):
        note = self.deleted.pop()
        self.entries.append(note)
        self.entries.sort(key=lambda n: n["start"])
        self.select(note)
        self.persist()

    def persist(self):
        try:
            notes.save(self.folder / f"{self.name}.json", self.entries)
        except OSError as error:
            self.dirty = True
            self.status.setText("Opslaan mislukt")
            QMessageBox.warning(self, "Notities niet opgeslagen", str(error))
            return False
        self.dirty = False
        self.status.setText("Lokaal opgeslagen")
        return True

    def copy_feedback(self, all_scenes):
        entries = [n for group in self.book.values() for n in group] if all_scenes else self.entries
        QApplication.clipboard().setText(
            notes.feedback(self.folder, entries, game=self.game, film_command=self.film_command, scene_sources=self.scene_sources)
        )
        self.status.setText("Gekopieerd voor AI")

    def keyPressEvent(self, event):
        if event.key() == Qt.Key_Escape:
            self.flight.stop()
            self.monitor.start = None
            self.range.setChecked(False)
            self.setFocus()
            return
        if self.view and self.plan and not self.pending_note and not self.typing():
            shortcuts = {Qt.Key_C: self.feedback_tab if self.monitor.camera else self.camera_tab}
            if self.monitor.camera:
                shortcuts.update({Qt.Key_R: self.camera.reset, Qt.Key_O: self.camera.original})
            if event.key() in shortcuts and not event.modifiers():
                if not event.isAutoRepeat():
                    shortcuts[event.key()].click()
                return
            if self.monitor.camera and not event.modifiers() & (Qt.AltModifier | Qt.MetaModifier) and self.flight.press(event):
                return
        if self.view and self.plan and not self.pending_note and not self.typing() and not event.modifiers():
            action = {Qt.Key_Space: self.toggle, Qt.Key_M: self.marker, Qt.Key_Left: lambda: self.seek(self.frame-1),
                      Qt.Key_Right: lambda: self.seek(self.frame+1), Qt.Key_Home: lambda: self.seek(0),
                      Qt.Key_End: lambda: self.seek(self.last)}.get(event.key())
            if action:
                action()
                return
        super().keyPressEvent(event)

    def keyReleaseEvent(self, event):
        self.flight.release(event)
        super().keyReleaseEvent(event)

    def focusOutEvent(self, event):
        self.flight.stop()
        self.monitor.start = None
        super().focusOutEvent(event)
