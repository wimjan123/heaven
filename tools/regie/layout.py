"""Desktop controls for the director's monitor."""
from PySide6.QtCore import QSignalBlocker, Qt, Signal
from PySide6.QtGui import QIcon, QPainter, QPixmap
from PySide6.QtSvg import QSvgRenderer
from PySide6.QtWidgets import (
    QComboBox, QDoubleSpinBox, QGridLayout, QHBoxLayout, QLabel, QListWidget,
    QPlainTextEdit, QPushButton, QSlider, QStackedWidget, QVBoxLayout, QWidget,
)

from .widgets import GOLD, MINT, PURPLE, Monitor, Timeline

STYLE = """
QWidget { font: 13px "Noto Sans"; color: #e7ecf2; }
QWidget#main, QMenu, QComboBox QAbstractItemView { background: #14171c; }
QWidget#bar, QWidget#side { background: #1b1f26; }
QWidget#tracks { background: #171b21; border-top: 1px solid #323843; }
QLabel#brand { font-size: 19px; font-weight: 700; }
QLabel#dim { color: #a7b0be; font-size: 12px; }
QLabel#time { font: bold 15px monospace; color: #80e3ce; }
QLabel#heading { font-size: 13px; font-weight: 600; }
QLabel#keys { background: #29333c; border-radius: 4px; padding: 3px 6px; color: #a4efdf; font: bold 12px monospace; }
QSlider::groove:horizontal { height: 4px; background: #39414d; border-radius: 2px; }
QSlider::sub-page:horizontal { background: #65b7ad; border-radius: 2px; }
QSlider::handle:horizontal { background: #80e3ce; width: 12px; margin: -4px 0; border-radius: 6px; }
QPushButton, QComboBox, QDoubleSpinBox {
    min-height: 31px; border: 1px solid #39414d; border-radius: 6px; background: #252b34; padding: 0 9px;
}
QPushButton { font-weight: 550; }
QPushButton#flat { background: transparent; border-color: transparent; }
QPushButton:hover, QPushButton#flat:hover, QComboBox:hover { background: #303844; }
QPushButton:checked, QPushButton#flat:checked { color: #98efdf; background: #2a4848; border-color: #42706a; }
QPushButton#primary { background: #80e3ce; border-color: #80e3ce; color: #112725; font-weight: 650; }
QPushButton#primary:hover { background: #a1f2e3; }
QPushButton:disabled, QPushButton#primary:disabled { background: #272d34; color: #8d98a3; border-color: #353c47; }
QComboBox, QDoubleSpinBox { selection-background-color: #3a5b61; }
QDoubleSpinBox { min-height: 27px; }
QComboBox QAbstractItemView { selection-background-color: #32484c; padding: 4px; }
QComboBox#scene { font-size: 14px; font-weight: 600; min-width: 154px; }
QPlainTextEdit, QListWidget { background: #15191f; border: 1px solid #303741; border-radius: 6px; padding: 6px; }
QPlainTextEdit:focus, QDoubleSpinBox:focus { border-color: #80e3ce; }
QListWidget { padding: 0; background: transparent; border: 0; outline: 0; }
QListWidget::item { padding: 10px 8px; border-bottom: 1px solid #303642; }
QListWidget::item:selected { background: #263b40; border-radius: 5px; }
QListWidget::item:hover { background: #2d343d; }
QToolTip { color: #f0f3f5; background: #242a32; border: 1px solid #555f70; padding: 5px; }
"""
PATHS = {
    "slate": "M3 9h18v12H3z M3 9 2 5l18-3 1 4z M7 5l3 3m4-4 3 3 M8 14l3-4m4 4 3-4 M3 14h18",
    "back": "M14 5l-7 7 7 7", "next": "M10 5l7 7-7 7",
    "prev": "M5 5v14 M18 5 8 12l10 7z", "step": "M19 5v14 M6 5l10 7-10 7z",
    "play": "M6 4l13 8-13 8z", "pause": "M6 4h4v16H6z M14 4h4v16h-4z",
    "mark": "M6 3h12v18l-6-4-6 4z", "range": "M3 4v16m18-16v16 M5 7h14v10H5z M5 13l6-6m-2 10L19 7m-4 10 4-4",
    "sound": "M3 9h4l5-4v14l-5-4H3z M16 8q4 4 0 8m3-11q6 7 0 14", "mute": "M3 9h4l5-4v14l-5-4H3z M16 9l6 6m0-6-6 6",
    "camera": "M2 5h14v14H2z M16 10l6-4v12l-6-4z", "notes": "M3 4h18v13H9l-5 4v-4H3z M7 9h10M7 13h7",
    "copy": "M8 8h12v13H8z M15 5V3H4v13h1", "check": "M4 13l5 5L20 6",
    "delete": "M3 6h18 M9 6V3h6v3 M6 6l1 15h10l1-15 M10 10v7m4-7v7",
    "loop": "M4 10V7h15l-4-4m4 4-4 4 M20 14v3H5l4 4m-4-4 4-4",
    "zoomIn": "M4 12h16 M12 4v16", "zoomOut": "M4 12h16", "reload": "M20 5v6h-6 M20 11a8 8 0 1 0-2 7",
}


