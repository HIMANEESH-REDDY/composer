"""Opt-in tests against real frozen LangGraph artifacts; no upstream execution."""
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from run_cross_registry_remaining import cache_digest

REPO = Path(__file__).resolve().parents[1]
SCRIPT = Path(__file__).with_name("reassemble_reviewed_runtime.py")
REVIEW = REPO / "docs/validation/langgraph-runtime-parity-authorization-request-20261206.json"
AUTH = REPO / "docs/validation/langgraph-runtime-parity-owner-authorization-20261206.json"


@unittest.skipUnless(os.environ.get("COMPOSER_PARITY_INPUTS"), "requires real frozen reviewed inputs")
class ReviewedAssemblyTests(unittest.TestCase):
    def run_assembly(self, out, inputs, auth=AUTH):
        return subprocess.run([sys.executable, str(SCRIPT), "--inputs", str(inputs),
                               "--reviews", str(REVIEW), "--owner-authorization", str(auth),
                               "--output", str(out)], capture_output=True, text=True, timeout=90)

    def test_rebuild_exact_approved_tree(self):
        inputs = Path(os.environ["COMPOSER_PARITY_INPUTS"])
        with tempfile.TemporaryDirectory() as tmp:
            out = Path(tmp) / "assembled"
            p = self.run_assembly(out, inputs)
            self.assertEqual(p.returncode, 0, p.stderr)
            packet = json.loads(REVIEW.read_text())
            self.assertEqual(cache_digest(out / "parity-snapshots/extracted"), packet["snapshot_sha256"]["extracted"])
            self.assertEqual(cache_digest(out / "parity-snapshots/upstream"), packet["snapshot_sha256"]["upstream"])
            self.assertEqual(cache_digest(out / "wheelhouse"), packet["snapshot_sha256"]["wheelhouse"])
            self.assertEqual(len(list((out / "parity-snapshots/extracted").rglob("*.py"))), 132)
            refused = self.run_assembly(out, inputs)
            self.assertNotEqual(refused.returncode, 0)
            self.assertEqual(cache_digest(out / "parity-snapshots/extracted"), packet["snapshot_sha256"]["extracted"])

    def test_refuse_changed_authorization_before_creating_output(self):
        inputs = Path(os.environ["COMPOSER_PARITY_INPUTS"])
        with tempfile.TemporaryDirectory() as tmp:
            out = Path(tmp) / "assembled"
            auth = Path(tmp) / "modified-auth.json"
            data = json.loads(AUTH.read_text())
            data["reviews_sha256"] = "0" * 64
            auth.write_text(json.dumps(data), encoding="utf-8")
            p = self.run_assembly(out, inputs, auth)
            self.assertNotEqual(p.returncode, 0)
            self.assertIn("review file hash mismatch", p.stderr)
            self.assertFalse(out.exists())


if __name__ == "__main__":
    unittest.main()
