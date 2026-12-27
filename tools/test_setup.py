"""Offline regression tests for the Heaven Engine SDK setup script."""

import os
from pathlib import Path
import sys
import tempfile
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parent))
import setup  # noqa: E402


class SetupTests(unittest.TestCase):
    def test_sdk_dir_follows_engine_precedence(self):
        with patch.dict(os.environ, {"HOME": "/user"}, clear=True):
            self.assertEqual(setup.sdk_dir(), Path("/user/.cache/heaven-engine/sdk"))
            os.environ["XDG_CACHE_HOME"] = "/cache"
            self.assertEqual(setup.sdk_dir(), Path("/cache/heaven-engine/sdk"))
            os.environ["HEAVEN_HOME"] = "/shared"
            self.assertEqual(setup.sdk_dir(), Path("/shared/sdk"))
            os.environ["HEAVEN_SDK"] = "/explicit-sdk"
            self.assertEqual(setup.sdk_dir(), Path("/explicit-sdk"))
            self.assertEqual(setup.sdk_dir(Path("/cli-sdk")), Path("/cli-sdk"))

    def test_relative_sdk_dir_is_rejected(self):
        with patch.dict(os.environ, {"HEAVEN_SDK": "relative/path"}, clear=True):
            with self.assertRaisesRegex(SystemExit, "absolute paths"):
                setup.sdk_dir()

    def test_check_does_not_download_or_create_missing_files(self):
        with tempfile.TemporaryDirectory() as work, patch.object(setup, "fetch") as fetch:
            sdk = Path(work) / "sdk"
            with self.assertRaisesRegex(SystemExit, "Missing Slang"):
                setup.slang(sdk, check=True)
            with self.assertRaisesRegex(SystemExit, "Missing"):
                setup.dlss(sdk, check=True, driver_major=615)
            with self.assertRaisesRegex(SystemExit, "Missing cargo-xwin"):
                setup.xwin(sdk, check=True)
            with self.assertRaisesRegex(SystemExit, "Missing sccache"):
                setup.sccache(sdk, check=True)
            with self.assertRaisesRegex(SystemExit, "Missing cargo-nextest"):
                setup.nextest(sdk, check=True)
            fetch.assert_not_called()
            self.assertFalse(sdk.exists())

    def test_incomplete_cached_slang_headers_fail_offline(self):
        with tempfile.TemporaryDirectory() as work, patch.object(setup, "fetch") as fetch:
            sdk = Path(work)
            folder = sdk / f"slang-{setup.SLANG}"
            for name in ("bin/slangc", "include/slang.h", "lib/libslang-compiler.so"):
                (folder / name).parent.mkdir(parents=True, exist_ok=True)
                (folder / name).touch()
            with self.assertRaisesRegex(SystemExit, "slang-com-ptr"):
                setup.slang(sdk, check=True)
            fetch.assert_not_called()

    def test_bad_downloads_are_rejected_before_extraction(self):
        with tempfile.TemporaryDirectory() as work, patch.object(setup, "fetch", return_value=b"incomplete"):
            sdk = Path(work) / "sdk"
            with self.assertRaisesRegex(SystemExit, "checksum"):
                setup.slang(sdk, check=False)
            with self.assertRaisesRegex(SystemExit, "checksum"):
                setup.dlss(sdk, check=False, driver_major=615)
            self.assertFalse(sdk.exists())

    def test_setup_preserves_a_runtime_for_a_different_driver(self):
        with tempfile.TemporaryDirectory() as work:
            sdk = Path(work)
            old = sdk / "dlss/lib" / f"libnvidia-ngx-dlssd.so.{setup.OLDER}"
            old.parent.mkdir(parents=True)
            old.write_bytes(b"old")
            with self.assertRaisesRegex(SystemExit, "Unexpected DLSS runtime"):
                setup.dlss(sdk, check=False, driver_major=615)
            self.assertEqual(old.read_bytes(), b"old")


if __name__ == "__main__":
    unittest.main()