def icon(name, color="#e1e7ef"):
    fill = color if name in ("play", "pause") else "none"
    data = f'<svg viewBox="0 0 24 24"><path d="{PATHS[name]}" stroke="{color}" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" fill="{fill}"/></svg>'
    pix = QPixmap(36, 36)
    pix.fill(Qt.transparent)
    with QPainter(pix) as p:
        QSvgRenderer(data.encode()).render(p)
    pix.setDevicePixelRatio(2)
    return QIcon(pix)


def label(text, name="dim", wrap=False):
    item = QLabel(text)
    item.setObjectName(name)
    item.setWordWrap(wrap)
    item.setTextFormat(Qt.PlainText)
    return item


def button(name, text="", tip="", color="#e1e7ef", role="", toggle=False):
    b = QPushButton(text)
    if name:
        b.setIcon(icon(name, color))
    b.setCheckable(toggle)
    if not text:
        b.setFixedWidth(33)
        b.setAccessibleName(tip)
    b.setFocusPolicy(Qt.NoFocus)
    b.setToolTip(tip)
    b.setObjectName(role or ("flat" if not text else "button"))
    b.setCursor(Qt.PointingHandCursor)
    return b


def row(*items, gap=6):
    layout = QHBoxLayout()
    layout.setSpacing(gap)
    for item in items:
        if item is None:
            layout.addStretch()
        else:
            layout.addWidget(item)
    return layout


def panel(name, x, y):
    widget = QWidget()
    widget.setObjectName(name)
    layout = QVBoxLayout(widget)
    layout.setContentsMargins(x, y, x, y)
    layout.setSpacing(12)
    return widget, layout


