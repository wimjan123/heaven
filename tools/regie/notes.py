"""Frame numbers are zero-based on the planned strip, including every answer and bridge."""
import json
from pathlib import Path
from uuid import uuid4


def timecode(frame, fps):
    seconds, picture = divmod(frame, fps)
    minutes, seconds = divmod(seconds, 60)
    return f"{minutes:02}:{seconds:02}:{picture:02}"


def span(note):
    start = timecode(note["start"], note["fps"])
    end = timecode(note["end"], note["fps"])
    return start if start == end else f"{start} tot {end}"


def anchor(plan, frame):
    for beat in plan["beats"]:
        if beat["in"] <= frame < beat["out"]:
            return f'{beat["id"]} +{frame - beat["in"]}f'
    for bridge in plan["bridges"]:
        if bridge["in"] <= frame < bridge["out"]:
            names = [plan["beats"][bridge[k]]["id"] for k in ("from", "to")]
            return "overgang " + " naar ".join(names)
    return "tussen twee fragmenten"


def make_note(plan, frame, end, view, adjustment, area=None):
    return dict(id=uuid4().hex, scene=plan["scene"], plan=plan["key"], fps=plan["fps"],
                start=frame, end=end, at=anchor(plan, frame), until=anchor(plan, end),
                camera=adjustment, shot=view, area=area, text="")


def read(path):
    if not path.exists():
        return []
    data = json.loads(path.read_text())
    if data["version"] != 1:
        raise ValueError(f"Onbekend formaat in {path}")
    return data["notes"]


def save(path, notes):
    tmp = path.with_suffix(".tmp")
    tmp.write_text(json.dumps({"version": 1, "notes": notes}, ensure_ascii=False, indent=2) + "\n")
    tmp.replace(path)


def describe(shot):
    def vector(key):
        return "[" + ", ".join(f"{n:.5f}" for n in shot[key]) + "]"
    return f'positie {vector("eye")} m, vooruit {vector("forward")}, omhoog {vector("up")}, horizontale beeldhoek {shot["fov"]:.2f}°'


def default_scene_sources(scene):
    return f"BuildData/Story/{scene}/montage.json en BuildData/Story/{scene}/{scene}.yarn"


def feedback(folder: Path, notes, *, game="Heaven", film_command="film", scene_sources=None):
    """Self-contained clipboard text. The PNG and JSON are extra context for a local AI."""
    sources = scene_sources or default_scene_sources
    lines = [f"Verwerk deze regieaanwijzingen in {game}. Gebruik de tijden op de montagetijdlijn van {film_command}.",
             "Beeldnummers beginnen bij 0. Tijden staan in minuten, seconden en beeldnummer. Het laatste beeld telt mee.",
             "Controleer de beweging en overgangen in de game. Voorkom verspringingen."]
    previous = None
    for note in notes:
        scene = note["scene"]
        if scene != previous:
            lines += ["", f"## {scene}", sources(scene),
                      f"Lokale notities in {folder / (scene + '.json')}"]
            previous = scene
        frames = str(note["start"])
        where = note["at"]
        if note["end"] != note["start"]:
            frames += f' t/m {note["end"]}'
            where += f' tot {note["until"]}'
        lines += ["", f'{span(note)} ({note["fps"]} fps, beeld {frames}, plan {note["plan"]}) · {where}',
                  note["text"].strip() or ("Gebruik dit cameravoorstel." if note["camera"] else "Bekijk dit moment.")]
        if area := note["area"]:
            lines.append("Arcering vanaf linksboven in procenten (x, y, breedte, hoogte) " +
                         ", ".join(f"{n * 100:.2f}" for n in area))
        if camera := note["camera"]:
            view = note["shot"]
            lines += [f'Camera in {view["place"]}, wereldassen met Z omhoog, op het eerste beeld.',
                      "Origineel " + describe(view["original"]), "Voorstel " + describe(view["view"]),
                      "Aanpassing in de assen van het originele shot (m en graden, pan naar rechts, tilt omhoog) " +
                      json.dumps(camera, ensure_ascii=False)]
        lines.append(f'Beeld {folder / (note["id"] + ".png")}')
    return "\n".join(lines)
