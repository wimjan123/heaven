"""Tests for tools/verify GPU-trigger detection."""

import os
import shutil
import subprocess
import tempfile
import unittest
from pathlib import Path

VERIFY = Path(__file__).resolve().parent / "verify"


class VerifyGpuTriggerTest(unittest.TestCase):
    def make_repo(self) -> Path:
        tmp = Path(tempfile.mkdtemp(prefix="heaven-verify-test-"))
        self.addCleanup(shutil.rmtree, tmp, True)
        (tmp / "tools").mkdir()
        dest = tmp / "tools/verify"
        shutil.copy2(VERIFY, dest)
        env = {
            **os.environ,
            "GIT_AUTHOR_NAME": "test",
            "GIT_AUTHOR_EMAIL": "test@example.com",
            "GIT_COMMITTER_NAME": "test",
            "GIT_COMMITTER_EMAIL": "test@example.com",
        }
        subprocess.run(["git", "init", "-b", "master"], cwd=tmp, check=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        subprocess.run(["git", "add", "tools/verify"], cwd=tmp, check=True)
        subprocess.run(["git", "commit", "-m", "init"], cwd=tmp, env=env, check=True, stdout=subprocess.DEVNULL)
        subprocess.run(["git", "update-ref", "refs/remotes/origin/master", "HEAD"], cwd=tmp, check=True)
        return tmp

    def needs_flag(self, repo: Path, flag: str, *extra_args: str, no_card: bool = False) -> bool:
        env = os.environ.copy()
        if no_card:
            env["HEAVEN_NO_CARD"] = "1"
        else:
            env.pop("HEAVEN_NO_CARD", None)
        res = subprocess.run([str(repo / "tools/verify"), flag, *extra_args], cwd=repo, env=env, capture_output=True, text=True)
        self.assertIn(res.returncode, (0, 1), res.stderr)
        return res.returncode == 0

    def needs_gpu(self, repo: Path, *extra_args: str, no_card: bool = False) -> bool:
        return self.needs_flag(repo, "--needs-gpu", *extra_args, no_card=no_card)

    def needs_handling(self, repo: Path, *extra_args: str) -> bool:
        return self.needs_flag(repo, "--needs-handling", *extra_args)

    def test_triggers_gpu_for_transitive_gpu_crate_dependencies(self):
        for rel in [
            "crates/heaven-asset/src/lib.rs",
            "crates/heaven-anim/src/lib.rs",
            "crates/heaven-bake/src/lib.rs",
            "crates/heaven-render/src/lib.rs",
            "crates/heaven-scene/src/lib.rs",
            "shaders/frame.slang",
            "assets/grounds.json",
            "Cargo.toml",
            "tools/verify",
        ]:
            with self.subTest(path=rel):
                repo = self.make_repo()
                p = repo / rel
                p.parent.mkdir(parents=True, exist_ok=True)
                with p.open("a") as fh:
                    fh.write("\n# changed\n")
                self.assertTrue(self.needs_gpu(repo), f"expected GPU tests for {rel}")

    def test_skips_gpu_for_docs_tools_and_leaf_non_gpu_crates(self):
        for rel in [
            "docs/architecture.md",
            "README.md",
            "AGENTS.md",
            "CONTRIBUTING.md",
            ".ignore",
            ".config/nextest.toml",
            "benchmarks/handling.json",
            "tools/check.py",
            "tests/test_architecture.py",
            "crates/heaven-game/src/lib.rs",
            "crates/heaven-play/src/lib.rs",
            "crates/heaven-regie/src/lib.rs",
        ]:
            with self.subTest(path=rel):
                repo = self.make_repo()
                p = repo / rel
                p.parent.mkdir(parents=True, exist_ok=True)
                p.write_text("# changed\n")
                self.assertFalse(self.needs_gpu(repo), f"expected GPU skip for {rel}")

    def test_handling_gate_triggers_for_motion_and_bench_changes_only(self):
        for rel in [
            "crates/heaven-asset/src/prop.rs",
            "crates/heaven-anim/src/handling.rs",
            "crates/heaven-tumble/src/world.rs",
            "crates/heaven-clip/src/scene.rs",
            "crates/heaven-bench/src/gate.rs",
            "benchmarks/handling.json",
            "assets/grounds.json",
            "Cargo.toml",
        ]:
            with self.subTest(trigger=rel):
                repo = self.make_repo()
                p = repo / rel
                p.parent.mkdir(parents=True, exist_ok=True)
                p.write_text("# changed\n")
                self.assertTrue(self.needs_handling(repo), f"expected handling gate for {rel}")
        for rel in [
            "docs/architecture.md",
            "crates/heaven-regie/src/app.rs",
            "crates/heaven-render/src/lib.rs",
            "shaders/frame.slang",
        ]:
            with self.subTest(skip=rel):
                repo = self.make_repo()
                p = repo / rel
                p.parent.mkdir(parents=True, exist_ok=True)
                p.write_text("# changed\n")
                self.assertFalse(self.needs_handling(repo), f"expected handling gate skip for {rel}")

    def test_unicode_paths_do_not_bypass_triggers_via_git_quoting(self):
        env = {
            **os.environ,
            "GIT_AUTHOR_NAME": "test",
            "GIT_AUTHOR_EMAIL": "test@example.com",
            "GIT_COMMITTER_NAME": "test",
            "GIT_COMMITTER_EMAIL": "test@example.com",
        }
        for committed in (False, True):
            with self.subTest(committed=committed):
                repo = self.make_repo()
                scene = repo / "crates/heaven-bench/scenes/café.json"
                scene.parent.mkdir(parents=True, exist_ok=True)
                scene.write_text("{}\n")
                if committed:
                    subprocess.run(["git", "add", "--", str(scene.relative_to(repo))], cwd=repo, check=True)
                    subprocess.run(["git", "commit", "-m", "add unicode scene"], cwd=repo, env=env, check=True, stdout=subprocess.DEVNULL)
                self.assertTrue(self.needs_handling(repo), "Unicode path in heaven-bench must trigger handling gate")
                self.assertTrue(self.needs_gpu(repo), "Unicode path in heaven-bench must trigger GPU tests")

                doc_repo = self.make_repo()
                doc = doc_repo / "docs/café.md"
                doc.parent.mkdir(parents=True, exist_ok=True)
                doc.write_text("# doc\n")
                if committed:
                    subprocess.run(["git", "add", "--", str(doc.relative_to(doc_repo))], cwd=doc_repo, check=True)
                    subprocess.run(["git", "commit", "-m", "add unicode doc"], cwd=doc_repo, env=env, check=True, stdout=subprocess.DEVNULL)
                self.assertFalse(self.needs_handling(doc_repo), "Unicode doc path should skip handling gate")
                self.assertFalse(self.needs_gpu(doc_repo), "Unicode doc path should skip GPU tests")

    def test_scene_gpu_test_filter_covers_every_heaven_no_card_test_in_heaven_scene(self):
        import re

        root = VERIFY.parents[1]
        verify_text = VERIFY.read_text()

        def find_no_card_tests(rs_path: Path, base_mod: str) -> set[str]:
            text = rs_path.read_text()
            if "HEAVEN_NO_CARD" not in text:
                return set()
            found_tests = set()
            mod_stack: list[tuple[str, int]] = []
            depth = 0
            pending_test = False
            token_re = re.compile(r"#\[test\]|\bmod\s+(\w+)\s*\{|\bfn\s+(\w+)\b|[{}]")
            pos = 0
            while m := token_re.search(text, pos):
                tok = m.group(0)
                pos = m.end()
                if tok == "#[test]":
                    pending_test = True
                elif m.group(1):
                    depth += 1
                    mod_stack.append((m.group(1), depth))
                elif m.group(2) and pending_test:
                    fn_name = m.group(2)
                    pending_test = False
                    brace = text.find("{", pos)
                    if brace == -1:
                        continue
                    fn_depth = 1
                    i = brace + 1
                    while i < len(text) and fn_depth > 0:
                        if text[i] == "{":
                            fn_depth += 1
                        elif text[i] == "}":
                            fn_depth -= 1
                        i += 1
                    if "HEAVEN_NO_CARD" in text[brace:i]:
                        parts = [p for p in [base_mod, *(name for name, _ in mod_stack), fn_name] if p]
                        found_tests.add("::".join(parts))
                    pos = i
                elif tok == "{":
                    depth += 1
                elif tok == "}":
                    while mod_stack and mod_stack[-1][1] == depth:
                        mod_stack.pop()
                    depth = max(0, depth - 1)
            return found_tests

        found = set()
        src_root = root / "crates/heaven-scene/src"
        for rs in sorted(src_root.rglob("*.rs")):
            rel = rs.relative_to(src_root).with_suffix("")
            parts = list(rel.parts)
            if parts[-1] in ("lib", "mod"):
                parts.pop()
            base_mod = "::".join(parts)
            found.update(find_no_card_tests(rs, base_mod))
        self.assertTrue(found, "expected at least one GPU test in crates/heaven-scene/src")
        for test_name in sorted(found):
            self.assertIn(test_name, verify_text, f"Add {test_name} to SCENE_GPU_TESTS in tools/verify")

    def test_respects_no_card_and_explicit_flags(self):
        repo = self.make_repo()
        (repo / "docs").mkdir()
        (repo / "docs/x.md").write_text("hi\n")
        self.assertTrue(self.needs_gpu(repo, "--full"))
        self.assertFalse(self.needs_gpu(repo, "--full", no_card=True))
        self.assertFalse(self.needs_gpu(repo, "--cpu"))

    def test_rename_out_of_shaders_still_triggers_gpu(self):
        env = {
            **os.environ,
            "GIT_AUTHOR_NAME": "test",
            "GIT_AUTHOR_EMAIL": "test@example.com",
            "GIT_COMMITTER_NAME": "test",
            "GIT_COMMITTER_EMAIL": "test@example.com",
        }
        for commit_rename in (False, True):
            with self.subTest(committed=commit_rename):
                repo = self.make_repo()
                (repo / "shaders").mkdir()
                (repo / "docs").mkdir()
                (repo / "shaders/add.slang").write_text("float f() { return 1.0; }\n")
                subprocess.run(["git", "add", "shaders/add.slang"], cwd=repo, check=True)
                subprocess.run(["git", "commit", "-m", "add shader"], cwd=repo, env=env, check=True, stdout=subprocess.DEVNULL)
                subprocess.run(["git", "update-ref", "refs/remotes/origin/master", "HEAD"], cwd=repo, check=True)
                subprocess.run(["git", "mv", "shaders/add.slang", "docs/add.slang"], cwd=repo, check=True)
                if commit_rename:
                    subprocess.run(["git", "commit", "-m", "move shader"], cwd=repo, env=env, check=True, stdout=subprocess.DEVNULL)
                self.assertTrue(self.needs_gpu(repo))


if __name__ == "__main__":
    unittest.main()
