"""Check the real benchmark request, without executing any candidate."""
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

import run_cross_registry_remaining as runner


class EdgeContractTests(unittest.TestCase):
    def test_parity_request_has_independent_zero_and_signed_integer_cases(self):
        captured = []
        def capture(argv, **kwargs):
            captured.append(json.loads(Path(argv[-1]).read_text(encoding="utf-8")))
            # Never simulate discovery or construction success.
            return subprocess.CompletedProcess(argv, 1, "", "request capture only")
        with tempfile.TemporaryDirectory() as tmp:
            argv = ["runner", str(Path(tmp) / "unused.exe"), tmp,
                    "--case", "roman-parity"]
            with patch.object(sys, "argv", argv), patch.object(runner.subprocess, "run", side_effect=capture):
                self.assertEqual(runner.main(), 1)
        self.assertEqual(len(captured), 1)
        request = captured[0]
        contracts = request["slots"][1]["contract_cases"]
        for number, even in [(0, True), (-2, True), (-3, False)]:
            self.assertIn({"input":{"number":number},"expected_output":{"even":even}}, contracts)
        self.assertEqual(len(request["graph_cases"]), 5)
        self.assertEqual(request["approved_sources"], [])


if __name__ == "__main__":
    unittest.main()
