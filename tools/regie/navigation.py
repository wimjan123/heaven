"""Move in the current view, store the result in the original shot's coordinates."""
from PySide6.QtCore import QElapsedTimer, QObject, Qt, QTimer, Signal
from PySide6.QtGui import QQuaternion, QVector3D


def local_motion(angles, right=0, forward=0, up=0):
    # Same axes and multiplication order as Adjustment::apply in regie.rs.
    turn = (QQuaternion.fromAxisAndAngle(0, 0, 1, -angles.get("pan", 0))
            * QQuaternion.fromAxisAndAngle(1, 0, 0, angles.get("tilt", 0))
            * QQuaternion.fromAxisAndAngle(0, 1, 0, angles.get("roll", 0)))
    return turn.rotatedVector(QVector3D(right, forward, up))


def world_up(shot):
    forward, up = QVector3D(*shot["forward"]), QVector3D(*shot["up"])
    return QVector3D(QVector3D.crossProduct(forward, up).z(), forward.z(), up.z())


class Flight(QObject):
    moved = Signal(float, float, float)
    keys = {Qt.Key_W, Qt.Key_A, Qt.Key_S, Qt.Key_D, Qt.Key_Q, Qt.Key_E}

    def __init__(self, parent):
        super().__init__(parent)
        self.held = set()
        self.timer = QTimer(self, timerType=Qt.PreciseTimer, interval=16)
        self.clock = QElapsedTimer()
        self.timer.timeout.connect(self.step)

    def press(self, event):
        key = event.key()
        if key not in self.keys:
            return False
        if not event.isAutoRepeat():
            self.held.add(key)
            if not self.timer.isActive():
                self.first = True
                self.clock.start()
                self.timer.start()
                self.step()
        return True

    def release(self, event):
        if event.key() in self.held and not event.isAutoRepeat():
            # A brief tap should still move the camera, even between timer ticks.
            self.step()
            self.held.remove(event.key())
            if not self.held:
                self.timer.stop()

    def step(self):
        k = self.held
        direction = QVector3D((Qt.Key_D in k) - (Qt.Key_A in k),
                              (Qt.Key_W in k) - (Qt.Key_S in k),
                              (Qt.Key_E in k) - (Qt.Key_Q in k))
        seconds = min(max(self.clock.restart(), 16 if self.first else 0), 50) / 1000
        self.first = False
        if not direction.isNull() and seconds:
            self.moved.emit(*(direction.normalized() * seconds).toTuple())

    def stop(self):
        self.timer.stop()
        self.held.clear()
