"""Opt-in Windows integration: real Docker client, isolated missing endpoint.
No real constructor, third-party source, container execution or daemon shutdown.
"""
import contextlib
import io
import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest
from unittest.mock import patch
import uuid
import run_identifier_utf8_runtime_checked_acceptance as runner

IMAGES = [
    "sha256:168d3a5d10f2152f8e8d77b6843ac82c22a846cfefeef7afdf9aa630404e82a7",
    "sha256:4e5e4d771c83a7427bf92fa7706b43a3bb0e0374ff2583319a4af2e46e05e694",
]
REAL_RUN = subprocess.run

@unittest.skipUnless(os.name == "nt" and (__name__ == "__main__" or os.environ.get("COMPOSER_TEST_DOCKER_LOSS") == "1"), "opt-in Windows Docker client test")
class RuntimeLossIntegration(unittest.TestCase):
    def test_real_client_loss_after_healthy_preflight(self):
        runner.verify_runtime(IMAGES)
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            exe = root / "first-party-test-placeholder.exe"
            exe.write_bytes(b"not an executable; never launched")
            reviews = root / "reviews.json"
            review = {"manifest_provisioning": {}, "reviewed_bundles": []}
            reviews.write_text(json.dumps({runner.NAME: review}), encoding="utf-8")
            auth = root / "synthetic-owner.json"
            auth.write_text("{}", encoding="utf-8")
            marker = auth.with_name(auth.name + ".consumed")
            output = root / "output"
            packet = {"cache_sha256": {}, "runtime_images": IMAGES,
                      "fixture_sha256": "test", "component_contract_sha256": "test",
                      "reviewed_bundles": [], "executor_sha256": runner.sha(exe.read_bytes())}
            expected = dict(packet, reviews_sha256=runner.sha(reviews.read_bytes()),
                            output=str(output.resolve()), requested_construction_attempts=1)
            digest = runner.sha(runner.canonical(expected).encode())
            approval = {"evidence": digest, "cache_sha256": {runner.NAME: {}}}
            count = []
            def intercept(args, *a, **kw):
                if args[0] != str(exe.resolve()):
                    return REAL_RUN(args, *a, **kw)
                self.assertTrue(marker.exists())
                count.append(1)
                env = dict(os.environ)
                for k in ("DOCKER_CONTEXT", "DOCKER_TLS_VERIFY", "DOCKER_CERT_PATH", "DOCKER_TLS"):
                    env.pop(k, None)
                env["DOCKER_HOST"] = "npipe:////./pipe/composer_test_absent_" + uuid.uuid4().hex
                failure = REAL_RUN(["docker", "info", "--format", "{{.OSType}}"],
                                   env=env, capture_output=True, text=True,
                                   encoding="utf-8", errors="replace", timeout=20)
                self.assertNotEqual(failure.returncode, 0)
                self.assertIn("failed to connect", failure.stderr.lower())
                return failure
            with patch.object(runner, "load", return_value={}), \
                 patch.object(runner, "preflight", return_value=(packet, None, None, {"requirement":"first-party test"})), \
                 patch.object(runner, "read_owner_authorization", return_value=(approval, "synthetic-test")), \
                 patch.object(runner, "verify_model"), \
                 patch.object(runner.subprocess, "run", side_effect=intercept), \
                 contextlib.redirect_stdout(io.StringIO()):
                code = runner.main(["--exe", str(exe), "--reviews", str(reviews),
                                    "--output", str(output), "--owner-authorization", str(auth)])
            self.assertEqual(code, 1)
            self.assertEqual(len(count), 1)
            self.assertTrue(marker.exists())
            report = json.loads((output/(runner.NAME+".json")).read_text(encoding="utf-8"))
            self.assertEqual(report["status"], "failed")
            self.assertEqual(report["runtime_failure"]["classification"], "runtime_unavailable")
            self.assertTrue(report["runtime_failure"]["daemon_loss_reported"])
            self.assertTrue(report["runtime_failure"]["runtime_available_after_failure"])
            self.assertFalse(report["runtime_failure"]["automatic_retry"])
            self.assertFalse((output/"publication").exists())
            self.assertTrue((output/"constructor.stderr.log").is_file())
            print("REAL_DOCKER_CLIENT_FAILURE_RETAINED; SINGLE_SYNTHETIC_INVOCATION; NO_PUBLICATION")
        runner.verify_runtime(IMAGES)

if __name__ == "__main__":
    unittest.main(verbosity=2)
