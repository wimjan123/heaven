"""CLI entry point for the Heaven Engine Regie desktop workspace."""
import argparse
from pathlib import Path
import shlex
import sys

from . import discover_scenes, launch


def main(argv=None):
    parser = argparse.ArgumentParser(description="Bekijk de montagetijdlijn en verzamel regieaanwijzingen.")
    parser.add_argument("--root", type=Path, default=Path.cwd(), help="Game checkout root (contains BuildData and Saved)")
    parser.add_argument("--game", default="Heaven", help="Display name of the game")
    parser.add_argument("--viewer", required=True, help='Command prefix (shell-quoted) that runs `regie-view <Scene> <Folder>`')
    parser.add_argument("--film-cmd", default="film", help="Film command name shown in copied AI feedback")
    parser.add_argument("scene", nargs="?", help="Initial scene to open")
    args = parser.parse_args(argv)
    root = args.root.resolve()
    order = discover_scenes(root)
    if args.scene and args.scene not in order:
        parser.error(f"onbekende scène {args.scene!r}; kies uit: {', '.join(order)}")
    return launch(root, order, {s: {} for s in order}, shlex.split(args.viewer),
                  game=args.game, film_command=args.film_cmd, initial=args.scene)


if __name__ == "__main__":
    sys.exit(main())
