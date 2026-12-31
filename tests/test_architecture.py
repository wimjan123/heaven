"""Enforce Heaven Engine standalone architecture: crate layering, lints, zero game coupling, and Slang version sync."""

import json
import os
from pathlib import Path
import re
import subprocess
import tempfile
import tomllib
import unittest

ROOT = Path(__file__).resolve().parents[1]

ALLOWED_CRATE_DEPS = {
    "heaven-asset": set(),
    "heaven-bake": {"heaven-asset"},
    "heaven-gpu": {"heaven-asset"},
    "heaven-anim": {"heaven-asset"},
    "heaven-tumble": {"heaven-asset"},
    "heaven-clip": {"heaven-asset", "heaven-anim", "heaven-bake", "heaven-tumble"},
    "heaven-render": {"heaven-asset", "heaven-gpu"},
    "heaven-scene": {"heaven-asset", "heaven-anim", "heaven-bake", "heaven-clip", "heaven-gpu", "heaven-render"},
    # The rules of a game: text, choices, walking, menus and sound. It draws nothing itself.
    "heaven-game": {"heaven-asset", "heaven-scene"},
    # Puts the two on the screen, and is all that a game has to call.
    "heaven-play": {"heaven-asset", "heaven-game", "heaven-gpu", "heaven-render", "heaven-scene"},
    # Interactive scene direction desktop app built on Rune. A tool: nothing may depend on it.
    "heaven-regie": {"heaven-asset", "heaven-clip", "heaven-game", "heaven-gpu", "heaven-play", "heaven-render", "heaven-scene"},
    # A tool for whoever works on the engine. It may see everything, and nothing may see it.
    "heaven-bench": {"heaven-asset", "heaven-anim", "heaven-bake", "heaven-clip", "heaven-gpu", "heaven-render", "heaven-tumble"},
}

# Only one crate knows the physics library, so another one would only change that crate.
PHYSICS_CRATE = "heaven-tumble"
PHYSICS_LIBRARIES = re.compile(r"^(?:rapier|parry|jolt|oxijolt|avian|physx|box3d)", re.IGNORECASE)

PURE_CRATES = ("heaven-anim", "heaven-bake", "heaven-bench", "heaven-clip", "heaven-regie", "heaven-render", "heaven-tumble")

# What one game puts in a hand is no word for an engine. Every file is looked at, also a new one, but for these older ones that name a
# material, a garment or make-up. Add none: say in a new file what it is for the engine.
FORBIDDEN_PROP_WORDS = re.compile(r"\b(?:cigarettes?|zippo|skis?|skiers?|ski[ -]?poles?|goggles|gloves?|lipstick|handbag)\b", re.IGNORECASE)
PROP_WORD_ROOTS = ("assets", "benchmarks", "crates", "docs", "shaders", "tools")
PROP_WORD_SUFFIXES = (".json", ".md", ".py", ".rs", ".slang", ".toml")
OLDER_PROP_WORDS = (
    "crates/heaven-anim/src/skeleton.rs",
    "crates/heaven-bake/src/wear/faults.rs",
    "crates/heaven-render/src/sharpen.rs",
    "shaders/looks/glove.slang",
    "shaders/looks/skin.slang",
)


def matching_lines(pattern, text):
    """Scan once in the common clean case. Split only matches for diagnostics."""
    if pattern.search(text):
        for number, line in enumerate(text.splitlines(), 1):
            if match := pattern.search(line):
                yield number, match[0]


def prop_words(root):
    """Every line below a folder that names a prop of a game, by its path from there."""
    hits = {}
    for base in PROP_WORD_ROOTS:
        for path in sorted((root / base).rglob("*")):
            if not path.is_file() or path.suffix not in PROP_WORD_SUFFIXES or "__pycache__" in path.parts:
                continue
            name = path.relative_to(root).as_posix()
            # The filename is line zero. An underscore separates words in identifiers.
            if match := FORBIDDEN_PROP_WORDS.search(name.replace("_", " ")):
                hits[name] = [f"{name}:0: {match[0]}"]
            for number, word in matching_lines(FORBIDDEN_PROP_WORDS, path.read_text().replace("_", " ")):
                hits.setdefault(name, []).append(f"{name}:{number}: {word}")
    return hits


