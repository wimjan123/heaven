"""The 70 points that SAM 3D Body finds, and how they become those of a recording of Regie."""

FINGERS = ("thumb", "index", "middle", "ring", "pinky")
NAMES = ["nose", "left-eye", "right-eye", "left-ear", "right-ear", "left-shoulder", "right-shoulder", "left-elbow", "right-elbow", "left-hip",
         "right-hip", "left-knee", "right-knee", "left-ankle", "right-ankle", "left-big-toe", "left-small-toe", "left-heel", "right-big-toe",
         "right-small-toe", "right-heel"]
for _side in ("right", "left"):
    NAMES += [f"{_side}-{finger}-{joint}" for finger in FINGERS for joint in (4, 3, 2, 1)] + [f"{_side}-wrist"]
NAMES += ["left-olecranon", "right-olecranon", "left-cubital", "right-cubital", "left-acromion", "right-acromion", "neck"]
AT = {name: index for index, name in enumerate(NAMES)}
COUNT = len(NAMES)

# What keeps its length. Fingers count from their root, 1, to their tip, 4.
BONES = [("neck", "left-acromion"), ("neck", "right-acromion"), ("left-hip", "right-hip"), ("nose", "left-eye"), ("nose", "right-eye"),
         ("left-eye", "right-eye"), ("nose", "left-ear"), ("nose", "right-ear"), ("left-ear", "right-ear"), ("left-eye", "left-ear"),
         ("right-eye", "right-ear")]
for _side in ("left", "right"):
    BONES += [(f"{_side}-{a}", f"{_side}-{b}") for a, b in (
        ("shoulder", "elbow"), ("elbow", "wrist"), ("shoulder", "acromion"), ("elbow", "olecranon"), ("elbow", "cubital"), ("hip", "knee"),
        ("knee", "ankle"), ("ankle", "heel"), ("ankle", "big-toe"), ("ankle", "small-toe"), ("heel", "big-toe"), ("heel", "small-toe"),
        ("big-toe", "small-toe"), ("index-1", "pinky-1"), ("index-1", "middle-1"), ("middle-1", "ring-1"), ("ring-1", "pinky-1"))]
    for _finger in FINGERS:
        BONES += [(f"{_side}-wrist", f"{_side}-{_finger}-1")] + [(f"{_side}-{_finger}-{i}", f"{_side}-{_finger}-{i + 1}") for i in (1, 2, 3)]
# What says how a body stands without keeping its length.
TIES = [("neck", "left-hip"), ("neck", "right-hip"), ("neck", "nose"), ("neck", "left-shoulder"), ("neck", "right-shoulder"),
        ("left-shoulder", "right-shoulder"), ("left-shoulder", "left-hip"), ("right-shoulder", "right-hip"), ("left-shoulder", "left-wrist"),
        ("right-shoulder", "right-wrist"), ("left-hip", "left-ankle"), ("right-hip", "right-ankle")]
HANDS = [[AT[f"{side}-wrist"]] + [AT[f"{side}-{finger}-{i}"] for finger in FINGERS for i in (1, 2, 3, 4)] for side in ("left", "right")]
SOLES = [[AT[f"{side}-{part}"] for part in ("heel", "big-toe", "small-toe")] for side in ("left", "right")]

# Where each of the 33 points of MediaPipe comes from. The mouth is not among the 70, and nobody uses it.
_POSE = ["nose", "left-eye", "left-eye", "left-eye", "right-eye", "right-eye", "right-eye", "left-ear", "right-ear", "nose", "nose"]
for _part in ("shoulder", "elbow", "wrist", "pinky-1", "index-1", "thumb-2", "hip", "knee", "ankle", "heel", "big-toe"):
    _POSE += [f"left-{_part}", f"right-{_part}"]
POSE = [AT[name] for name in _POSE]
