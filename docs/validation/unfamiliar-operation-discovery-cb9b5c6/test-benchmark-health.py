from pathlib import Path
import io,json,runpy,subprocess,sys,tempfile,unittest
from unittest.mock import patch
RUNNER=Path(__file__).with_name("run-benchmark.py")
DIGEST="68ceab7e468a31c988b44d5a4984a0e21f58c4f7158c6ce29c1804babac38df7"
def tags(digest=DIGEST):
    return io.BytesIO(json.dumps({"models":[{"name":"gemma3:4b","digest":digest}]}).encode())
class HealthGateTests(unittest.TestCase):
    def invoke(self, directory):
        exe=directory/"dummy.exe"
        exe.write_bytes(b"first-party dummy, never executed")
        output=directory/"out"
        with patch.object(sys,"argv",[str(RUNNER),"--exe",str(exe),"--output",str(output),"--method","context"]):
            runpy.run_path(str(RUNNER),run_name="__main__")
        return output
    def test_wrong_digest_never_executes(self):
        with tempfile.TemporaryDirectory() as d, patch("urllib.request.urlopen",side_effect=lambda *a,**kw:tags("incorrect")), patch("subprocess.run") as execute:
            with self.assertRaises(SystemExit) as exc:self.invoke(Path(d))
            self.assertEqual(exc.exception.code,2)
            execute.assert_not_called()
            self.assertFalse((Path(d)/"out").exists())
    def test_outage_marks_remaining_unexecuted(self):
        with tempfile.TemporaryDirectory() as d, patch("urllib.request.urlopen",side_effect=lambda *a,**kw:tags()), patch("subprocess.run") as execute:
            event={"id":"py-yaml","language":"python","expected":"pyyaml","selected":False,"metadata_confirmed":False,"passed":False,"native_advisory_only":False,"error":"local provider transient transport failure"}
            execute.return_value=subprocess.CompletedProcess([],101,("BENCH_RESULT "+json.dumps(event)+"\n").encode(),b"")
            out=self.invoke(Path(d))
            execute.assert_called_once()
            result=json.loads((out/"summary.json").read_bytes())
            self.assertEqual(result["completed"],1)
            self.assertEqual(result["verified"],0)
            self.assertEqual(result["cases"][0]["status"],"provider_failure")
            self.assertEqual([c["status"] for c in result["cases"][1:]],["unexecuted_provider"]*19)
if __name__=="__main__":unittest.main()
