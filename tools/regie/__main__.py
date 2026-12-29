"""Read-only scene direction workspace for any Heaven Engine game."""
import argparse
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


def main(argv=None):
    parser = argparse.ArgumentParser(description="Bekijk de montagetijdlijn en verzamel regieaanwijzingen.")
    parser.add_argument("--root", type=Path, default=Path.cwd(), help="Game checkout root (contains BuildData and Saved)")
    parser.add_argument("--game", default="Heaven", help="Display name of the game")
    parser.add_argument("--viewer", nargs="+", required=True, help="Command prefix that runs `regie-view <Scene> <Folder>`")
    parser.add_argument("--film-cmd", default="film", help="Film command name shown in copied AI feedback")
    parser.add_argument("scene", nargs="?", help="Initial scene to open")
    args = parser.parse_args(argv)
    root = args.root.resolve()
    order = discover_scenes(root)
    if args.scene and args.scene not in order:
        parser.error(f"onbekende scène {args.scene!r}; kies uit: {', '.join(order)}")
    return launch(root, order, {s: {} for s in order}, args.viewer,
                  game=args.game, film_command=args.film_cmd, initial=args.scene)


if __name__ == "__main__":
    sys.exit(main())
