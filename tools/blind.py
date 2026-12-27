"""Make a blind test of our pictures against others: pairs with the sides thrown by chance, and the key somewhere else.

    python3 tools/blind.py <ours> <others> <folder for the pairs> <file for the key> [--seed 7] [--most 40]

Both folders hold the same names, also in folders below them. The judge gets the folder with the pairs and never the key.
"""
import argparse
from concurrent.futures import ThreadPoolExecutor
import json
from pathlib import Path
import random

from PIL import Image

parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
parser.add_argument("ours", type=Path)
parser.add_argument("others", type=Path)
parser.add_argument("out", type=Path)
parser.add_argument("key", type=Path)
parser.add_argument("--seed", type=int, default=7)
parser.add_argument("--most", type=int, default=40)
args = parser.parse_args()
if args.key.resolve().is_relative_to(args.out.resolve()):
    parser.error("keep the key out of the folder that the judge gets")

names = sorted(str(it.relative_to(args.ours)) for it in args.ours.rglob("*.png") if (args.others / it.relative_to(args.ours)).exists())
chance = random.Random(args.seed)
chance.shuffle(names)
args.out.mkdir(parents=True)
key = {f"{number:02}": {"view": name, "ours": chance.choice("AB")} for number, name in enumerate(names[:args.most], 1)}


def write(number):
    """Both pictures come out of the same hands, so that nothing in the file tells them apart."""
    pair = [Image.open(folder / key[number]["view"]).convert("RGB") for folder in (args.ours, args.others)]
    if pair[1].size != pair[0].size:
        pair[1] = pair[1].resize(pair[0].size, Image.LANCZOS)
    for side, picture in zip("AB" if key[number]["ours"] == "A" else "BA", pair):
        picture.save(args.out / f"{number}-{side}.png", compress_level=1)


with ThreadPoolExecutor(6) as hands:
    list(hands.map(write, key))
args.key.parent.mkdir(parents=True, exist_ok=True)
args.key.write_text(json.dumps(key, indent=1) + "\n")
print(f"{len(key)} of {len(names)} pairs in {args.out}, ours is A in {sum(it['ours'] == 'A' for it in key.values())}")
