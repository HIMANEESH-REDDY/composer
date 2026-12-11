"""Fixed calibration-free controlled requirement acceptance.
This is CLI reference verification, not deployment of generated application code.
"""
import json
import tempfile
from pathlib import Path
from test_pinned_public_multifile import cli

CASES=[
    ("quota", """State balance as integer.
State used as integer.
Component grant.
Accept amount as integer.
Result as integer.
Update balance to add(balance,amount).
Return add(balance,amount).
End.
Component consume.
Accept amount as integer.
Result as integer.
Update balance to if(and(ge(balance,amount),gt(amount,0)),sub(balance,amount),balance).
Update used to if(and(ge(balance,amount),gt(amount,0)),add(used,amount),used).
Return if(and(ge(balance,amount),gt(amount,0)),sub(balance,amount),balance).
End.""",
    {"traces":[{"initial_state":{"balance":0,"used":0},"transitions":[
        {"component":"grant","operation":{"amount":10},"expected_state":{"balance":10,"used":0},"expected_result":10},
        {"component":"consume","operation":{"amount":4},"expected_state":{"balance":6,"used":4},"expected_result":6},
        {"component":"consume","operation":{"amount":7},"expected_state":{"balance":6,"used":4},"expected_result":6},
        {"component":"grant","operation":{"amount":3},"expected_state":{"balance":9,"used":4},"expected_result":9},
        {"component":"consume","operation":{"amount":-2},"expected_state":{"balance":9,"used":4},"expected_result":9}
    ]}]}),
    ("ranking", """State scores as integer list.
Component record.
Accept score as integer.
Result as integer list.
Update scores to reverse(sort(push(scores,score))).
Return reverse(sort(push(scores,score))).
End.
Component reset_scores.
Result as integer list.
Update scores to [].
Return [].
End.""",
    {"traces":[{"initial_state":{"scores":[4,1]},"transitions":[
        {"component":"record","operation":{"score":3},"expected_state":{"scores":[4,3,1]},"expected_result":[4,3,1]},
        {"component":"reset_scores","operation":{},"expected_state":{"scores":[]},"expected_result":[]},
        {"component":"record","operation":{"score":-2},"expected_state":{"scores":[-2]},"expected_result":[-2]},
        {"component":"record","operation":{"score":-2},"expected_state":{"scores":[-2,-2]},"expected_result":[-2,-2]}
    ]}]}),
]
def main():
    passed=0
    for name,requirement,evidence in CASES:
        with tempfile.TemporaryDirectory(prefix="composer-controlled-") as d:
            root=Path(d);req=root/"requirement.txt";ev=root/"evidence.json";out=root/"report.json"
            req.write_text(requirement,encoding="utf-8");ev.write_text(json.dumps(evidence),encoding="utf-8")
            before=(req.read_bytes(),ev.read_bytes())
            proc=cli("compile-application-requirement","--requirement",str(req),"--evidence",str(ev),"--output",str(out),require_success=False,timeout=90)
            assert proc.returncode==0,proc.stderr
            report=json.loads(out.read_text(encoding="utf-8"))
            assert report["evidence_matches"] and not report["execution_authorized"] and not report["independently_verified"]
            assert before==(req.read_bytes(),ev.read_bytes())
            evidence["traces"][0]["transitions"][0]["expected_result"]=None
            ev.write_text(json.dumps(evidence),encoding="utf-8")
            rejected=root/"rejected.json"
            bad=cli("compile-application-requirement","--requirement",str(req),"--evidence",str(ev),"--output",str(rejected),require_success=False,timeout=90)
            assert bad.returncode!=0 and not rejected.exists()
            print("CONTROLLED_REQUIREMENT_CASE "+json.dumps({"name":name,"passed":True,"transitions":report["contract"]["transitions_derived"],"negative_control":True}),flush=True)
            passed+=1
    print("CONTROLLED_REQUIREMENT_SUMMARY "+json.dumps({"passed":passed,"total":len(CASES)}),flush=True)
if __name__=="__main__":main()
