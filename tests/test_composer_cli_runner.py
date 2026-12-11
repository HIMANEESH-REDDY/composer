"""Tests that a Composer acceptance run does not hold Cargo's Windows executable open."""
from __future__ import annotations

import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest
from unittest.mock import patch

import test_pinned_public_multifile as harness


class IsolatedComposerCliTest(unittest.TestCase):
    def test_pinned_clone_disables_windows_line_ending_conversion(self) -> None:
        calls: list[tuple[str, ...]] = []
        sha = "f" * 40
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "upstream"
            def fake_run(*args: str, **_kwargs: object) -> subprocess.CompletedProcess[str]:
                calls.append(tuple(args))
                stdout = sha if "rev-parse" in args else ""
                return subprocess.CompletedProcess(args, 0, stdout, "")
            with patch.object(harness, "run", side_effect=fake_run):
                harness.clone_exact("https://github.com/owner/source.git", sha, path)
        self.assertIn("--config", calls[0])
        self.assertIn("core.autocrlf=false", calls[0])
        self.assertTrue(any("checkout" in call for call in calls))
        self.assertEqual(len(calls), 4)

    def test_builds_once_and_runs_a_separate_binary_copy(self) -> None:
        with tempfile.TemporaryDirectory(prefix="composer-cli-runner-test-") as directory:
            target_dir = Path(directory)
            exe_name = "composer.exe" if os.name == "nt" else "composer"
            binary = target_dir / "debug" / exe_name
            binary.parent.mkdir()
            binary.write_bytes(b"frozen-test-binary")
            calls: list[tuple[str, ...]] = []

            def fake_run(*args: str, **_kwargs: object) -> subprocess.CompletedProcess[str]:
                calls.append(tuple(args))
                return subprocess.CompletedProcess(args, 0, "ok", "")

            harness.isolated_composer_cli.cache_clear()
            with patch.dict(os.environ, {"CARGO_TARGET_DIR": str(target_dir)}):
                with patch.object(harness, "run", side_effect=fake_run):
                    private = harness.isolated_composer_cli()
                    self.assertNotEqual(private, binary)
                    self.assertEqual(private.read_bytes(), binary.read_bytes())
                    first = harness.cli("--help")
                    second = harness.cli("--version")
            self.assertEqual(first.returncode, 0)
            self.assertEqual(second.returncode, 0)
            self.assertEqual(
                calls[0], ("cargo", "build", "--locked", "--jobs", "1", "-p", "composer-cli")
            )
            self.assertEqual(calls[1], (str(private), "--help"))
            self.assertEqual(calls[2], (str(private), "--version"))
            self.assertEqual(len(calls), 3, "Only one Cargo build is permitted per test process")
            harness.isolated_composer_cli.cache_clear()
            shutil.rmtree(private.parent)


if __name__ == "__main__":
    unittest.main()
