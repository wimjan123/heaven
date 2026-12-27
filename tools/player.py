#!/usr/bin/env python3
"""Plays a game as a person would: with real keys and a real mouse in its window, on a screen that nobody sees.

    player.py --display wayland-2 --out Saved/Player -- <command that starts the game, up to and with `play`>

It wants a Wayland desk with `zwlr_virtual_pointer_v1` and `zwp_virtual_keyboard_v1`, such as sway with WLR_BACKENDS=headless. The game
gets `--tells`, and says there what is on its screen. Everything that goes wrong for a player stands in `notes.jsonl`, with the scene, the
cue and the second, and `shots` has a picture for every few seconds.
"""

import argparse, json, math, os, select, signal, socket, struct, subprocess, sys, tempfile, threading, time
from pathlib import Path

KEYS = dict(esc=1, enter=28, w=17, a=30, s=31, d=32, e=18, c=46, space=57, shift=42, up=103, down=108, left=105, right=106, f11=87,
            **{str(it): it + 1 for it in range(1, 10)})
MOUSE = 0.0022  # radians for a step of the mouse, as in window.rs
KEYMAP = b"""xkb_keymap { xkb_keycodes { include "evdev+aliases(qwerty)" }; xkb_types { include "complete" };
xkb_compat { include "complete" }; xkb_symbols { include "pc+us+inet(evdev)" }; };\0"""


class Desk:
    """The keys and the mouse, straight over the wire of Wayland."""

    def __init__(self, display):
        self.wire = socket.socket(socket.AF_UNIX)
        self.wire.connect(os.path.join(os.environ["XDG_RUNTIME_DIR"], display))
        self.lock, self.held, self.last = threading.Lock(), set(), 3
        self.send(1, 1, struct.pack("=I", 2))  # wl_display.get_registry
        self.send(1, 0, struct.pack("=I", 3))  # wl_display.sync
        found, data, done = {}, b"", False
        while not done:
            data += self.wire.recv(65536)
            while len(data) >= 8:
                who, word = struct.unpack("=II", data[:8])
                size = word >> 16
                if len(data) < size:
                    break
                body, data = data[8:size], data[size:]
                if who == 2 and word & 0xffff == 0:
                    name, long = struct.unpack("=II", body[:8])
                    found[body[8:8 + long - 1].decode()] = name
                done |= who == 3
        self.seat = self.bind(found, "wl_seat")
        # The desk wants every number right after the one before.
        makes = self.bind(found, "zwlr_virtual_pointer_manager_v1")
        self.pointer = self.new()
        self.send(makes, 0, struct.pack("=II", self.seat, self.pointer))
        makes = self.bind(found, "zwp_virtual_keyboard_manager_v1")
        self.keyboard = self.new()
        self.send(makes, 0, struct.pack("=II", self.seat, self.keyboard))
        with tempfile.TemporaryFile() as file:
            file.write(KEYMAP)
            file.flush()
            self.send(self.keyboard, 0, struct.pack("=II", 1, len(KEYMAP)), file.fileno())
        threading.Thread(target=self.hears, daemon=True).start()

    def new(self):
        self.last += 1
        return self.last

    def bind(self, found, name):
        if name not in found:
            sys.exit(f"this desk has no {name}")
        text, made = name.encode() + b"\0", self.new()
        text += b"\0" * (-len(text) % 4)
        self.send(2, 0, struct.pack("=II", found[name], len(name) + 1) + text + struct.pack("=II", 1, made))
        return made

    def send(self, who, what, body=b"", file=None):
        data = struct.pack("=II", who, (len(body) + 8) << 16 | what) + body
        with self.lock:
            socket.send_fds(self.wire, [data], [file]) if file is not None else self.wire.sendall(data)

    def hears(self):
        # Nobody asks what the desk says, but its answers may not pile up.
        while data := self.wire.recv(65536):
            if struct.unpack("=I", data[:4])[0] == 1 and struct.unpack("=I", data[4:8])[0] & 0xffff == 0:
                print("the desk refuses:", data[16:].decode(errors="replace"), file=sys.stderr)

    now = staticmethod(lambda: int(time.monotonic() * 1000) & 0xffffffff)

    def key(self, name, down):
        if down != (name in self.held):
            (self.held.add if down else self.held.discard)(name)
            self.send(self.keyboard, 1, struct.pack("=III", self.now(), KEYS[name], int(down)))
            if name == "shift":
                self.send(self.keyboard, 2, struct.pack("=IIII", int(down), 0, 0, 0))

    def holds(self, *names):
        for name in list(self.held - set(names)):
            self.key(name, False)
        for name in names:
            self.key(name, True)

    def tap(self, name, long=0.06):
        self.key(name, True)
        time.sleep(long)
        self.key(name, False)

    def move(self, x, y):
        self.send(self.pointer, 0, struct.pack("=Iii", self.now(), int(x * 256), int(y * 256)))
        self.send(self.pointer, 4)

    def click(self):
        for down in (1, 0):
            self.send(self.pointer, 2, struct.pack("=III", self.now(), 0x110, down))
            self.send(self.pointer, 4)
            time.sleep(0.05)


