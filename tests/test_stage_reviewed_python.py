"""Tests for reviewed Python staging; synthetic fixtures, no external code executed."""
import hashlib
import importlib.util
import json
import os
from pathlib import Path
import tempfile
import unittest

spec = importlib.util.spec_from_file_location("stage_reviewed_python", Path(__file__).resolve().parents[1] / "scripts" / "stage_reviewed_python.py")
mod = importlib.util.module_from_spec(spec)
spec.loader.exec_module(mod)

class StageTests(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.root = Path(self.tmp.name)
        self.source = self.root / "sources"
        self.source.mkdir()
        self.output = self.root / "new-project"
        self.data = b'raise RuntimeError("candidate must not execute")\n'
        (self.source / "module.py").write_bytes(self.data)
        self.entry = {"source":"module.py", "destination":"app/module.py", "sha256":hashlib.sha256(self.data).hexdigest(),"origin":"synthetic fixture","license":"test fixture"}
    def run_stage(self, entries):
        return mod.stage({"schema_version":1,"files":entries}, self.source, self.output)
    @unittest.skipUnless(os.name == 'nt', 'Windows-only atomic publication')
    def test_stage_without_execution(self):
        self.run_stage([self.entry])
        self.assertEqual((self.output / "app/module.py").read_bytes(), self.data)
        self.assertEqual(json.loads((self.output/"composer-python-evidence.json").read_text())["status"],"staged_not_verified")
    def test_digest_rejected(self):
        with self.assertRaises(ValueError):
            self.run_stage([dict(self.entry,sha256="0"*64)])
        self.assertFalse(self.output.exists())
    def test_path_escape_rejected(self):
        with self.assertRaises(ValueError):
            self.run_stage([dict(self.entry,destination="../escape.py")])
        self.assertFalse(self.output.exists())
    def test_duplicate_rejected(self):
        with self.assertRaises(ValueError):
            self.run_stage([self.entry,dict(self.entry,destination="APP/MODULE.py")])
        self.assertFalse(self.output.exists())
    def test_existing_destination_preserved(self):
        self.output.mkdir()
        keep = self.output/"keep.txt"
        keep.write_text("preserve")
        with self.assertRaises(FileExistsError):
            self.run_stage([self.entry])
        self.assertEqual(keep.read_text(),"preserve")
    def test_syntax_error_rejected(self):
        data = b"def broken(\n"
        (self.source/"module.py").write_bytes(data)
        with self.assertRaises(SyntaxError):
            self.run_stage([dict(self.entry,sha256=hashlib.sha256(data).hexdigest())])
        self.assertFalse(self.output.exists())
    def test_review_assertion_required(self):
        with self.assertRaises(ValueError):
            self.run_stage([dict(self.entry,license="")])
        self.assertFalse(self.output.exists())

if __name__ == "__main__":
    unittest.main()
