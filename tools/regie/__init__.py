"""Read-only scene direction workspace for Heaven Engine games."""
from pathlib import Path
import sys

from . import notes


def discover_scenes(root: Path):
    """Find scenes with a montage.json under BuildData/Story/."""
    story = root / "BuildData/Story"
    if not story.is_dir():
        return []
    return sorted(p.parent.name for p in story.glob("*/montage.json") if p.is_file())


def launch(root: Path, order, lines, viewer, *, game="Heaven", film_command="film", initial=None, scene_sources=None):
    """Open the Regie desktop window for the given game checkout."""
    if not order:
        sys.exit(f"Geen scènes gevonden in {root / 'BuildData/Story'}.")
    initial = initial if initial in order else order[0]
    try:
        from PySide6.QtCore import QLockFile
        from PySide6.QtWidgets import QApplication, QMessageBox
        from .window import Window
    except ImportError as error:
        sys.exit(f"Regie heeft PySide6 met QtMultimedia en QtSvg nodig.\n{error}")
    app = QApplication(sys.argv[:1])
    app.setStyle("Fusion")
    folder = root / "Saved/Regie"
    folder.mkdir(parents=True, exist_ok=True)
    lock = QLockFile(str(folder / ".lock"))
    if not lock.tryLock(0):
        sys.exit("Regie is al geopend of de map Saved/Regie is niet schrijfbaar.")
    try:
        book = {s: notes.read(folder / f"{s}.json") for s in order}
    except (OSError, KeyError, ValueError) as error:
        QMessageBox.critical(None, "Notities niet geopend", str(error))
        return 1
    window = Window(root, folder, lines, book, initial, viewer=viewer, game=game,
                    film_command=film_command, scene_sources=scene_sources)
    window.show()
    return app.exec()


__all__ = ["discover_scenes", "launch", "notes"]
