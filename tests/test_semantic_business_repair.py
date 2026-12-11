"""Deterministic semantic-repair control; no real model success is claimed."""
import json, sys, tempfile, unittest
from pathlib import Path
from unittest.mock import patch
from types import SimpleNamespace
sys.path.insert(0,str(Path(__file__).resolve().parents[1]/"scripts"))
from construct_inferred_relational import construct

class Repair(unittest.TestCase):
    def test_retry_uses_previous_model_not_oracle(self):
        with tempfile.TemporaryDirectory() as tmp:
            root=Path(tmp)
            infer=root/"infer";infer.touch()
            requirement=root/"requirement";requirement.write_text("quantity must not be negative")
            oracle=root/"oracle";oracle.write_text("SECRET INDEPENDENT EXPECTATIONS")
            calls=[]
            def complete(command,**kwargs):
                calls.append(command)
                assert str(oracle) not in command
                if len(calls)==2:
                    assert json.loads(Path(command[-1]).read_text())=={"candidate":1}
                return SimpleNamespace(returncode=0,stdout=json.dumps({"model":{"candidate":len(calls)},"draft":{"independently_verified":False,"execution_authorized":False}}))
            with patch("construct_inferred_relational.subprocess.run",side_effect=complete),patch("construct_inferred_relational.publish",side_effect=[ValueError("independent HTTP case 2 failed"),{"verified":True}]):
                result=construct(infer,"compiler","model",requirement,oracle,root/"out")
            self.assertEqual(result["inference_attempts"],2)
            self.assertEqual(result["model"],{"candidate":2})
    def test_does_not_retry_infrastructure_failure(self):
        with tempfile.TemporaryDirectory() as tmp:
            root=Path(tmp)
            infer=root/"infer";infer.touch()
            requirement=root/"requirement";requirement.write_text("test")
            oracle=root/"oracle";oracle.write_text("test")
            result=SimpleNamespace(returncode=0,stdout=json.dumps({"model":{},"draft":{"independently_verified":False,"execution_authorized":False}}))
            with patch("construct_inferred_relational.subprocess.run",return_value=result) as complete,patch("construct_inferred_relational.publish",side_effect=ValueError("invalid oracle")):
                with self.assertRaisesRegex(ValueError,"invalid oracle"):
                    construct(infer,"compiler","model",requirement,oracle,root/"out")
                self.assertEqual(complete.call_count,1)
if __name__=="__main__": unittest.main()
