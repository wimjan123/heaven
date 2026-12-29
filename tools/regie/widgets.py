"""Pictures and timeline use the same coordinates for painting, dragging and export."""
import math

from PySide6.QtCore import QPointF, QRectF, Qt, Signal
from PySide6.QtGui import QBrush, QColor, QFont, QPainter, QPen, QPixmap, QPolygonF
from PySide6.QtWidgets import QWidget

from .notes import timecode

MINT = "#80e3ce"
GOLD = "#ffbc70"
PURPLE = "#c4abff"
GREY = "#a1abb9"


def hatch(painter, rect, color):
    ink = QColor(color)
    painter.fillRect(rect, QBrush(ink, Qt.BDiagPattern))
    ink.setAlpha(45)
    painter.fillRect(rect, ink)
    painter.setPen(QPen(QColor(color), 2))
    painter.setBrush(Qt.NoBrush)
    painter.drawRect(rect)


def box(painter, bounds, area):
    x, y, w, h = area
    hatch(painter, QRectF(bounds.x() + x * bounds.width(), bounds.y() + y * bounds.height(),
                          w * bounds.width(), h * bounds.height()), GOLD)


def annotated(image, area):
    result = image.copy()
    if area:
        with QPainter(result) as painter:
            box(painter, QRectF(result.rect()), area)
    return result


class Monitor(QWidget):
    marked = Signal(list)
    paused = Signal()
    moved = Signal(dict)
    toggle = Signal()

    def __init__(self):
        super().__init__()
        self.setMinimumSize(420, 238)
        self.image = self.area = self.start = self._pixmap = self._pixmap_size = None
        self.camera = False
        self.message = ""
        self.badge = ""

    def set_image(self, image):
        self.image = image
        self._pixmap = self._pixmap_size = None
        self.update()

    def resizeEvent(self, event):
        self._pixmap = self._pixmap_size = None
        super().resizeEvent(event)

    def bounds(self):
        scale = min(self.width() / 16, self.height() / 9)
        return QRectF((self.width() - 16 * scale) / 2, (self.height() - 9 * scale) / 2, 16 * scale, 9 * scale)

    def _draw_image(self, p, r):
        if self.start is not None and not self.camera:
            # Cache the scaled frame once while dragging an area box so mouse moves repaint in <0.2 ms.
            dpr = self.devicePixelRatioF()
            target = (max(1, round(r.width() * dpr)), max(1, round(r.height() * dpr)))
            if self._pixmap is None or self._pixmap_size != target:
                pix = QPixmap(target[0], target[1])
                pix.setDevicePixelRatio(dpr)
                with QPainter(pix) as cache:
                    cache.setRenderHint(QPainter.SmoothPixmapTransform)
                    cache.drawImage(QRectF(0, 0, r.width(), r.height()), self.image)
                self._pixmap = pix
                self._pixmap_size = target
            p.drawPixmap(r.topLeft(), self._pixmap)
        else:
            p.setRenderHint(QPainter.SmoothPixmapTransform)
            p.drawImage(r, self.image)

    def paintEvent(self, event):
        with QPainter(self) as p:
            p.fillRect(self.rect(), QColor("#090b0e"))
            r = self.bounds()
            if self.image:
                self._draw_image(p, r)
                if self.area:
                    box(p, r, self.area)
                if self.badge:
                    badge = QRectF(r.x() + 14, r.y() + 14, 122, 26)
                    p.fillRect(badge, QColor(16, 16, 24, 215))
                    p.setPen(QColor(PURPLE))
                    p.drawText(badge, Qt.AlignCenter, self.badge)
            if self.message:
                p.setPen(QColor(GREY))
                p.drawText(self.rect().adjusted(40, 10, -40, -10), Qt.AlignCenter | Qt.TextWordWrap, self.message)

    def mousePressEvent(self, event):
        if not self.image or not self.bounds().contains(event.position()):
            return
        if event.button() != Qt.LeftButton and not (self.camera and event.button() in (Qt.MiddleButton, Qt.RightButton)):
            return
        self.window().setFocus()
        self.start = self.last = event.position()
        self.dragged = False
        self.previous_area = self.area
        self.truck = event.button() == Qt.MiddleButton or (event.button() == Qt.LeftButton and bool(event.modifiers() & Qt.ShiftModifier))

    def mouseMoveEvent(self, event):
        if self.start is None:
            return
        r = self.bounds()
        point = event.position()
        if not self.camera and not self.dragged and (point - self.start).manhattanLength() >= 4:
            self.dragged = True
            self.paused.emit()
        d = point - self.last
        self.last = point
        if self.camera:
            scale = .2 if event.modifiers() & Qt.ControlModifier else 1
            if self.truck:
                self.moved.emit(dict(right=d.x() * .01 * scale, up=-d.y() * .01 * scale))
            else:
                self.moved.emit(dict(pan=d.x() * .15 * scale, tilt=-d.y() * .15 * scale))
        else:
            rect = QRectF(self.start, point).normalized().intersected(r)
            self.area = [(rect.x()-r.x()) / r.width(), (rect.y()-r.y()) / r.height(),
                         rect.width() / r.width(), rect.height() / r.height()]
            self.update()

    def mouseReleaseEvent(self, event):
        if self.start is None:
            return
        click = (self.start - event.position()).manhattanLength() < 4
        self.start = None
        self._pixmap = self._pixmap_size = None
        if not self.camera:
            if click:
                self.area = self.previous_area
                self.toggle.emit()
            elif self.area and min(self.area[2:]) > .005:
                self.marked.emit(self.area)
            else:
                self.area = self.previous_area
                self.update()

    def wheelEvent(self, event):
        if self.camera and self.image:
            steps = event.angleDelta().y() / 120
            if event.modifiers() & Qt.ControlModifier:
                self.moved.emit(dict(fov=-steps * 3))
            else:
                self.moved.emit(dict(forward=steps * (.5 if event.modifiers() & Qt.ShiftModifier else .1)))