class Ended(Exception):
    pass


def around(angle):
    return (angle + math.pi) % math.tau - math.pi


def flat(a, b):
    return math.hypot(a[0] - b[0], a[1] - b[1])


class Player:
    def __init__(self, words, command):
        self.words, self.out, self.began = words, Path(words.out), time.monotonic()
        (self.out / "shots").mkdir(parents=True, exist_ok=True)
        self.log = open(self.out / "notes.jsonl", "a")
        self.trace = open(self.out / "trace.jsonl", "a", buffering=1)
        self.desk = Desk(words.display)
        self.state, self.heard, self.ways, self.new = {}, time.monotonic(), None, threading.Condition()
        self.traced, self.wire, self.done, self.asked = 0, None, {}, 0
        self.way, self.goal, self.near, self.changed, self.told = [], None, (None, 0, 0), (None, 0), set()
        self.offered, self.pressed, self.fell, self.saved, self.scene = (None, 0), 0, 0, set(), (None, 0)
        self.menus, self.waited = [], None
        listens = socket.create_server(("127.0.0.1", 0))
        more = ["--tells", f"127.0.0.1:{listens.getsockname()[1]}"]
        if words.speed != 1:
            more += ["--speed", str(words.speed)]
        self.game = subprocess.Popen(command + more, stdout=open(self.out / "game.log", "a"), stderr=subprocess.STDOUT, start_new_session=True)
        threading.Thread(target=self.shoots, daemon=True).start()
        listens.settimeout(1)
        while self.wire is None:
            try:
                self.wire = listens.accept()[0]
            except TimeoutError:
                if self.game.poll() is not None:
                    raise Ended(f"the game ended with {self.game.returncode} before it began")
        threading.Thread(target=self.hears, daemon=True).start()

    def note(self, kind, **more):
        it = self.state
        line = dict(kind=kind, real=round(time.monotonic() - self.began, 1), scene=it.get("scene"), cue=it.get("cue"),
                    second=round(it.get("second", 0), 1), feet=it.get("feet"), **more)
        self.log.write(json.dumps(line) + "\n")
        self.log.flush()
        print(json.dumps(line), flush=True)

    def once(self, kind, **more):
        name = (kind, self.state.get("scene"), self.state.get("cue"))
        if name not in self.told:
            self.told.add(name)
            self.note(kind, **more)

    def hears(self):
        with self.wire.makefile() as lines:
            for line in lines:
                it = json.loads(line)
                with self.new:
                    if "way" in it:
                        self.ways = it
                    elif "opens" in it:
                        # Nothing is drawn, but the window says why.
                        self.waits(it)
                    else:
                        now = time.monotonic()
                        gap, self.heard, was = now - self.heard, now, self.state
                        if self.waited:
                            self.note("he waited", seconds=round(self.waited["opens"], 1), says=self.waited["says"])
                            self.waited = None
                        self.state = it
                        if gap > 0.5:
                            self.note("no picture", seconds=round(gap, 1), before=[was.get("scene"), was.get("cue")])
                        if now > self.traced + 0.2:
                            self.traced = now
                            self.trace.write(json.dumps({"real": round(now - self.began, 2), **it}) + "\n")
                    self.new.notify_all()

    def waits(self, it):
        # A window that says the same for ten minutes hangs as well.
        if it["opens"] < 600:
            self.heard = time.monotonic()
        self.waited = it

    def shoots(self):
        """A picture of the screen for every few seconds, also while the game says nothing yet."""
        while True:
            it = self.state
            name = f"{time.monotonic() - self.began:07.1f}-{it.get('scene', 'nothing')}-{it.get('second', 0):05.1f}.jpg"
            self.shot(name)
            time.sleep(self.words.every)

    def shot(self, name, scale="0.4"):
        subprocess.run(["grim", "-t", "jpeg", "-q", "80", "-s", scale, str(self.out / "shots" / name)],
                       env={**os.environ, "WAYLAND_DISPLAY": self.words.display}, stderr=subprocess.DEVNULL)

    def ask(self, **what):
        try:
            self.wire.sendall((json.dumps(what) + "\n").encode())
        except OSError:
            pass

    def next(self, most=1.0):
        """The state after the next picture."""
        with self.new:
            self.new.wait(most)
        if self.game.poll() is not None:
            raise Ended(f"the game ended with {self.game.returncode}")
        if time.monotonic() - self.heard > 240:
            raise Ended("no picture for four minutes")
        return self.state

    def until(self, holds, most=5.0):
        end = time.monotonic() + most
        while time.monotonic() < end:
            if holds(it := self.next()):
                return it
        return None

    # What he does with his hands.

    def looks(self, at=None, course=None, pitch=-0.08):
        """Turns his view a part of the way there. True when he looks at it."""
        it = self.state
        if at is not None:
            way = [a - b for a, b in zip(at, it["eye"])]
            course, pitch = math.atan2(-way[0], way[1]), math.atan2(way[2], math.hypot(way[0], way[1]))
        aside, up = around(course - it["course"]), max(-1.2, min(1.2, pitch)) - it["pitch"]
        step = lambda much: max(-0.12, min(0.12, much * 0.3))
        if abs(aside) > 0.004 or abs(up) > 0.004:
            self.desk.move(-step(aside) / MOUSE, -step(up) / MOUSE)
        return abs(aside) < 0.12 and abs(up) < 0.2

    def uses(self):
        if time.monotonic() > self.pressed + 1.2 / self.words.speed:
            self.pressed = time.monotonic()
            self.desk.tap("e")
            return True
        return False

    def walks(self, to, within, name):
        """Goes there over the floor, around what stands in the way. True when he is near enough."""
        it, now = self.state, time.monotonic()
        feet, far = it["feet"], flat(it["feet"], to)
        level = abs(to[2] - 1.3 - feet[2]) < 1.9
        if far <= within and level:
            self.desk.holds()
            self.way = []
            return True
        if self.goal != name:
            self.goal, self.way, self.asked, self.near = name, [], 0, (name, far, now)
        # A way that he is on is good until he is off it, but whom he looks for walks about.
        if now > self.asked + (1.0 if self.way else 2.5):
            self.asked, self.ways = now, None
            self.ask(way={"to": to, "within": within * 0.85})
            if self.until(lambda _: self.ways is not None, 4) and self.ways["way"]:
                self.way = self.ways["way"][1:]
            elif self.ways and not self.way:
                self.once("no way there", goal=name, to=to)
        if far < self.near[1] - 0.25:
            self.near = (name, far, now)
        elif now > self.near[2] + 12 / self.words.speed:
            self.note("gets no nearer", goal=name, to=to, far=round(far, 2), prompt=it["prompt"], way=self.way[:3])
            self.near = (name, far, now)
            self.desk.holds("s", "a" if int(now) % 2 else "d")
            time.sleep(0.7)
            self.asked = 0
        while len(self.way) > 1 and flat(feet, self.way[0]) < 0.3:
            self.way.pop(0)
        aim = self.way[0] if self.way else to
        shut = [door for door in it["doors"] if not door["open"] and not door["locked"] and not door["staged"]]
        if it["prompt"] and it["prompt"].startswith("Open") and any(flat(door["at"], feet) < 2.0 for door in shut):
            self.uses()
        off = abs(around(math.atan2(feet[0] - aim[0], aim[1] - feet[1]) - it["course"]))
        self.looks(course=math.atan2(feet[0] - aim[0], aim[1] - feet[1]))
        self.desk.holds(*(["w"] if off < 0.5 else []), *(["shift"] if off < 0.3 and far > 6 and it["cue"] else []))
        return False

    def rides(self, ride):
        it, stands = self.state, ride["stands"]
        if ride["steers"]:
            x, y = ride["steers"]
        elif it["goal"]:
            at = it["goal"]["at"]
            off = around(math.atan2(stands["at"][0] - at[0], at[1] - stands["at"][1]) - stands["yaw"])
            x, y = -1.5 * off, 1.0 if abs(off) < 0.75 else 0.0
        else:
            x, y = 0.0, 1.0
        # A key is all or nothing, so it goes down for a part of the time.
        beat = time.monotonic() * 6 % 1
        keys = [key for key, much in (("d", x), ("a", -x), ("w", y), ("s", -y)) if much > 0.08 and beat < max(much, 0.25)]
        self.desk.holds(*keys)
        far = flat(it["goal"]["at"], stands["at"]) if it["goal"] else None
        name, now = (it["scene"], it["cue"]), time.monotonic()
        if self.near[0] != name or far is not None and far < self.near[1] - 1:
            self.near = (name, far or 0, now)
        elif now > self.near[2] + 25 / self.words.speed:
            self.note("rides and nothing comes of it", far=far, stands=stands)
            self.near = (name, far or 0, now)

    # What he decides.

    def chooses(self):
        """The answer that he goes for, once he had a moment to read them."""
        it, done = self.state, self.done.setdefault(self.state["scene"], set())
        names = [offer["id"] for offer in it["offers"]]
        if self.offered[0] != names:
            self.offered = (names, time.monotonic())
        if not names or time.monotonic() < self.offered[1] + 1.5 / self.words.speed:
            return None
        listed = [offer for offer in it["offers"] if offer["number"]]
        things = [offer for offer in it["offers"] if not offer["number"] and offer["at"] and offer["id"] not in done]
        turn = 0 if self.words.answers == "first" else -1
        return things[turn] if things else listed[turn] if listed else None

    def plays(self):
        it = self.state
        name = (it["scene"], it["cue"], json.dumps(it["says"]), it["directed"], tuple(offer["id"] for offer in it["offers"]))
        now, slow = time.monotonic(), 1 / self.words.speed
        if self.changed[0] != name:
            self.changed = (name, now)
        quiet = now - self.changed[1]
        if quiet > 10 * slow and not it["says"]:
            self.once("the camera is not his and nothing happens" if it["directed"] else "nothing happens", seconds=round(quiet, 1), goal=it["goal"],
                      event=it["event"], prompt=it["prompt"], dark=it["dark"])
        if it["stuck"]:
            self.once("nobody can walk", why=it["stuck"])
        if it["wrong"]:
            self.once("files are wrong", why=it["wrong"][:3])
        if it["directed"] or it["still"]:
            self.desk.holds()
            # In a scene that is all film there still are answers with a number.
            if not it["still"] and (wants := self.chooses()) and wants["number"]:
                self.answers(wants)
            return
        ride = it["ride"]
        on = ride and ride["stands"]
        self.fell = 0 if it["stands"] or on else self.fell or now
        if self.fell and now > self.fell + 1.5:
            self.once("falls")
        if ride and ride["prompt"] and it["prompt"] == ride["prompt"]:
            self.once("may ride", prompt=ride["prompt"])
            self.uses()
        wants = self.chooses()
        if wants and wants["number"]:
            return self.answers(wants)
        if on:
            return self.rides(ride)
        if wants:
            near = self.walks(wants["at"], wants["within"] * 0.75, wants["id"])
            if not near and it["prompt"] == wants["text"]:
                # The words are on already, and a table may keep him from going any nearer.
                self.desk.holds()
                near = True
            if near and self.looks(at=wants["at"]) and it["prompt"] == wants["text"] and self.uses():
                self.note("looks at", answer=wants["id"])
                self.done[it["scene"]].add(wants["id"])
            elif near and now > self.near[2] + 8 * slow:
                self.note("is there and cannot use it", answer=wants["id"], prompt=it["prompt"], at=wants["at"])
                self.done[it["scene"]].add(wants["id"])
            return
        # Something that he can take or do on his way there, or that he has before his eyes.
        if it["prompt"] and it["prompt"] not in [offer["text"] for offer in it["offers"]]:
            self.takes()
        if goal := it["goal"]:
            if self.walks(goal["at"], goal["within"], it["cue"]):
                self.looks(at=goal["faces"] or goal["at"])
            return
        self.goal = None
        self.desk.holds()
        if it["event"] and quiet > 3 * slow:
            self.once("waits for something else than a place", event=it["event"], prompt=it["prompt"])
            self.desk.holds("w")

    def takes(self):
        """Does what the words at the bottom say, but leaves doors alone that are not in his way."""
        prompt = self.state["prompt"]
        if not prompt or prompt.startswith(("Open", "Close")):
            return False
        if self.uses():
            self.once("does", prompt=prompt)
        return True

    def answers(self, wants):
        self.desk.holds()
        self.note("answers", answer=wants["id"], text=wants["text"], number=wants["number"])
        self.done[self.state["scene"]].add(wants["id"])
        self.desk.tap(str(wants["number"]))
        self.until(lambda it: wants["id"] not in [offer["id"] for offer in it["offers"]], 2)

    # What he does with the pages.

    def page(self):
        page = self.state.get("page")
        if page and (page["title"], len(page["rows"])) not in self.menus:
            self.menus.append((page["title"], len(page["rows"])))
            self.note("page", page=page)
            self.shot(f"page-{page['title'].replace(' ', '-')}-{len(page['rows'])}.jpg", "0.6")
        return page

    def has(self, words):
        page = self.next()["page"]
        return bool(page) and any(row[0].startswith(words) for row in page["rows"])

    def picks(self, words):
        """Goes to the row with these words with the arrows, and presses Enter."""
        for _ in range(30):
            page = self.page()
            if not page:
                return False
            at = next((index for index, row in enumerate(page["rows"]) if row[0].startswith(words)), None)
            if at is None:
                self.note("no such row", wanted=words, page=page)
                return False
            if page["chosen"] == at:
                self.desk.tap("enter")
                self.until(lambda it: it["page"] != page, 3)
                self.page()
                return True
            self.desk.tap("down" if page["chosen"] < at else "up")
            self.until(lambda it: it["page"] != page, 1)
        return False

    def pauses(self):
        self.desk.holds()
        self.desk.tap("esc")
        return self.until(lambda it: it["still"], 3) and self.page()

    def goes_on(self):
        for _ in range(6):
            if not self.state["still"]:
                return
            self.desk.tap("esc")
            self.until(lambda it: not it["still"], 0.5)

    def saves_and_loads(self):
        """Keeps this moment, plays on for a while and comes back to it."""
        was = self.state
        self.saved.add(was["scene"])
        self.pauses()
        if not (self.picks("Saved games") and self.picks("Slot 1")):
            return self.goes_on()
        # An empty one takes the game at once, and the others ask.
        if self.has("Overwrite"):
            self.picks("Overwrite")
            self.has("Cancel") and self.picks("Overwrite")
        self.page()
        self.goes_on()
        end = time.monotonic() + 6
        while time.monotonic() < end:
            self.next()
            self.plays()
        self.pauses()
        began = time.monotonic()
        self.picks("Saved games") and self.picks("Slot 1") and self.picks("Load")
        self.has("Cancel") and self.picks("Load")
        # What he did after he saved, he has not done.
        self.done.pop(was["scene"], None)
        back = self.until(lambda it: not it["still"], 60)
        it = back or self.state
        same = it["scene"] == was["scene"] and it["cue"] == was["cue"] and math.dist(it["feet"], was["feet"]) < 1.0
        self.note("came back" if same else "came back somewhere else", seconds=round(time.monotonic() - began, 1),
                  was=[was["scene"], was["cue"], round(was["second"], 1), was["feet"]], page=it["page"])
        self.goes_on()

    def looks_away(self):
        """Somebody else has the screen while he walks. He may not walk on."""
        self.saved.add("focus")
        env = {**os.environ, "WAYLAND_DISPLAY": self.words.display}
        other = subprocess.Popen(["foot", "sleep", "60"], env=env, stderr=subprocess.DEVNULL)
        lost = self.until(lambda it: not it["focus"], 5)
        at = self.next()["feet"]
        for _ in range(60):
            self.next()
        went = math.dist(at, self.state["feet"])
        self.note("lost the screen while he walked", noticed=bool(lost), walked_on=round(went, 2), still=self.state["still"], grabbed=self.state["grabbed"])
        other.send_signal(signal.SIGTERM)
        self.desk.held.clear()
        self.until(lambda it: it["focus"], 5)
        self.note("has the screen again", focus=self.state["focus"], still=self.state["still"])

    def run(self):
        self.until(lambda it: "scene" in it, 300)
        self.note("the first picture")
        if page := self.page():
            # He played before, and the game asks whether he goes on.
            self.note("comes back", page=page)
            self.picks("New game" if self.words.new else "Continue")
            self.has("Cancel") and self.picks("New game")
            self.until(lambda it: not it["still"], 60)
        last = None
        while True:
            it = self.next()
            now = time.monotonic()
            if it["scene"] != self.scene[0]:
                self.scene = (it["scene"], now)
                self.note("a scene begins", ms=round(it["ms"], 1))
            elif (it["cue"], it["directed"]) != last:
                self.note("cue", directed=it["directed"], goal=bool(it["goal"]))
            last = (it["cue"], it["directed"])
            if it["over"]:
                if it["scene"] == self.words.last and now > self.changed[1] + 15:
                    raise Ended("the end")
            if self.words.saves and it["scene"] not in self.saved and not it["directed"] and not it["still"] and now > self.scene[1] + self.words.saves:
                self.saves_and_loads()
            if self.words.away and "focus" not in self.saved and "w" in self.desk.held and now > self.began + self.words.away:
                self.looks_away()
            if now > self.began + self.words.most:
                raise Ended("time is up")
            self.plays()


def main():
    words = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    words.add_argument("--display", default="wayland-2")
    words.add_argument("--out", required=True)
    words.add_argument("--answers", choices=["first", "other"], default="first")
    words.add_argument("--speed", type=float, default=1)
    words.add_argument("--every", type=float, default=5, help="seconds between two pictures of the screen")
    words.add_argument("--saves", type=float, default=0, help="save and load once in every scene, so many seconds after it began")
    words.add_argument("--away", type=float, default=0, help="lose the screen while he walks, after so many seconds")
    words.add_argument("--new", action="store_true", help="begin again when there is a game to go on with")
    words.add_argument("--last", default="", help="the scene after which it is over")
    words.add_argument("--most", type=float, default=7000, help="seconds after which he stops")
    words.add_argument("command", nargs="+")
    words = words.parse_args()
    player = None
    try:
        player = Player(words, words.command)
        player.run()
    except Ended as why:
        print(why)
        if player:
            player.note("stops", why=str(why))
    finally:
        if player:
            player.desk.holds()
            if player.game.poll() is None:
                os.killpg(player.game.pid, signal.SIGTERM)


if __name__ == "__main__":
    main()
