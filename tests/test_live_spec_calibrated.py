"""Separate calibration observations and acceptance observations.

The first four requirements replay the fixed earlier composite benchmark.
The two additional requirements are new and frozen before any model call.
The calibration file is not the acceptance oracle; overlapping canonical
observations are rejected by Composer itself.
"""
import json
import os
import tempfile
from pathlib import Path
from test_pinned_public_multifile import cli
from test_live_spec_composed import CASES, case, encode, trace

def lower(s):
    return "".join(chr(ord(c)+32) if "A"<=c<="Z" else c for c in s)
def calibration(e, observations):
    return {**{k:e[k] for k in ("requirement","signature")},**observations}
SAMPLES = {
    "descending":{"cases":[case([encode(v)],encode(sorted(v,reverse=True))) for v in [[2,1,4],[-7,5],[4,4,8]]]},
    "normalized_reverse":{"cases":[case([v],lower(v[::-1])) for v in ["aXY","\u00dfB","HELLO!"]]},
    "sorted_queue":{"traces":[trace([6],[(4,),(-8,),(4,)],lambda s,n:sorted(s+[n])),trace([1,5],[(2,),(-2,),(6,)],lambda s,n:sorted(s+[n]))]},
    "guarded_queue":{"traces":[trace([5],[(3,False),(2,True),(2,True)],lambda s,n,b:s+[n] if b else s),trace([-3],[(1,True),(6,False),(0,True)],lambda s,n,b:s+[n] if b else s)]},
}
FRESH = [
    ("concat_length", {
        "requirement":"Return the Unicode scalar count of the concatenation of the first and second string.",
        "signature":"ported(&str,&str)->usize",
        "cases":[case([a,b],str(len(a+b))) for a,b in [("x",""),("","z"),("ab","cde"),("\u00e9","\U0001f642"),("e\u0301","x")]]
    }, {"cases":[case([a,b],str(len(a+b))) for a,b in [("xy","mn"),("abc",""),("","abc"),("","")]]}),
    ("normalized_history", {
        "requirement":"Append the second text to the first state string after converting only the second text's ASCII uppercase letters to lowercase. Preserve existing state exactly.",
        "signature":"step(String,String)->String",
        "traces":[
            {"initial":"UP","steps":[{"inputs":["AB"],"expected_state":"UPab"},{"inputs":["\u00c9Z"],"expected_state":"UPab\u00c9z"}]},
            {"initial":"X","steps":[{"inputs":["Q"],"expected_state":"Xq"},{"inputs":[" q"],"expected_state":"Xq q"}]}
        ]
    }, {"traces":[
        {"initial":"OLD","steps":[{"inputs":["NEW"],"expected_state":"OLDnew"},{"inputs":["X"],"expected_state":"OLDnewx"}]},
        {"initial":"Keep","steps":[{"inputs":["A"],"expected_state":"Keepa"},{"inputs":["B C"],"expected_state":"Keepab c"}]}
    ]})
]
def main():
    model=os.environ.get("COMPOSER_SPEC_MODEL","lfm3:1.7b")
    results=[]
    suites=[(label,e,SAMPLES[label],"replay") for label,e in CASES]+[(label,e,s,"fresh") for label,e,s in FRESH]
    with tempfile.TemporaryDirectory(prefix="composer-spec-calibrated-") as directory:
        root=Path(directory)
        for label,e,sample,group in suites:
            src=root/f"{label}-acceptance.json";sel=root/f"{label}-selection.json";out=root/f"{label}-report.json"
            src.write_text(json.dumps(e),encoding="utf-8")
            sel.write_text(json.dumps(calibration(e,sample)),encoding="utf-8")
            before=(src.read_bytes(),sel.read_bytes())
            proc=cli("extract-reference-spec","--composed-catalog","--selection-evidence",str(sel),"--evidence",str(src),"--provider","ollama","--model",model,"--output",str(out),require_success=False,timeout=150)
            row={"domain":label,"group":group,"exit":proc.returncode,"passed":False}
            if out.exists():
                r=json.loads(out.read_text(encoding="utf-8"))
                row.update(expression=r["expression"],cases=r["cases_checked"],steps=r["transition_steps_checked"],before=r["candidates_before_selection"],after=r["candidates_after_selection"])
                row["passed"]=proc.returncode==0 and r["evidence_matches"] and r["extraction_mode"]=="calibrated_catalog" and not r["execution_authorized"] and not r["specification_independently_verified"] and before==(src.read_bytes(),sel.read_bytes()) and 1<=r["candidates_after_selection"]<=r["candidates_before_selection"]
            else: row["error"]=proc.stderr[-1000:]
            print("CALIBRATED_SPEC_CASE "+json.dumps(row),flush=True)
            results.append(row)
        print("CALIBRATED_SPEC_SUMMARY "+json.dumps({"passed":sum(r["passed"] for r in results),"total":len(results),"fresh_passed":sum(r["passed"] for r in results if r["group"]=="fresh"),"fresh_total":2,"model":model}),flush=True)
    assert all(r["passed"] for r in results),"calibrated specification acceptance failed"
if __name__=="__main__":
    main()