class CameraPanel(QWidget):
    changed = Signal()

    def __init__(self):
        super().__init__()
        layout = QVBoxLayout(self)
        layout.setContentsMargins(0, 0, 0, 0)
        layout.setSpacing(8)
        layout.addLayout(row(label("W A S D", "keys"), label("Bewegen"), None,
                             label("Q E", "keys"), label("Omlaag / omhoog")))
        layout.addLayout(row(label("Shift", "keys"), label("Sneller"), None,
                             label("Ctrl", "keys"), label("Precies")))
        self.speed = QSlider(Qt.Horizontal)
        self.speed.setRange(-2, 4)
        self.speed.setValue(1)
        self.speed.setFocusPolicy(Qt.NoFocus)
        self.speed.setAccessibleName("Camerasnelheid")
        self.speed_text = label("", "heading")
        self.speed_text.setMinimumWidth(64)
        self.speed_text.setAlignment(Qt.AlignRight | Qt.AlignVCenter)
        self.speed.valueChanged.connect(self.update_speed)
        self.update_speed()
        layout.addLayout(row(label("Snelheid"), self.speed, self.speed_text, gap=10))
        layout.addWidget(label("Sleep om te kijken. Schuif met de middelste muisknop. Scrol om te rijden of gebruik Ctrl + scrol om te zoomen.", wrap=True))
        grid = QGridLayout()
        grid.setVerticalSpacing(3)
        grid.setHorizontalSpacing(10)
        self.controls = {}
        self.remainder = {}
        for i, (name, title) in enumerate([("right", "Rechts"), ("forward", "Vooruit"), ("up", "Omhoog"),
                                            ("pan", "Draai rechts"), ("tilt", "Kantel op"), ("roll", "Rol"), ("fov", "Beeldhoek")]):
            spin = QDoubleSpinBox()
            spin.setObjectName(name)
            spin.setAccessibleName(title)
            spin.setSuffix(" m" if i < 3 else "°")
            spin.setDecimals(3 if i < 3 else 1)
            spin.setRange(-5000 if i < 3 else -180, 5000 if i < 3 else 180)
            spin.setSingleStep(.05 if i < 3 else 1)
            if name == "fov":
                spin.setDecimals(0)
                spin.setRange(9, 130)
                spin.setSpecialValueText("Volg shot")
            spin.setButtonSymbols(QDoubleSpinBox.PlusMinus)
            spin.setKeyboardTracking(False)
            spin.valueChanged.connect(self.edited)
            if name == "fov":
                grid.addWidget(label(title), 6, 0)
                grid.addWidget(spin, 6, 1)
            else:
                grid.addWidget(label(title), 2 * (i % 3), i // 3)
                grid.addWidget(spin, 2 * (i % 3) + 1, i // 3)
            self.controls[name] = spin
        layout.addLayout(grid)
        self.original = button("", "Origineel", "Vergelijk met het oorspronkelijke shot (O)", toggle=True)
        self.reset = button("reload", "Herstel", "Herstel de camera (R)")
        layout.addLayout(row(self.original, self.reset))
        self.capture = button("camera", "Standpunt vastleggen", "Bewaar het standpunt als voorstel (M)", color=PURPLE)
        layout.addWidget(self.capture)
        layout.addStretch()
        self.set_values({})

    def metres_per_second(self):
        return 2 ** self.speed.value()

    def update_speed(self):
        self.speed_text.setText(f"{self.metres_per_second():g} m/s".replace(".", ","))

    def edited(self):
        self.remainder.pop(self.sender().objectName(), None)
        self.changed.emit()

    def nudge(self, delta):
        # Keep fractions below the displayed precision for slow and diagonal movement.
        changed = self.original.isChecked()
        for name, amount in delta.items():
            spin = self.controls[name]
            old = spin.value()
            value = old + amount + self.remainder.get(name, 0)
            if name == "pan":
                value = (value + 180) % 360 - 180
            minimum = 10 if name == "fov" else spin.minimum()
            value = min(spin.maximum(), max(minimum, value))
            with QSignalBlocker(spin):
                spin.setValue(value)
            self.remainder[name] = value - spin.value()
            changed |= old != spin.value()
        self.original.setChecked(False)
        return changed

    def set_values(self, data):
        self.remainder.clear()
        for name, spin in self.controls.items():
            with QSignalBlocker(spin):
                spin.setValue(data.get(name, 9 if name == "fov" else 0))
        self.original.setChecked(False)

    def values(self):
        return {key: spin.value() for key, spin in self.controls.items() if spin.value() != (9 if key == "fov" else 0)}


class Layout(QWidget):
    def __init__(self, title="Heaven"):
        super().__init__()
        self.setObjectName("main")
        self.setWindowTitle(f"Regie  /  {title}")
        self.setWindowIcon(icon("slate", MINT))
        self.resize(1300, 810)
        palette = self.palette()
        palette.setColor(palette.ColorRole.ButtonText, Qt.white)
        palette.setColor(palette.ColorRole.Text, Qt.white)
        palette.setColor(palette.ColorRole.Button, Qt.darkGray)
        self.setPalette(palette)
        self.setStyleSheet(STYLE)
        main = QVBoxLayout(self)
        main.setContentsMargins(0, 0, 0, 0)
        main.setSpacing(0)
        header, top = panel("bar", 16, 11)
        logo = QLabel()
        logo.setPixmap(icon("slate", MINT).pixmap(26))
        self.scene = QComboBox()
        self.scene.setObjectName("scene")
        self.prev_scene = button("back", tip="Vorige scène")
        self.next_scene = button("next", tip="Volgende scène")
        self.retry = button("reload", tip="Scène opnieuw laden")
        self.quality = QComboBox()
        self.quality.setAccessibleName("Beeldkwaliteit")
        self.quality.setToolTip("Hoog schaalt op naar 1080p. Ultra berekent alle pixels op 1080p en vraagt meer van de videokaart.")
        self.quality.addItem("Snel (540p)", "fast")
        self.quality.addItem("Normaal (720p)", "normal")
        self.quality.addItem("Hoog (1080p)", "high")
        self.quality.addItem("Ultra (native)", "ultra")
        self.status = label("")
        self.copy = button("copy", "Kopieer voor AI", "Kopieer de feedback van deze scène", "#102825", "primary")
        self.copy_all = button("", "Kopieer alles", "Kopieer feedback van alle scènes")
        top.addLayout(row(logo, label("Regie   ", "brand"), self.prev_scene, self.scene, self.next_scene, self.retry,
                          label("  Kwaliteit"), self.quality, None, self.status, self.copy_all, self.copy, gap=8))
        main.addWidget(header)
        center = QHBoxLayout()
        center.setSpacing(0)
        main.addLayout(center, 1)
        screen, left = panel("main", 0, 0)
        center.addWidget(screen, 1)
        left.setSpacing(0)
        self.monitor = Monitor()
        left.addWidget(self.monitor, 1)
        self.transport, bottom = panel("bar", 14, 10)
        left.addWidget(self.transport)
        self.play = button("play", tip="Afspelen / pauzeren  (Spatie)", color="#102825", role="primary")
        self.prev = button("prev", tip="Eén beeld terug  (←)")
        self.step = button("step", tip="Eén beeld verder  (→)")
        self.clock = label("00:00:00", "time")
        self.total = label("/  00:00:00")
        self.mute = button("sound", tip="Geluid aan of uit", toggle=True)
        self.loop = button("loop", tip="Herhaal de geselecteerde arcering of de hele scène", toggle=True)
        self.rate = QComboBox()
        self.rate.addItems(["0.25×", "0.5×", "1×", "1.5×", "2×"])
        self.rate.setCurrentIndex(2)
        bottom.addLayout(row(self.prev, self.play, self.step, self.clock, self.total, None, self.loop, self.mute, self.rate, gap=9))
        side, controls = panel("side", 16, 16)
        side.setFixedWidth(328)
        center.addWidget(side)
        self.feedback_tab = button("notes", "Feedback")
        self.camera_tab = button("camera", "Camera", "Wissel tussen Camera en Feedback (C)")
        for tab in (self.feedback_tab, self.camera_tab):
            tab.setCheckable(True)
            tab.setAutoExclusive(True)
        self.feedback_tab.setChecked(True)
        controls.addLayout(row(self.feedback_tab, self.camera_tab))
        self.pages = QStackedWidget()
        controls.addWidget(self.pages)
        notes, right = panel("side", 0, 0)
        self.pages.addWidget(notes)
        self.camera = CameraPanel()
        self.pages.addWidget(self.camera)
        self.mark = button("mark", "Marker", "Markeer dit beeld  (M)", GOLD)
        self.range = button("range", "Arceren", "Sleep een tijdvak op de tijdlijn", GOLD, toggle=True)
        right.addLayout(row(self.mark, self.range))
        self.hint = label("Sleep in beeld om een gebied te arceren. Shift + sleep op de tijdlijn voor een tijdvak.", wrap=True)
        right.addWidget(self.hint)
        self.counter = label("Notities", "heading")
        self.undo = button("", "Herstel", "Herstel de laatst verwijderde notitie", role="flat")
        right.addLayout(row(self.counter, None, self.undo))
        self.items = QListWidget()
        self.items.setSpacing(1)
        self.items.setHorizontalScrollBarPolicy(Qt.ScrollBarAlwaysOff)
        right.addWidget(self.items, 1)
        self.edit_title = label("Nieuwe notitie", "heading")
        self.delete = button("delete", tip="Verwijder deze notitie")
        right.addLayout(row(self.edit_title, None, self.delete))
        self.editor = QPlainTextEdit()
        self.editor.setPlaceholderText("Wat wil je hier veranderen?")
        self.editor.setFixedHeight(94)
        right.addWidget(self.editor)
        self.tracks, track = panel("tracks", 15, 5)
        track.setSpacing(0)
        main.addWidget(self.tracks)
        self.beat = label("", "heading")
        self.beat.setMinimumWidth(60)
        self.beat.setMaximumWidth(360)

        self.jump = QComboBox()
        self.jump.setFixedWidth(205)
        self.jump.setToolTip("Ga naar een handeling, regel of keuze")
        self.zoom_out = button("zoomOut", tip="Uitzoomen")
        self.zoom_in = button("zoomIn", tip="Inzoomen")
        self.fit = button("", "Overzicht", role="flat")
        self.info = label("")
        self.continuous = button("", "Doorspelen", "Start de volgende scène automatisch", toggle=True)
        track.addLayout(row(self.jump, self.beat, None, self.info, self.continuous, self.zoom_out, self.zoom_in, self.fit, gap=9))
        self.timeline = Timeline()
        track.addWidget(self.timeline)
