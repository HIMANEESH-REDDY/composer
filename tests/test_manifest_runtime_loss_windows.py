"""Opt-in real provisioning subprocess on Windows, with no upstream code execution."""
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
import uuid

ROOT = Path(__file__).resolve().parent.parent
IMAGE = "sha256:168d3a5d10f2152f8e8d77b6843ac82c22a846cfefeef7afdf9aa630404e82a7"

@unittest.skipUnless(os.name == "nt" and (__name__ == "__main__" or os.environ.get("COMPOSER_TEST_DOCKER_LOSS") == "1"), "opt-in Windows Docker provisioner test")
class ProvisionerLoss(unittest.TestCase):
    def test_real_provisioner_refuses_missing_endpoint_then_recovers(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            manifest = root / "manifest"
            manifest.mkdir()
            cache = root / "empty-cache"
            cache.mkdir()
            (manifest / "pyproject.toml").write_text(
                '[project]\nname="composer-first-party-fixture"\nversion="0.0.0"\ndependencies=[]\n',
                encoding="utf-8")
            args = [sys.executable, "-I", str(ROOT/"scripts/provision-discovered-manifest.py"),
                    "python", "--manifest-root", str(manifest), "--cache", str(cache),
                    "--base-image-id", IMAGE, "--reviewed-local-cache"]
            def run(env):
                return subprocess.run(args, env=env, capture_output=True, text=True,
                                      encoding="utf-8", errors="replace", timeout=60)
            def verify(result):
                self.assertEqual(result.returncode, 0, result.stderr)
                proof = json.loads(result.stdout)
                self.assertEqual(proof["runtime_image_id"], IMAGE)
                self.assertEqual(proof["manifest_requirements"], {})
                self.assertTrue(proof["no_runtime_dependencies_declared"])
                self.assertFalse(proof["behavior_verified"])
                return proof
            baseline = verify(run(os.environ.copy()))
            unavailable = os.environ.copy()
            for key in ("DOCKER_CONTEXT", "DOCKER_TLS_VERIFY", "DOCKER_CERT_PATH", "DOCKER_TLS"):
                unavailable.pop(key, None)
            unavailable["DOCKER_HOST"] = "npipe:////./pipe/composer_provision_absent_" + uuid.uuid4().hex
            failed = run(unavailable)
            self.assertEqual(failed.returncode, 1)
            self.assertFalse(failed.stdout.strip())
            self.assertIn("manifest provisioning refused", failed.stderr.lower())
            self.assertIn("failed to connect", failed.stderr.lower())
            self.assertEqual(list(cache.iterdir()), [])
            recovered = verify(run(os.environ.copy()))
            self.assertEqual(baseline, recovered)
            print("PROVISIONER_BASELINE_PASS; REAL_ENDPOINT_FAILURE_REFUSED; EXPLICIT_CONTROL_RECOVERY_PASS; NO_UPSTREAM_EXECUTION")
if __name__ == "__main__":
    unittest.main(verbosity=2)
