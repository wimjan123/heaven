"""Validate and schedule the free intervals between authored grips."""

import math


def validate(name, prop, props, fps):
    if "lift" in prop:
        lift = prop["lift"]
        moves = prop.get("moves", [])
        if (not isinstance(lift, dict) or set(lift) != {"at", "who"} or not isinstance(lift["who"], str)
                or len(moves) != 1 or moves[0].get("release") is not True or "gust" in prop):
            yield f"{name} needs a two-handed lift with who, at and a single release"
        else:
            start, end = lift["at"], moves[0]["at"]
            if (not all(isinstance(key, list) and len(key) == 2 and isinstance(key[0], str)
                        and type(key[1]) in (int, float) and math.isfinite(key[1]) for key in (start, end))
                    or start[0] != end[0] or end[1] - start[1] < 1 / fps):
                yield f"{name} must lift before release within one cue"
    for move in prop.get("moves", []):
        if "release" in move and (move["release"] is not True or set(move) - {"at", "note", "release"}
                                  or set(prop).intersection({"held", "on", "repeat", "carries", "support", "push", "rides"})):
            yield f"{name} needs a release time without a destination or another driver"
    support = prop.get("support")
    if support == "rest" and set(prop).intersection({"held", "on", "repeat", "carries", "moves"}):
        yield f"{name} cannot be driven while resting"
    if not isinstance(support, dict):
        return
    if len(support) != 1:
        yield f"{name} needs exactly one kind of support"
    if "toss" not in support and "drop" not in support:
        return
    if any(key in prop for key in ("held", "on", "repeat", "carries", "moves")):
        yield f"{name} cannot be driven during free flight"
    if "from" in prop and prop.get("takes") != [0, 0]:
        yield f"{name} needs an instantaneous release with takes [0, 0]"
    if "drop" in support:
        if "from" in prop and props.get(prop["from"], {}).get("shape") != prop.get("shape"):
            yield f"{name} must keep its shape on release"
        drop = support["drop"]
        if not isinstance(drop, dict) or set(drop) - {"speed", "spin"}:
            yield f"{name} needs drop with optional speed and spin"
            return
        for key, value in drop.items():
            if not (isinstance(value, list) and len(value) == 3 and all(type(v) in (float, int) and math.isfinite(v) for v in value)):
                yield f"{name} needs three finite numbers for {key}"
        return
    toss = support["toss"]
    if isinstance(toss, str):
        toss = {"to": toss}
    if not isinstance(toss, dict):
        yield f"{name} needs a toss target"
        return
    speed = toss.get("max_speed", 18)
    if type(speed) not in (int, float) or not math.isfinite(speed) or speed <= 0 or set(toss) - {"to", "max_speed"}:
        yield f"{name} needs a positive max_speed and a target"
    target = toss.get("to")
    if not isinstance(target, str) or not target.endswith((".hand_l", ".hand_r")):
        yield f"{name} must be thrown to a hand"
        return
    source = props.get(prop.get("from"), {})
    if not source.get("held", "").endswith((".hand_l", ".hand_r")) or source.get("shape") != prop.get("shape"):
        yield f"{name} must leave a hand holding the same shape"
    caught = [p for p in props.values() if p.get("from") == name]
    if len(caught) == 1 and caught[0].get("takes") != [0, 0]:
        yield f"{name} needs an instantaneous catch with takes [0, 0]"
    if len(caught) != 1 or caught[0].get("held") != target or caught[0].get("shape") != prop.get("shape"):
        yield f"{name} needs one matching catch by {target}"


def loose(spec, driven):
    return not any(k in spec for k in (*driven, "moves")) and (
        spec.get("support") in (None, "rest") or isinstance(spec.get("support"), dict) and "drop" in spec["support"]
    )


def windows(props, frames, seconds, fps, takes_over, driven, scene):
    for name, spec in props.items():
        if "shape" not in spec or any(k in spec for k in driven):
            continue
        support = spec.get("support")
        toss = isinstance(support, dict) and "toss" in support
        drop = isinstance(support, dict) and "drop" in support
        old = props.get(spec.get("from"), {})
        placed = old.get("held") and not spec.get("moves")
        keyed = any(m.get("release") for m in spec.get("moves", []))
        if not keyed and not toss and not loose(spec, driven):
            continue
        start, end = spec.get("present", [0, 1e6])
        first = max(0, round(seconds(start) * fps))
        last = min(frames + 1, round(seconds(end) * fps))
        if keyed:
            moves = sorted(spec["moves"], key=lambda m: seconds(m["at"]))
            for i, move in enumerate(moves):
                if not move.get("release"):
                    continue
                begin = round(seconds(move["at"]) * fps)
                row = dict(name=name, first=begin, last=last, source=name)
                if i + 1 < len(moves):
                    grip = moves[i + 1]
                    at = round(seconds(grip["at"]) * fps)
                    if at < last:
                        until = at + math.ceil(grip.get("take", 0) * fps)
                        if grip.get("release"):
                            raise ValueError(f"{scene}: {name} released twice without another grip")
                        row.update(last=at, pickup=dict(name=name, at=at, until=until))
                if not first <= begin < row["last"]:
                    raise ValueError(f"{scene}: invalid release time for {name}")
                yield row
            continue
        following = [(key, p) for key, p in props.items() if p.get("from") == name]
        if len(following) > 1:
            raise ValueError(f"{scene}: ambiguous handover from {name}")
        row = {"name": name}
        if toss:
            row.update(source=spec["from"], catch=following[0][0])
        else:
            if placed and not drop:
                # The hand can still be carrying it through the handover.
                first += math.ceil(spec.get("takes", takes_over)[1] * fps)
            if old and loose(old, driven):
                row["continues"] = spec["from"]
            for key, nxt in following:
                if loose(nxt, driven):
                    row["handover"] = key
                    break
                before, after = nxt.get("takes", takes_over)
                row["pickup"] = {"name": key, "at": last, "until": last + math.ceil(after * fps)}
                last -= math.ceil(before * fps)
            if drop:
                row.update(support["drop"])
                if "from" in spec and "continues" not in row:
                    row["source"] = spec["from"]
        if first >= last:
            raise ValueError(f"{scene}: {name} has no time in free flight")
        yield row | {"first": first, "last": last}
