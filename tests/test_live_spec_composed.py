"""Freeze multi-operation requirements before evaluating a local model."""
import json
import os
import tempfile
from pathlib import Path
from test_pinned_public_multifile import cli

def case(inputs, expected):
    return {"inputs":inputs,"expected":expected}

def encode(v):
    return json.dumps(v,separators=(",",":"))

def trace(initial,events,update):
    state=initial
    steps=[]
    for value in events:
        state=update(state,*value)
        steps.append({"inputs":[encode(v) for v in value],"expected_state":encode(state)})
    return {"initial":encode(initial),"steps":steps}

CASES=[
    ("descending",{
        "requirement":"Sort the input list of signed integers into descending order, retaining duplicates.",
        "signature":"ported(Vec<i64>)->Vec<i64>",
        "cases":[case([encode(v)],encode(sorted(v,reverse=True))) for v in [[],[1,3,2],[-2,0,-4],[7,2,7],[9]]]}),
    ("normalized_reverse",{
        "requirement":"Reverse the Unicode scalar values of the input text and convert ASCII uppercase letters to lowercase. Leave all other characters unchanged.",
        "signature":"ported(&str)->String",
        "cases":[case([v],"".join(chr(ord(c)+32) if "A"<=c<="Z" else c for c in reversed(v))) for v in ["","AbC","\u00c9A\U0001f642","A b","123"]]}),
    ("sorted_queue",{
        "requirement":"Append the new signed integer to the current list, then sort the updated list in ascending order, retaining duplicates.",
        "signature":"step(Vec<i64>,i64)->Vec<i64>",
        "traces":[trace([],[(3,),(-1,),(3,)],lambda s,n:sorted(s+[n])),
                  trace([9,2],[(0,),(7,),(-4,)],lambda s,n:sorted(s+[n]))]}),
    ("guarded_queue",{
        "requirement":"If the third argument is true append the second integer to the first list, preserving order and duplicates; otherwise return the first list unchanged.",
        "signature":"step(Vec<i64>,i64,bool)->Vec<i64>",
        "traces":[trace([],[(2,False),(3,True),(-1,True),(8,False)],lambda s,n,b:s+[n] if b else s),
                  trace([9,9],[(9,True),(0,False),(2,True)],lambda s,n,b:s+[n] if b else s)]})
]

def main():
    model=os.environ.get("COMPOSER_SPEC_MODEL","lfm3:1.7b")
    results=[]
    with tempfile.TemporaryDirectory(prefix="composer-spec-composed-") as directory:
        root=Path(directory)
        for label,evidence in CASES:
            src=root/f"{label}.json";out=root/f"{label}-report.json"
            src.write_text(json.dumps(evidence),encoding="utf-8")
            before=src.read_bytes()
            proc=cli("extract-reference-spec","--composed-catalog","--evidence",str(src),"--provider","ollama","--model",model,"--output",str(out),require_success=False,timeout=150)
            row={"domain":label,"exit":proc.returncode,"passed":False}
            if out.exists():
                report=json.loads(out.read_text(encoding="utf-8"))
                row.update(expression=report["expression"],uncertainties=report["uncertainties"],cases=report["cases_checked"],steps=report["transition_steps_checked"])
                row["passed"]=proc.returncode==0 and report["evidence_matches"] and report["extraction_mode"]=="composed_catalog" and not report["execution_authorized"] and not report["specification_independently_verified"] and src.read_bytes()==before
            else:
                row["error"]=proc.stderr[-1000:]
            print("COMPOSED_SPEC_CASE "+json.dumps(row),flush=True)
            results.append(row)
        print("COMPOSED_SPEC_SUMMARY "+json.dumps({"passed":sum(r["passed"] for r in results),"total":len(results),"model":model}),flush=True)
    assert all(r["passed"] for r in results),"composed specification acceptance failed"
if __name__=="__main__":
    main()
