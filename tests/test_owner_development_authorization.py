"""Owner authorization tests at the acceptance CLI seam; no upstream execution."""
import hashlib
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch
import run_cross_registry_remaining as runner


class OwnerDevelopmentTests(unittest.TestCase):
    def test_exact_owner_input_is_forwarded_with_frozen_caches_and_development_scope(self):
        # Synthetic metadata and a refusing process boundary. No approval of a real source.
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            py, npm = root/"py", root/"npm"
            py.mkdir(); npm.mkdir()
            (npm/"fixture").write_bytes(b"test bytes")
            reviews = root/"reviews.json"
            source = {"repository":"https://github.com/example/fixture.git",
                      "commit":"1"*40,"license_reviewed":True}
            reviews.write_text(json.dumps({"entity-escape":{
                "python_image_id":"sha256:"+"a"*64,"node_image_id":"sha256:"+"b"*64,
                "approved_sources":[source],"manifest_provisioning":{"python_cache":str(py),"npm_cache":str(npm)}
            }}),encoding="utf-8")
            auth = root/"owner.json"
            attestation={"scope":"owner-authorized-development","owner":"test-owner",
                         "decision":"authorize-isolated-development","date":"2026-12-05",
                         "reviews_sha256":hashlib.sha256(reviews.read_bytes()).hexdigest(),
                         "evidence":"synthetic test evidence only",
                         "cache_sha256":{"entity-escape":{"python_cache":runner.cache_digest(py),"npm_cache":runner.cache_digest(npm)}}}
            auth.write_text(json.dumps(attestation),encoding="utf-8")
            report=root/"report"
            argv=["runner",str(root/"unused.exe"),str(report),"--reviews",str(reviews),
                  "--owner-authorization",str(auth),"--case","entity-escape"]
            def refuse(cmd, **kwargs):
                request=json.loads(Path(cmd[-1]).read_text())
                self.assertEqual(request["approved_sources"],[source])
                snapshot=Path(request["manifest_provisioning"]["npm_cache"])
                self.assertNotEqual(snapshot,npm)
                self.assertEqual((snapshot/"fixture").read_bytes(),b"test bytes")
                return subprocess.CompletedProcess(cmd,1,"","synthetic execution refusal")
            with patch.object(sys,"argv",argv), patch.object(runner.subprocess,"run",side_effect=refuse) as proc:
                self.assertEqual(runner.main(),1)
                proc.assert_called_once()
            record=json.loads((report/"entity-escape.json").read_text())
            self.assertEqual(record["authorization_scope"],"owner-authorized-development")
            self.assertIs(record["independent_release_certified"],False)
            self.assertEqual(record["status"],"failed")
            # Change a cache byte after authorization; execution must now be refused.
            (npm/"fixture").write_bytes(b"changed bytes")
            with patch.object(sys,"argv",argv), patch.object(runner.subprocess,"run") as proc:
                self.assertEqual(runner.main(),1)
                proc.assert_not_called()
            record=json.loads((report/"entity-escape.json").read_text())
            self.assertIn("reviewed cache digest mismatch",record["reason"])

    def test_mismatched_review_hash_refuses_before_execution(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            reviews = root / "reviews.json"
            reviews.write_text("{}", encoding="utf-8")
            authorization = root / "owner.json"
            authorization.write_text(json.dumps({
                "scope": "owner-authorized-development",
                "owner": "test-owner",
                "decision": "authorize-isolated-development",
                "date": "2026-12-05",
                "reviews_sha256": "0" * 64,
                "evidence": "test evidence only",
                "cache_sha256": {}
            }), encoding="utf-8")
            argv = ["runner", str(root / "unused.exe"), str(root / "reports"),
                    "--reviews", str(reviews), "--case", "entity-escape",
                    "--owner-authorization", str(authorization)]
            with patch.object(sys, "argv", argv), patch.object(runner.subprocess, "run") as proc:
                with self.assertRaisesRegex(ValueError, "review file hash mismatch"):
                    runner.main()
                proc.assert_not_called()
            self.assertFalse((root / "reports").exists())


if __name__ == "__main__":
    unittest.main()
