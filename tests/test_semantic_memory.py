"""Unit tests for Windows memory admission policy; no model is loaded."""
import importlib.util
import unittest
import contextlib
import io
import json
import tempfile
import time
from unittest.mock import patch
from pathlib import Path

source = Path(__file__).resolve().parents[1] / "crates/integration/src/semantic_memory.py"
spec = importlib.util.spec_from_file_location("semantic_memory", source)
memory = importlib.util.module_from_spec(spec)
spec.loader.exec_module(memory)

class MemoryAdmissionTests(unittest.TestCase):
    def test_low_memory_refuses_before_loading(self):
        with self.assertRaisesRegex(RuntimeError, "COMPOSER_MEMORY_PRESSURE"):
            memory.require_nightjar_headroom(lambda: 400 * 1024 * 1024)

    def test_boundary(self):
        memory.require_nightjar_headroom(lambda: memory.NIGHTJAR_MIN_FREE_BYTES)
        with self.assertRaises(RuntimeError):
            memory.require_nightjar_headroom(lambda: memory.NIGHTJAR_MIN_FREE_BYTES - 1)

    def test_unsupported_platform(self):
        memory.require_nightjar_headroom(lambda: None)

    def test_probe_failure_propagates(self):
        def broken():
            raise OSError("memory probe failed")
        with self.assertRaises(OSError):
            memory.require_nightjar_headroom(broken)

class SessionTransportTests(unittest.TestCase):
    def test_one_shot_shape(self):
        self.assertEqual(memory.semantic_requests(json.dumps(["query", ["candidate"]])),
                         (False, [["query", ["candidate"]]]))

    def test_session_transport_and_limits(self):
        with tempfile.TemporaryDirectory() as temp:
            path = Path(temp) / "requests.json"
            requests = [["first", ["a", "b"]], ["second", ["c"]]]
            path.write_text(json.dumps(requests), encoding="utf-8")
            self.assertEqual(memory.semantic_requests("@session:" + str(path)), (True, requests))
            for invalid in ([], [["q", []]], [["q", ["x"] * 9]], [["q", [123]]],
                            [["x" * 513, ["a"]]], [["q", ["a" * 2049]]],
                            [["q", ["a"]]] * 513):
                path.write_text(json.dumps(invalid), encoding="utf-8")
                with self.assertRaises(ValueError):
                    memory.semantic_requests("@session:" + str(path))

    def test_reuses_inference_callback_and_checks_memory_for_each_request(self):
        requests = [["first", ["a", "b"]], ["second", ["c"]]]
        calls = []
        def infer(query, docs):
            calls.append(query)
            return [len(docs)]
        output = io.StringIO()
        with patch.object(memory, "require_nightjar_headroom") as guard:
            with contextlib.redirect_stdout(output):
                memory.emit_semantic_results(True, requests, infer, time.monotonic())
        self.assertEqual(calls, ["first", "second"])
        self.assertEqual(guard.call_count, 2)
        result = json.loads(output.getvalue())
        self.assertEqual(result["batches"], [[2], [1]])
        self.assertEqual(result["model_loads"], 1)

    def test_memory_pressure_mid_session_refuses_partial_result(self):
        output = io.StringIO()
        with patch.object(memory, "require_nightjar_headroom",
                          side_effect=[None, RuntimeError("COMPOSER_MEMORY_PRESSURE")]):
            with contextlib.redirect_stdout(output), self.assertRaisesRegex(RuntimeError, "COMPOSER_MEMORY_PRESSURE"):
                memory.emit_semantic_results(True, [["first", ["a"]], ["second", ["b"]]],
                                             lambda q, docs: [0], time.monotonic())
        self.assertEqual(output.getvalue(), "")

if __name__ == "__main__":
    unittest.main()
