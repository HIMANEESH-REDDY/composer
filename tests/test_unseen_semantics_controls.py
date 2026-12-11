"""Fail-closed checks for the held-out Jaro benchmark result classifier."""
from __future__ import annotations

from pathlib import Path
from subprocess import CompletedProcess
import tempfile
import unittest
from unittest.mock import patch

import test_unseen_semantics_public as benchmark


class JaroControlVerdictTests(unittest.TestCase):
    def setUp(self) -> None:
        self.tmp = tempfile.TemporaryDirectory(prefix="composer-jaro-control-")
        self.addCleanup(self.tmp.cleanup)
        self.root = Path(self.tmp.name)
        self.target = self.root / "target"
        (self.target / "src").mkdir(parents=True)
        (self.target / "tests").mkdir()
        (self.target / "Cargo.toml").write_text("[package]\nname='test'\nversion='0.1.0'\n")
        (self.target / "src/lib.rs").write_text("pub fn jaro(a: &str, b: &str) -> f64 { todo!() }")
        (self.target / "tests/reviewed_contract.rs").write_text(
            '#[test] fn check() { assert_eq!(jaro("x", "x"), 1.0); }'
        )

    def run_rejection(self, reason: str) -> dict:
        result = CompletedProcess(["composer"], 1, "", reason)
        with patch.object(benchmark, "cli", return_value=result):
            return benchmark.verify(
                self.root, self.root / "capsule", self.target,
                "wrong-semantic-target", "jaro=jaro(&str,&str)->f64", False
            )

    def test_wrong_behavior_rejection_requires_actual_failed_tests(self) -> None:
        row = self.run_rejection("Error: independent test result: FAILED, 0 passed; 1 failed")
        self.assertEqual(row["status"], "behavior_rejected")
        self.assertFalse((self.root / "published-wrong-semantic-target").exists())

    def test_infrastructure_or_preflight_error_cannot_fake_semantic_rejection(self) -> None:
        for message in (
            "Error: Unsafe(\"source checkout is dirty\")",
            "Error: Dependency(\"registry cache absent\")",
            "Error: timed out while running Docker",
            "Error: test result: ok. 1 passed; 0 failed",
        ):
            with self.subTest(message=message):
                with self.assertRaisesRegex(AssertionError, "not proven to be behavioral"):
                    self.run_rejection(message)

    def test_positive_case_cannot_pass_when_cli_failed(self) -> None:
        result = CompletedProcess(["composer"], 1, "", "test result: FAILED")
        with patch.object(benchmark, "cli", return_value=result):
            with self.assertRaisesRegex(AssertionError, "expected verified integration"):
                benchmark.verify(
                    self.root, self.root / "capsule", self.target,
                    "jaro-attempt-1", "jaro=jaro(&str,&str)->f64", True
                )


if __name__ == "__main__":
    unittest.main()
