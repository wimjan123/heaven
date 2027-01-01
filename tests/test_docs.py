"""Verify Markdown links, AGENTS.md length, and crate documentation coverage."""

from pathlib import Path
import re
import unittest

ROOT = Path(__file__).resolve().parents[1]
LINK_RE = re.compile(r"\[[^\]]+\]\(([^)]+)\)")
HEADING_RE = re.compile(r"^#{1,6}\s+(.+?)\s*$", re.M)


def slugify(heading):
    text = re.sub(r"`([^`]*)`", r"\1", heading).strip().lower()
    text = re.sub(r"[^a-z0-9\s-]", "", text)
    return re.sub(r"\s+", "-", text)


class DocsTests(unittest.TestCase):
    def markdown_files(self):
        files = [ROOT / "README.md", ROOT / "AGENTS.md"]
        if (ROOT / "docs").is_dir():
            files.extend(sorted((ROOT / "docs").rglob("*.md")))
        return [f for f in files if f.is_file()]

    def test_all_relative_doc_links_resolve(self):
        broken = []
        for md in self.markdown_files():
            text = re.sub(r"```.*?```", "", md.read_text(), flags=re.S)
            for match in LINK_RE.finditer(text):
                raw = match.group(1).strip()
                if raw.startswith(("http://", "https://", "mailto:", "#")):
                    continue
                target_str, _, anchor = raw.partition("#")
                target = (md.parent / target_str).resolve()
                if not target.exists():
                    broken.append(f"{md.relative_to(ROOT)} -> {raw}")
                    continue
                if anchor and target.is_file() and target.suffix == ".md":
                    headings = {slugify(h) for h in HEADING_RE.findall(target.read_text())}
                    if anchor not in headings:
                        broken.append(f"{md.relative_to(ROOT)} -> {raw} (missing anchor #{anchor})")
        self.assertEqual(broken, [], "Broken documentation links:\n" + "\n".join(broken))

    def test_agents_md_stays_concise(self):
        words = len((ROOT / "AGENTS.md").read_text().split())
        self.assertLessEqual(words, 700, f"AGENTS.md has {words} words; keep it under 700 words")

    def test_architecture_doc_lists_every_crate(self):
        doc = (ROOT / "docs/architecture.md").read_text()
        for manifest in sorted((ROOT / "crates").glob("*/Cargo.toml")):
            crate = manifest.parent.name
            self.assertIn(f"`{crate}`", doc, f"Document crate {crate} in docs/architecture.md")

    def test_architecture_doc_lists_every_public_motion_module(self):
        doc = (ROOT / "docs/architecture.md").read_text()
        pub_mod = re.compile(r"^\s*pub\s+mod\s+([a-zA-Z0-9_]+)\s*;", re.M)
        missing = []
        for crate in ("heaven-anim", "heaven-clip"):
            src = (ROOT / "crates" / crate / "src/lib.rs").read_text()
            for mod in pub_mod.findall(src):
                if f"`{mod}`" not in doc:
                    missing.append(f"{crate}::{mod}")
        self.assertEqual(missing, [], "Document public motion modules in docs/architecture.md:\n" + "\n".join(missing))

    def test_docs_list_every_tool_script_and_example(self):
        combined = "\n".join(f.read_text() for f in self.markdown_files())
        missing = []
        for script in sorted((ROOT / "tools").glob("*.py")):
            if script.name.startswith("test_"):
                continue
            if script.name not in combined:
                missing.append(f"tools/{script.name}")
        for example in sorted((ROOT / "crates").glob("*/examples/*.rs")):
            if example.stem not in combined:
                missing.append(str(example.relative_to(ROOT)))
        self.assertEqual(missing, [], "Document every tool script and crate example in docs/ or README.md:\n" + "\n".join(missing))

    def test_scenes_doc_lists_every_benchmark_scene(self):
        doc = (ROOT / "docs/scenes.md").read_text()
        missing = [p.stem for p in sorted((ROOT / "crates/heaven-bench/scenes").glob("*.json")) if f"`{p.stem}`" not in doc]
        self.assertEqual(missing, [], "Document every benchmark scene in docs/scenes.md:\n" + "\n".join(missing))

    def test_architecture_doc_unsafe_policy_matches_guardrail(self):
        import sys

        sys.path.insert(0, str(Path(__file__).resolve().parent))
        import test_architecture  # noqa: E402

        doc = (ROOT / "docs/architecture.md").read_text()
        pure = set(test_architecture.PURE_CRATES)
        seen_crates = set()
        mismatches = []
        for line in doc.splitlines():
            m = re.match(r"^\|\s*`(heaven-[a-z]+)`\s*\|.*\|\s*([^|]+?)\s*\|$", line)
            if not m:
                continue
            crate, policy = m.group(1), m.group(2)
            seen_crates.add(crate)
            doc_forbids = "#![forbid(unsafe_code)]" in policy
            if doc_forbids != (crate in pure):
                mismatches.append(f"{crate}: docs={policy!r}, PURE_CRATES={crate in pure}")
        self.assertEqual(seen_crates, set(test_architecture.ALLOWED_CRATE_DEPS), "docs/architecture.md unsafe policy table must cover every workspace crate")
        self.assertEqual(mismatches, [], "docs/architecture.md unsafe policy drifted from tests/test_architecture.py:\n" + "\n".join(mismatches))


if __name__ == "__main__":
    unittest.main()