FORBIDDEN_GAME_TOKENS = re.compile(r"(?<![./\w])\./(?:heaven(?![\w-])|ue\b)", re.IGNORECASE)
FORBIDDEN_MACHINE_PATHS = re.compile(r"(?<![A-Za-z0-9_.-])(?:/home/(?!sdk\b)[a-zA-Z0-9._-]+/|/Users/[a-zA-Z0-9._-]+/|C:\\Users\\|\.claude/)")
UNFINISHED_MACROS = re.compile(r"\b(?:todo|unimplemented)!\(")


def source_hits(pattern, assets):
    hits = []
    for base in (ROOT / "crates", ROOT / "shaders", ROOT / "tools", ROOT / assets):
        paths = [base] if base.is_file() else sorted(base.rglob("*"))
        for path in paths:
            if not path.is_file() or path.suffix in (".heav", ".svg", ".pyc") or "__pycache__" in path.parts:
                continue
            for number, word in matching_lines(pattern, path.read_text(errors="replace")):
                hits.append(f"{path.relative_to(ROOT)}:{number}: {word}")
    return hits


def tracked_files(root):
    # Git quotes non-ASCII names and embedded newlines unless the delimiter is NUL.
    raw = subprocess.check_output(["git", "ls-files", "-z"], cwd=root)
    return os.fsdecode(raw).split("\0")[:-1]


# Names of games, characters and places that must stay out, one on each line. The file itself is private, so Git ignores it.
PRIVATE_NAMES = ROOT / ".private-names"


def private_names():
    lines = PRIVATE_NAMES.read_text().splitlines() if PRIVATE_NAMES.is_file() else []
    names = [re.escape(line.strip()) for line in lines if line.strip() and not line.startswith("#")]
    return re.compile(r"(?<![A-Za-z0-9])(?:" + "|".join(names) + r")(?![a-z])", re.IGNORECASE) if names else None


