"""Fresh requirements: frozen before the model sees any of these prompts."""
import json
import os
import tempfile
from pathlib import Path
from test_pinned_public_multifile import cli

def case(inputs, expected):
    return {"inputs":inputs,"expected":expected}
CASES = [
    ("ascii_case", {"requirement":"Lowercase only ASCII uppercase letters, preserving other characters and whitespace.",
        "signature":"ported(&str)->String","cases":[case([s], "".join(chr(ord(c)+32) if "A"<=c<="Z" else c for c in s)) for s in ["","AbC Z","ÉCOLE","ßA\n","123"]]}),
    ("text_contains", {"requirement":"Return whether the first text contains the second as a contiguous, case-sensitive substring.",
        "signature":"ported(&str,&str)->bool","cases":[case([a,b],str(b in a).lower()) for a,b in [("cat","at"),("at","cat"),("CAT","cat"),("",""),("abc","ac"),("éx","é")]]}),
    ("list_sum", {"requirement":"Compute the sum of every signed integer in the list, returning zero for an empty list.",
        "signature":"ported(Vec<i64>)->i64","cases":[case([json.dumps(v)],str(sum(v))) for v in [[],[2,-2],[7,7],[-10,-2,1],[0]]]}),
    ("membership", {"requirement":"Return true exactly when the signed integer argument occurs in the input list.",
        "signature":"ported(Vec<i64>,i64)->bool","cases":[case([json.dumps(v),str(n)],str(n in v).lower()) for v,n in [([],0),([1,2],2),([1,2],3),([-4,-4],-4),([0],0)]]}),
    ("counter", {"requirement":"Update the signed counter by subtracting the second argument from the current counter. Return the new counter; negative values are permitted.",
        "signature":"step(i64,i64)->i64","traces":[
        {"initial":"12","steps":[{"inputs":["3"],"expected_state":"9"},{"inputs":["11"],"expected_state":"-2"},{"inputs":["-5"],"expected_state":"3"}]},
        {"initial":"-4","steps":[{"inputs":["2"],"expected_state":"-6"},{"inputs":["-6"],"expected_state":"0"}]}]}),
    ("history", {"requirement":"Update a text history by appending the second text exactly to the existing first text, without separators.",
        "signature":"step(String,String)->String","traces":[
        {"initial":"","steps":[{"inputs":["ab"],"expected_state":"ab"},{"inputs":["C"],"expected_state":"abC"}]},
        {"initial":"x","steps":[{"inputs":[" "],"expected_state":"x "},{"inputs":["x"],"expected_state":"x x"}]}]}),
]
def main():
    model=os.environ.get("COMPOSER_SPEC_MODEL","lfm3:1.7b")
    results=[]
    with tempfile.TemporaryDirectory(prefix="composer-spec-fresh-") as directory:
        root=Path(directory)
        for label,evidence in CASES:
            src=root/f"{label}.json";out=root/f"{label}-report.json"
            src.write_text(json.dumps(evidence),encoding="utf-8")
            before=src.read_bytes()
            proc=cli("extract-reference-spec","--typed-catalog","--evidence",str(src),"--provider","ollama","--model",model,"--output",str(out),require_success=False,timeout=150)
            row={"domain":label,"exit":proc.returncode,"passed":False}
            if out.exists():
                report=json.loads(out.read_text(encoding="utf-8"))
                row.update(expression=report["expression"],uncertainties=report["uncertainties"],cases=report["cases_checked"],steps=report["transition_steps_checked"])
                row["passed"]=proc.returncode==0 and report["evidence_matches"] and not report["execution_authorized"] and not report["specification_independently_verified"] and src.read_bytes()==before
            else:
                row["error"]=proc.stderr[-1000:]
            print("FRESH_SPEC_CASE "+json.dumps(row),flush=True)
            results.append(row)
        print("FRESH_SPEC_SUMMARY "+json.dumps({"passed":sum(r["passed"] for r in results),"total":len(results),"model":model}),flush=True)
    assert all(r["passed"] for r in results),"fresh specification extraction gate failed"

if __name__=="__main__":
    main()
