import contextlib
import io
import json
from pathlib import Path
import subprocess
import tempfile
import unittest
from unittest.mock import patch
import run_identifier_utf8_runtime_checked_acceptance as runner

IMAGE = "sha256:" + "a" * 64

def result(text="", code=0):
    return subprocess.CompletedProcess([], code, text, "")

class RuntimeGuardTests(unittest.TestCase):
    def test_healthy_engine_and_pinned_image(self):
        with patch.object(runner.subprocess, "run", side_effect=[
            result("linux\n"), result(IMAGE + " linux\n"), result("linux\n")
        ]) as run:
            runner.verify_runtime([IMAGE])
            self.assertEqual(run.call_count, 3)
            self.assertTrue(all(c.kwargs["timeout"] == 20 for c in run.call_args_list))

    def test_daemon_unavailable(self):
        with patch.object(runner.subprocess, "run", return_value=result(code=1)):
            with self.assertRaisesRegex(ValueError, "preflight failed"):
                runner.verify_runtime([IMAGE])

    def test_missing_image(self):
        with patch.object(runner.subprocess, "run", side_effect=[result("linux"), result(code=1)]):
            with self.assertRaises(ValueError):
                runner.verify_runtime([IMAGE])

    def test_mismatched_image(self):
        with patch.object(runner.subprocess, "run", side_effect=[result("linux"), result("wrong linux")]):
            with self.assertRaisesRegex(ValueError, "image mismatch"):
                runner.verify_runtime([IMAGE])

    def test_daemon_disappears(self):
        with patch.object(runner.subprocess, "run", side_effect=[
            result("linux"), result(IMAGE + " linux"), result(code=1)
        ]):
            with self.assertRaises(ValueError):
                runner.verify_runtime([IMAGE])

    def test_timeout(self):
        with patch.object(runner.subprocess, "run", side_effect=subprocess.TimeoutExpired("docker", 20)):
            with self.assertRaisesRegex(ValueError, "unavailable"):
                runner.verify_runtime([IMAGE])

    def test_midrun_daemon_loss_even_if_recovered(self):
        with patch.object(runner, "verify_runtime") as verify:
            evidence = runner.runtime_failure_evidence([IMAGE],
                "failed to connect to the Docker API at dockerDesktopLinuxEngine")
            self.assertEqual(evidence["classification"], "runtime_unavailable")
            self.assertTrue(evidence["daemon_loss_reported"])
            self.assertTrue(evidence["runtime_available_after_failure"])
            self.assertFalse(evidence["automatic_retry"])
            verify.assert_called_once_with([IMAGE])

    def test_midrun_daemon_still_unavailable(self):
        with patch.object(runner, "verify_runtime", side_effect=ValueError("Docker unavailable")):
            evidence = runner.runtime_failure_evidence([IMAGE], "native failure")
            self.assertEqual(evidence["classification"], "runtime_unavailable")
            self.assertFalse(evidence["runtime_available_after_failure"])
            self.assertFalse(evidence["automatic_retry"])

    def test_other_constructor_failure_not_mislabeled(self):
        with patch.object(runner, "verify_runtime"):
            evidence = runner.runtime_failure_evidence([IMAGE], "contract mismatch")
            self.assertEqual(evidence["classification"], "constructor_failure_unclassified")
            self.assertFalse(evidence["daemon_loss_reported"])
            self.assertFalse(evidence["automatic_retry"])

    def test_no_consumption_or_execution_when_runtime_fails(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            review = root / "reviews.json"
            review.write_text(json.dumps({runner.NAME: {}}), encoding="utf-8")
            output = root / "output"
            auth = root / "owner.json"
            auth.write_text("{}", encoding="utf-8")
            packet = {"cache_sha256": {}, "runtime_images": [IMAGE]}
            expected = dict(packet, reviews_sha256=runner.sha(review.read_bytes()),
                            output=str(output.resolve()), requested_construction_attempts=1)
            digest = runner.sha(runner.canonical(expected).encode())
            approval = {"evidence": digest, "cache_sha256": {runner.NAME: {}}}
            with patch.object(runner, "load", return_value={}), \
                 patch.object(runner, "preflight", return_value=(packet, None, None, None)), \
                 patch.object(runner, "read_owner_authorization", return_value=(approval, "test")), \
                 patch.object(runner, "verify_model"), \
                 patch.object(runner, "verify_runtime", side_effect=ValueError("Docker unavailable")), \
                 patch.object(runner.subprocess, "run") as execute, \
                 contextlib.redirect_stderr(io.StringIO()):
                code = runner.main(["--exe", str(root/"exe"), "--reviews", str(review),
                                    "--output", str(output), "--owner-authorization", str(auth)])
            self.assertEqual(code, 1)
            self.assertFalse(output.exists())
            self.assertFalse(auth.with_name(auth.name + ".consumed").exists())
            execute.assert_not_called()

if __name__ == "__main__":
    unittest.main(verbosity=2)
