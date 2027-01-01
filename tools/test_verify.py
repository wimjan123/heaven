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

    def test_scene_gpu_test_filter_covers_every_heaven_no_card_test_in_heaven_scene(self):
        import re

        root = VERIFY.parents[1]
        verify_text = VERIFY.read_text()
        found = set()
        for rs in sorted((root / "crates/heaven-scene/src").rglob("*.rs")):
            text = rs.read_text()
            if "HEAVEN_NO_CARD" not in text:
                continue
            mod = rs.relative_to(root / "crates/heaven-scene/src").with_suffix("").as_posix().replace("/", "::")
            for m in re.finditer(r"#\[test\]\s*fn\s+(\w+)\s*\([^)]*\)\s*\{([^}]*HEAVEN_NO_CARD)", text, re.S):
                found.add(f"{mod}::tests::{m.group(1)}")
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
