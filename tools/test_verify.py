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

    def needs_gpu(self, repo: Path, *extra_args: str, no_card: bool = False) -> bool:
        env = os.environ.copy()
        if no_card:
            env["HEAVEN_NO_CARD"] = "1"
        else:
            env.pop("HEAVEN_NO_CARD", None)
        res = subprocess.run([str(repo / "tools/verify"), "--needs-gpu", *extra_args], cwd=repo, env=env, capture_output=True, text=True)
        self.assertIn(res.returncode, (0, 1), res.stderr)
        return res.returncode == 0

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
            "tools/check.py",
            "tests/test_architecture.py",
            "crates/heaven-game/src/lib.rs",
            "crates/heaven-play/src/lib.rs",
        ]:
            with self.subTest(path=rel):
                repo = self.make_repo()
                p = repo / rel
                p.parent.mkdir(parents=True, exist_ok=True)
                p.write_text("# changed\n")
                self.assertFalse(self.needs_gpu(repo), f"expected GPU skip for {rel}")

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
