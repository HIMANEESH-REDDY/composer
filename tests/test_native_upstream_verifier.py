"""Verifier controls only: fake runner tests the oracle and input gates, not Rust execution."""
import json,tempfile,unittest
from pathlib import Path
ROOT=Path(__file__).resolve().parents[1]
def load():
    scope={}
    for name in ("compile_reviewed_transport.py","run_reviewed_rust_batch.py"):
        exec(compile((ROOT/"scripts"/name).read_text(encoding="utf-8-sig"),name,"exec"),scope)
    code=(ROOT/"crates/orchestration/src/verify_reviewed_construction.py").read_text(encoding="utf-8-sig")
    exec(compile(code.rsplit("\nmain_reviewed()",1)[0],"verify_reviewed_construction.py","exec"),scope)
    return scope
class Control(unittest.TestCase):
    def check(self,wrong=False,invalid=False):
        with tempfile.TemporaryDirectory() as tmp:
            root=Path(tmp);(root/"src").mkdir()
            steps=[{"alias":n,"verification":{"target_alias":n,"offline_tests_passed":True,"reviewed_archive_verified":True,"strict_registry_closure":{},"target_signature":s}} for n,s in [("count","count(&str)->usize"),("valid","valid(char)->bool")]]
            (root/"composer-contract-batch-evidence.json").write_text(json.dumps({"completed":True,"integrations_verified":2,"steps":steps}),encoding="utf-8")
            inv=root/"inventory.json";inv.write_text("{}",encoding="utf-8")
            req={"package":"demo","outputs":{"count":{"field":"n"},"valid":{"field":"ok"}},"inventory":str(inv),"cache":str(root),"image":"unused","acceptance":{"records":[{"count":["abc"],"valid":["A"]}],"expected_records":[{"n":4 if wrong else 3,"ok":True}]}}
            if invalid:req["acceptance"]["records"][0]["count"]=["a","b"]
            scope=load();calls=[]
            def fake(bundle,cache,inventory,encoded,image):
                calls.append(encoded);return [{"n":3,"ok":True}]
            scope["run_reviewed_rust"]=fake
            if wrong or invalid:
                error=scope["IndependentRecordMismatch"] if wrong and not invalid else ValueError
                with self.assertRaises(error) as caught:scope["verify_native_reviewed"](root,req)
                if invalid:self.assertNotIsInstance(caught.exception,scope["IndependentRecordMismatch"])
                self.assertEqual(len(calls),0 if invalid else 1)
            else:
                self.assertTrue(scope["verify_native_reviewed"](root,req)["independent_records_verified"])
                self.assertEqual(calls,[["abc\nA\n"]])
    def test_positive_control(self):self.check()
    def test_wrong_oracle(self):self.check(wrong=True)
    def test_invalid_arguments(self):self.check(invalid=True)
if __name__=="__main__":unittest.main()
