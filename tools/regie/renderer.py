"""One render in flight over two memory-mapped RGBA slots. Zero per-frame file reads or image copies."""
import json
import mmap
import os
from pathlib import Path
import signal
import tempfile

from PySide6.QtCore import QObject, QProcess, Signal
from PySide6.QtGui import QImage

SLOTS = 2


class Renderer(QObject):
    ready = Signal(object, str)
    picture = Signal(object, QImage, object)
    failed = Signal(str)
    progress = Signal(str)

    def __init__(self, scene, root, viewer):
        super().__init__()
        self.scene = scene
        self.root = root
        self.viewer = list(viewer)
        self.temp = tempfile.TemporaryDirectory(prefix="heaven-regie-")
        self.audio = str(Path(self.temp.name) / "strip.wav")
        self.pending = self.busy = None
        self.log = ""
        self.slot_files = [Path(self.temp.name) / f"picture-{i}.rgba" for i in range(SLOTS)]
        self._mapped = [None] * SLOTS
        self.shown_slot = SLOTS - 1
        self.process = QProcess(self)
        self.process.setUnixProcessParameters(QProcess.UnixProcessFlag.CreateNewSession)
        self.process.setWorkingDirectory(str(root))
        self.process.readyReadStandardOutput.connect(self.receive)
        self.process.readyReadStandardError.connect(self.diagnostic)
        self.process.finished.connect(self.finished)
        self.process.errorOccurred.connect(self.error)

    def start(self):
        self.process.start(self.viewer[0], [*self.viewer[1:], self.scene, self.temp.name])

    def diagnostic(self):
        message = bytes(self.process.readAllStandardError()).decode(errors="replace")
        self.log = (self.log + message)[-2400:]
        for line in message.splitlines():
            if line.startswith("REGIE "):
                self.progress.emit(line[6:])

    def error(self, code):
        if code == QProcess.ProcessError.FailedToStart:
            self.failed.emit(self.process.errorString())

    def finished(self, code, status):
        self.failed.emit(self.log.strip() or f"De weergave is gestopt (code {code}).")

    def _release_slot(self, slot):
        entry = self._mapped[slot]
        if entry is None:
            return
        self._mapped[slot] = None
        fh, mm, mv = entry
        # Callers must drop any QImage backed by this slot before calling close();
        # PySide6 does not hold a Python buffer lock on mmap.
        mv.release()
        mm.close()
        fh.close()

    def _map_slot(self, slot, needed):
        if not 0 <= slot < SLOTS:
            raise ValueError(f"Ongeldige beeldslot {slot}.")
        entry = self._mapped[slot]
        if entry is not None and len(entry[1]) >= needed:
            return entry[2]
        self._release_slot(slot)
        path = self.slot_files[slot]
        if not path.is_file() or path.stat().st_size < needed:
            raise ValueError("Onvolledig beeld ontvangen.")
        fh = path.open("rb")
        mm = mmap.mmap(fh.fileno(), 0, access=mmap.ACCESS_READ)
        mv = memoryview(mm)
        self._mapped[slot] = (fh, mm, mv)
        return mv

    def close(self):
        self.process.blockSignals(True)
        self.process.closeWriteChannel()
        if self.process.state() != QProcess.NotRunning and not self.process.waitForFinished(2000):
            # Also cancel this view's planner/build if a new scene was selected during startup.
            try:
                if pid := self.process.processId():
                    os.killpg(pid, signal.SIGTERM)
            except ProcessLookupError:
                pass
            self.process.waitForFinished(1500)
        for slot in range(SLOTS):
            self._release_slot(slot)
        self.temp.cleanup()

    def request(self, frame, camera, still, quality):
        request = dict(frame=frame, camera=camera, still=still, quality=quality)
        if self.busy:
            self.pending = request
        else:
            request["slot"] = (self.shown_slot + 1) % SLOTS
            self.busy = request
            self.process.write((json.dumps(request) + "\n").encode())

    def receive(self):
        # The renderer writes only into the requested slot, which is never the currently displayed slot.
        while self.process.canReadLine():
            line = bytes(self.process.readLine())
            if not line.startswith(b"REGIE "):
                continue
            try:
                reply = json.loads(line[6:])
                if "key" in reply:
                    plan = json.loads((self.root / "Saved/Scenes" / self.scene / "plan.json").read_text())
                    if plan["key"] != reply["key"] or plan["scene"] != self.scene or plan["frames"] <= 0:
                        raise ValueError("Het scèneplan is veranderd. Open de scène opnieuw.")
                    self.ready.emit(plan, reply["audioError"] or "")
                else:
                    width, height = reply["size"]
                    slot = reply.get("slot", 0)
                    view = self._map_slot(slot, width * height * 4)
                    image = QImage(view, width, height, width * 4, QImage.Format_RGBX8888)
                    request, self.busy = self.busy, None
                    self.picture.emit(reply, image, request)
                    if self.pending:
                        pending, self.pending = self.pending, None
                        self.request(**pending)
            except (OSError, ValueError, KeyError) as error:
                self.failed.emit(str(error))
                return
