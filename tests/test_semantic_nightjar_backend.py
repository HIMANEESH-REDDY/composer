"""Fast fail-closed checks of the production opt-in backend, no model load."""
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

ROOT=Path(__file__).resolve().parents[1]
SCRIPT=ROOT/"crates/integration/src/semantic_nightjar.py"
MEMORY=SCRIPT.with_name("semantic_memory.py")
# Mirror the exact embedded source passed to Python by the Rust ranker.
SOURCE=MEMORY.read_text(encoding="utf-8")+"\nrequire_nightjar_headroom = lambda: None\n"+SCRIPT.read_text(encoding="utf-8")

class NightJarBackend(unittest.TestCase):
    def invoke(self,model,reranker=""):
        return subprocess.run([sys.executable,"-I","-c",SOURCE,str(model),reranker,"docs",
            json.dumps(["query",["candidate"]])],capture_output=True,text=True,timeout=15)
    def test_rejects_unknown_path(self):
        with tempfile.TemporaryDirectory() as t:
            p=Path(t)/"different.onnx"
            p.write_bytes(b"invalid")
            r=self.invoke(p)
            self.assertNotEqual(r.returncode,0)
            self.assertIn("expected explicit pinned",r.stderr)
    def test_rejects_tampered_model(self):
        with tempfile.TemporaryDirectory() as t:
            p=Path(t)/"onnx"/"model_quantized.onnx"
            p.parent.mkdir()
            p.write_bytes(b"not the reviewed model")
            r=self.invoke(p)
            self.assertNotEqual(r.returncode,0)
            self.assertIn("invalid pinned NightJar artifact",r.stderr)
    def test_rejects_mixed_backend(self):
        with tempfile.TemporaryDirectory() as t:
            p=Path(t)/"onnx"/"model_quantized.onnx"
            r=self.invoke(p,"unreviewed-reranker")
            self.assertNotEqual(r.returncode,0)
            self.assertIn("expected explicit pinned",r.stderr)

if __name__=="__main__":
    unittest.main()