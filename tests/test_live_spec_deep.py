"""Fresh three-operation requirements, with separate calibration and holdout."""
import json, os, tempfile
from pathlib import Path
from test_pinned_public_multifile import cli

def probes(rows):
    return [{"inputs":[json.dumps(v,separators=(",",":")),str(n)],"expected":json.dumps(sorted(v+[n],reverse=True),separators=(",",":"))} for v,n in rows]
def text_probes(values):
    return [{"inputs":[v],"expected":str(len(v[::-1].lower()))} for v in values]
# Three operations are behaviorally necessary for the first requirement.
CASES=[
    ("descending_insert","Append the second integer to the first list, sort ascending, then reverse to descending order, keeping duplicates.","ported(Vec<i64>,i64)->Vec<i64>",
    probes([([2,4,1],3),([8,1],8),([-4,-2],-3)]),probes([([],2),([3,1,3],2),([0,-1],3),([7,-5,2],-5)])),
]
def main():
    results=[]
    with tempfile.TemporaryDirectory(prefix="composer-deep-spec-") as tmp:
        root=Path(tmp)
        for label,requirement,signature,selection,acceptance in CASES:
            s=root/"selection.json";a=root/"acceptance.json";o=root/"report.json"
            for p,c in [(s,selection),(a,acceptance)]:
                p.write_text(json.dumps({"requirement":requirement,"signature":signature,"cases":c}),encoding="utf-8")
            before=(s.read_bytes(),a.read_bytes())
            r=cli("extract-reference-spec","--composed-catalog","--deep-catalog","--selection-evidence",str(s),"--evidence",str(a),"--provider","ollama","--model",os.environ.get("COMPOSER_SPEC_MODEL","lfm3:1.7b"),"--output",str(o),require_success=False,timeout=150)
            result={"label":label,"exit":r.returncode,"passed":False}
            if o.exists():
                report=json.loads(o.read_text(encoding="utf-8"))
                result.update(expression=report["expression"],before=report["candidates_before_selection"],after=report["candidates_after_selection"],cases=report["cases_checked"])
                result["passed"]=r.returncode==0 and report["extraction_mode"]=="deep_calibrated_catalog" and report["evidence_matches"] and not report["execution_authorized"] and report["cases_checked"]==len(acceptance) and before==(s.read_bytes(),a.read_bytes())
            else: result["error"]=r.stderr[-1500:]
            print("DEEP_SPEC_CASE "+json.dumps(result),flush=True)
            results.append(result)
    assert all(r["passed"] for r in results)
if __name__=="__main__":main()