class Timeline(QWidget):
    scrub = Signal(int)
    interval = Signal(int, int)
    selected = Signal(object)

    def __init__(self):
        super().__init__()
        self.setFixedHeight(118)
        self.setMouseTracking(True)
        self.setCursor(Qt.PointingHandCursor)
        self.plan = self.active = self.first = None
        self.notes = []
        self.frame = self.left = 0
        self.length = 1
        self.ranging = False

    def x(self, frame):
        return 12 + (frame - self.left) / self.length * (self.width()-24)

    def at(self, x):
        frame = round((x-12) / (self.width()-24) * self.length) + self.left
        return min(self.plan["frames"] - 1, max(0, frame))

    def show_frame(self, frame):
        self.frame = frame
        if not self.left <= frame < self.left + self.length:
            self.left = min(self.plan["frames"]-self.length, max(0, frame - self.length // 4))
        self.update()

    def zoom(self, factor, center=None):
        if not self.plan:
            return
        center = self.frame if center is None else center
        old = self.length
        self.length = min(self.plan["frames"], max(self.plan["fps"], round(old * factor)))
        left = center - (center - self.left) * self.length / old
        self.left = max(0, min(self.plan["frames"] - self.length, round(left)))
        self.update()

    def wheelEvent(self, event):
        if self.plan:
            self.zoom(.65 if event.angleDelta().y() > 0 else 1.5, self.at(event.position().x()))

    def hit(self, point):
        if 28 <= point.y() <= 63:
            for note in reversed(self.notes):
                if self.x(note["start"])-7 <= point.x() <= self.x(note["end"])+7:
                    return note

    def mousePressEvent(self, event):
        if not self.plan or event.button() != Qt.LeftButton:
            return
        point = event.position()
        self.drag_range = self.ranging or bool(event.modifiers() & Qt.ShiftModifier)
        if not self.drag_range and (note := self.hit(point)):
            self.selected.emit(note)
            return
        self.first = self.at(point.x())
        self.scrub.emit(self.first)

    def mouseMoveEvent(self, event):
        if not self.plan:
            return
        at = self.at(event.position().x())
        if self.first is not None:
            if at != self.frame:
                self.scrub.emit(at)
        else:
            note = self.hit(event.position())
            label = note["text"] if note else next((b["id"] for b in self.plan["beats"] if b["in"] <= at < b["out"]), "")
            self.setToolTip(timecode(at, self.plan["fps"]) + "  " + label)

    def mouseReleaseEvent(self, event):
        if self.first is None:
            return
        first, self.first = self.first, None
        if self.drag_range:
            self.interval.emit(*sorted([first, self.at(event.position().x())]))
        else:
            self.scrub.emit(self.at(event.position().x()))
        self.update()

    def paintEvent(self, event):
        if not self.plan:
            return
        fps = self.plan["fps"]
        with QPainter(self) as p:
            p.setRenderHint(QPainter.Antialiasing)
            p.setFont(QFont("monospace", 8))
            step = next(s for s in (1, 2, 5, 10, 15, 30, 60, 120, 300, 600, 3600) if self.x(s*fps)-self.x(0) >= 74)
            p.fillRect(12, 31, self.width()-24, 31, QColor("#20252d"))
            for sec in range(0, math.ceil((self.left+self.length)/fps), step):
                x = round(self.x(sec * fps))
                if x < 10:
                    continue
                p.setPen(QColor(GREY))
                if x < self.width()-42:
                    p.drawText(x, 15, f"{sec//60:02}:{sec%60:02}")
                p.setPen(QColor("#464e59"))
                p.drawLine(x, 22, x, 62)
                for part in range(1, 5):
                    tick = round(self.x((sec + step * part / 5) * fps))
                    p.drawLine(tick, 26, tick, 30)
            p.save()
            p.setClipRect(4, 0, self.width()-8, self.height())
            p.setFont(self.font())
            for beat in self.plan["beats"]:
                x, stop = self.x(beat["in"]), self.x(beat["out"])
                if stop < 12 or x > self.width() - 12 or x == stop:
                    continue
                color = {"Line": "#304d61", "Choice": "#564269", "Cue": "#294945"}[beat["kind"]]
                x = max(x, 12)
                rect = QRectF(x, 66, max(min(stop, self.width()-12)-x-1.6, 1), 29)
                p.setPen(Qt.NoPen)
                p.setBrush(QColor(color))
                p.drawRoundedRect(rect, 3, 3)
                if rect.width() > 44:
                    p.setPen(QColor("#dcf0ee"))
                    text = p.fontMetrics().elidedText(beat["id"].replace("_", " "), Qt.ElideRight, int(rect.width()-12))
                    p.drawText(rect.adjusted(6, 0, -6, 0), Qt.AlignVCenter, text)
            for note in self.notes:
                x, stop = self.x(note["start"]), self.x(note["end"])
                color = PURPLE if note["camera"] else GOLD
                if stop > x:
                    hatch(p, QRectF(x, 34, max(2, stop-x), 24), color)
                p.setPen(QPen(QColor("#ffffff"), 1.5) if note is self.active else Qt.NoPen)
                p.setBrush(QColor(color))
                p.drawPolygon(QPolygonF([QPointF(x+a, 33+b) for a, b in ((-6, 0), (6, 0), (6, 13), (0, 19), (-6, 13))]))
            if self.first is not None and self.drag_range:
                a, b = sorted([self.x(self.frame), self.x(self.first)])
                hatch(p, QRectF(a, 33, b-a, 26), GOLD)
            p.restore()
            x = round(self.x(self.frame))
            p.setPen(QPen(QColor(MINT), 2))
            p.drawLine(x, 25, x, 98)
            p.setBrush(QColor(MINT))
            p.drawPolygon(QPolygonF([QPointF(x-5, 20), QPointF(x+5, 20), QPointF(x, 27)]))
            p.setPen(Qt.NoPen)
            p.setBrush(QColor("#303641"))
            p.drawRoundedRect(QRectF(12, 105, self.width()-24, 4), 2, 2)
            scale = (self.width()-24) / self.plan["frames"]
            p.setBrush(QColor("#778290"))
            p.drawRoundedRect(QRectF(12+self.left*scale, 105, self.length*scale, 4), 2, 2)
