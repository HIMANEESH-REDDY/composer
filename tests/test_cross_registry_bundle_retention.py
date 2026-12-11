"""Acceptance-runner retention tests; no real upstream execution or approval."""
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

import run_cross_registry_remaining as runner


class RetentionTests(unittest.TestCase):
    def test_retention_preserves_bytes_and_separate_trial_paths(self):
        # Filesystem-only test; these are not construction artifacts.
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            retained = []
            for i in range(3):
                with tempfile.TemporaryDirectory(dir=root) as trial:
                    published = Path(trial) / "output"
                    published.mkdir()
                    (published / "fixture.txt").write_bytes(bytes([i]))
                    relative = runner.retain_verified_bundle(published, root, "test")
                    retained.append(root / relative)
                    self.assertFalse(published.exists())
            self.assertEqual(len(set(retained)), 3)
            for i, path in enumerate(retained):
                self.assertEqual((path / "fixture.txt").read_bytes(), bytes([i]))

    def test_missing_publication_is_refused(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            with self.assertRaises(ValueError):
                runner.retain_verified_bundle(root / "missing", root, "test")
            self.assertFalse((root / "bundles").exists())

    def test_retention_option_does_not_keep_failed_construction(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            reviews = root / "reviews.json"
            reviews.write_text(json.dumps({"entity-escape": {
                "python_image_id": "", "node_image_id": "",
                "approved_sources": [], "manifest_provisioning": {},
            }}), encoding="utf-8")
            report = root / "report"
            argv = ["runner", str(root / "unused.exe"), str(report),
                    "--reviews", str(reviews), "--case", "entity-escape",
                    "--retain-bundles"]
            diagnostic = "exact approved sources required; " + "x" * 5000 + "; discovery_diagnostics=retained-marker"
            def refuse(argv, **kwargs):
                return subprocess.CompletedProcess(argv, 1, "", diagnostic)
            with patch.object(sys, "argv", argv), patch.object(runner.subprocess, "run", side_effect=refuse):
                self.assertEqual(runner.main(), 1)
            record = json.loads((report / "entity-escape.json").read_text(encoding="utf-8"))
            self.assertEqual(record["status"], "failed")
            self.assertEqual(record["reason"], diagnostic[:4000])
            self.assertEqual((report / "entity-escape.stderr.log").read_text(encoding="utf-8"), diagnostic)
            self.assertNotIn("retained_bundle", record)
            self.assertFalse((report / "bundles").exists())


if __name__ == "__main__":
    unittest.main()