class ArchitectureTests(unittest.TestCase):
    def test_crate_dependency_layering(self):
        raw = subprocess.check_output(["cargo", "metadata", "--no-deps", "--format-version", "1"], cwd=ROOT, text=True)
        meta = json.loads(raw)
        seen = set()
        for pkg in meta["packages"]:
            name = pkg["name"]
            seen.add(name)
            self.assertIn(name, ALLOWED_CRATE_DEPS, f"Update ALLOWED_CRATE_DEPS for new crate {name}")
            actual = {d["name"] for d in pkg["dependencies"] if d["name"].startswith("heaven") and d.get("kind") is None}
            forbidden = actual - ALLOWED_CRATE_DEPS[name]
            self.assertEqual(forbidden, set(), f"{name} must not depend on {sorted(forbidden)}")
        self.assertEqual(seen, set(ALLOWED_CRATE_DEPS))

    def test_only_one_crate_knows_the_physics_library(self):
        for manifest in sorted((ROOT / "crates").glob("*/Cargo.toml")):
            data = tomllib.loads(manifest.read_text())
            used = [name for table in ("dependencies", "dev-dependencies", "build-dependencies") for name in data.get(table, {})]
            found = sorted(name for name in used if PHYSICS_LIBRARIES.match(name))
            if manifest.parent.name != PHYSICS_CRATE:
                self.assertEqual(found, [], f"Only {PHYSICS_CRATE} may use a physics library, not {manifest.parent.name}")

    def test_nothing_depends_on_the_bench(self):
        for manifest in sorted((ROOT / "crates").glob("*/Cargo.toml")):
            data = tomllib.loads(manifest.read_text())
            for table in ("dependencies", "dev-dependencies", "build-dependencies"):
                self.assertNotIn("heaven-bench", data.get(table, {}), f"{manifest.parent.name} must not depend on heaven-bench")

    def test_no_file_names_a_prop_of_a_game(self):
        found = prop_words(ROOT)
        hits = [hit for name, own in found.items() if name not in OLDER_PROP_WORDS for hit in own]
        self.assertEqual(hits, [], "Say what it is for the engine, such as a rod, a box or a limp thing:\n" + "\n".join(hits))
        stale = set(OLDER_PROP_WORDS) - found.keys()
        self.assertFalse(stale, f"Remove unused prop word exceptions: {sorted(stale)}")

    def test_a_new_file_anywhere_is_looked_at_for_prop_words(self):
        new = (
            "crates/heaven-anim/src/hold/new.rs",
            "crates/heaven-anim/src/bed/new.rs",
            "crates/heaven-anim/src/prop/new.rs",
            "crates/heaven-anim/tests/new.rs",
            "crates/heaven-new/src/lib.rs",
            "shaders/new.slang",
            "shaders/looks/new.slang",
            "assets/new.json",
        )
        with tempfile.TemporaryDirectory() as folder:
            for name in new:
                path = Path(folder) / name
                path.parent.mkdir(parents=True, exist_ok=True)
                path.write_text("// A rod.\nfn takes_a_glove() {}\n")
            hits = prop_words(Path(folder))
            self.assertEqual(hits, {name: [f"{name}:2: glove"] for name in new})
            path = Path(folder) / "crates/new_glove.rs"
            path.touch()
            self.assertEqual(prop_words(Path(folder))["crates/new_glove.rs"], ["crates/new_glove.rs:0: glove"])

    def test_source_diagnostics_preserve_boundaries_and_line_numbers(self):
        cases = [
            (FORBIDDEN_GAME_TOKENS, "../heaven ./heaven-cli\n./Heaven\n./ue", [(2, "./Heaven"), (3, "./ue")]),
            (FORBIDDEN_MACHINE_PATHS, "/home/sdk/lib\n/home/example/file", [(2, "/home/example/")]),
            (UNFINISHED_MACROS, "not_todo!()\ntodo!()\nunimplemented!()", [(2, "todo!("), (3, "unimplemented!(")]),
        ]
        for pattern, text, expected in cases:
            with self.subTest(pattern=pattern):
                self.assertEqual(list(matching_lines(pattern, text)), expected)

    def test_tracked_paths_preserve_unicode_and_newlines(self):
        with tempfile.TemporaryDirectory() as folder:
            name = "café example.pem" if os.name == "nt" else "café\nexample.pem"
            subprocess.run(["git", "init", "-q"], cwd=folder, check=True)
            (Path(folder) / name).touch()
            subprocess.run(["git", "add", "-f", "--", name], cwd=folder, check=True)
            self.assertEqual(tracked_files(folder), [name])

    def test_pure_crates_forbid_unsafe(self):
        for crate in PURE_CRATES:
            crate_dir = ROOT / "crates" / crate
            lib_path = crate_dir / "src/lib.rs"
            lib = (lib_path if lib_path.is_file() else crate_dir / "src/main.rs").read_text()
            self.assertIn("#![forbid(unsafe_code)]", lib, f"{crate} must forbid unsafe_code")
            examples_dir = crate_dir / "examples"
            if examples_dir.is_dir():
                for example in sorted(examples_dir.glob("*.rs")):
                    self.assertIn(
                        "#![forbid(unsafe_code)]",
                        example.read_text(),
                        f"{example.relative_to(ROOT)} must forbid unsafe_code",
                    )

    def test_workspace_lints_inherited(self):
        ws = tomllib.loads((ROOT / "Cargo.toml").read_text())
        lints = ws.get("workspace", {}).get("lints", {})
        self.assertIn("rust", lints)
        self.assertIn("clippy", lints)
        for manifest in sorted((ROOT / "crates").glob("*/Cargo.toml")):
            data = tomllib.loads(manifest.read_text())
            self.assertIs(data.get("lints", {}).get("workspace"), True, f"{manifest.relative_to(ROOT)} must inherit workspace lints")

    def test_rustfmt_is_enabled(self):
        cfg = (ROOT / "rustfmt.toml").read_text()
        self.assertNotRegex(cfg, r"disable_all_formatting\s*=\s*true")

    def test_no_unimplemented_macros_in_crates(self):
        hits = []
        for rs in sorted((ROOT / "crates").rglob("*.rs")):
            for number, _ in matching_lines(UNFINISHED_MACROS, rs.read_text()):
                hits.append(f"{rs.relative_to(ROOT)}:{number}")
        self.assertEqual(hits, [], "Remove unfinished todo!/unimplemented! macros:\n" + "\n".join(hits))

    def test_no_game_specific_coupling_in_engine_sources(self):
        hits = source_hits(FORBIDDEN_GAME_TOKENS, "assets/translate.json")
        self.assertEqual(hits, [], "Engine sources must stay game-agnostic:\n" + "\n".join(hits))

    def test_no_private_names_in_tracked_files(self):
        names = private_names()
        if names is None:
            self.skipTest("no .private-names file here")
        hits = []
        for name in tracked_files(ROOT):
            path = ROOT / name
            if not path.is_file() or path.suffix in (".heav", ".lock") or path.name.startswith("LICENSE"):
                continue
            hits += [f"{name}:{i}" for i, line in enumerate(path.read_text(errors="replace").splitlines(), 1) if names.search(line)]
        self.assertEqual(hits, [], "Private names in tracked files:\n" + "\n".join(hits))

    def test_shared_translate_json_contains_no_game_paths(self):
        data = json.loads((ROOT / "assets/translate.json").read_text())
        self.assertIn("parents", data)
        self.assertNotIn("materials", data)
        self.assertGreaterEqual(len(data["parents"]), 16)

        def walk(node, where):
            if isinstance(node, dict):
                for key, value in node.items():
                    self.assertFalse(key.startswith("/Game/"), f"Game-specific key {key} at {where}")
                    walk(value, f"{where}.{key}")
            elif isinstance(node, list):
                for idx, value in enumerate(node):
                    walk(value, f"{where}[{idx}]")
            elif isinstance(node, str):
                self.assertFalse(node.startswith("/Game/"), f"Game-specific value {node} at {where}")

        walk(data, "root")

    def test_slang_version_is_in_sync(self):
        setup_m = re.search(r'^SLANG\s*=\s*"([^"]+)"', (ROOT / "tools/setup.py").read_text(), re.M)
        build_m = re.search(r'const SLANG_VERSION:\s*&str\s*=\s*"([^"]+)"', (ROOT / "crates/heaven-gpu/build.rs").read_text())
        shader_m = re.search(r'const VERSION:\s*&str\s*=\s*"([^"]+)"', (ROOT / "crates/heaven-gpu/src/shader.rs").read_text())
        self.assertIsNotNone(setup_m)
        self.assertIsNotNone(build_m)
        self.assertIsNotNone(shader_m)
        self.assertEqual(
            {setup_m.group(1), build_m.group(1), shader_m.group(1)},
            {setup_m.group(1)},
            "Slang version mismatch across tools/setup.py, heaven-gpu/build.rs, and heaven-gpu/src/shader.rs",
        )

    def test_no_machine_specific_paths_in_engine_sources(self):
        hits = source_hits(FORBIDDEN_MACHINE_PATHS, "assets")
        self.assertEqual(hits, [], "Remove personal or machine-specific paths from engine sources:\n" + "\n".join(hits))

    def test_git_tracks_no_secrets_or_generated_files(self):
        tracked = tracked_files(ROOT)
        bad = [
            p
            for p in tracked
            if p.startswith(("target/", "Saved/"))
            or p in ("shaders/kinds.slang", ".private-names")
            or p.endswith((".key", ".pem"))
            or Path(p).name.startswith(".env")
        ]
        self.assertEqual(bad, [], "Forbidden files tracked in Git:\n" + "\n".join(bad))


if __name__ == "__main__":
    unittest.main()
