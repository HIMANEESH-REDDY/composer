"""Frozen caller-evidence tests for bounded model specification extraction.
The CLI sends only the requirement, signature and mode to the local model.
Failures are reported without sending oracle feedback or changing cases.
"""
import json
import os
import tempfile
from pathlib import Path
from test_pinned_public_multifile import cli

CASES = [
    ("text", {"requirement":"Return the number of Unicode scalar values in the input string (not UTF-8 bytes).",
        "signature":"ported(&str)->usize","cases":[
        {"inputs":[""],"expected":"0"},{"inputs":["a b"],"expected":"3"},
        {"inputs":["\u00e9\U0001f642"],"expected":"2"},{"inputs":["e\u0301"],"expected":"2"}]}),
    ("collection", {"requirement":"Return the input list of signed integers sorted in ascending order, keeping duplicates.",
        "signature":"ported(Vec<i64>)->Vec<i64>","cases":[
        {"inputs":["[]"],"expected":"[]"},{"inputs":["[3,1,3]"],"expected":"[1,3,3]"},
        {"inputs":["[-2,0,-4]"],"expected":"[-4,-2,0]"},{"inputs":["[1]"],"expected":"[1]"}]}),
    ("state", {"requirement":"The first input is the current queue of signed integers. Append the second input to its end and return the updated queue, retaining duplicates and order.",
        "signature":"step(Vec<i64>,i64)->Vec<i64>","traces":[
        {"initial":"[]","steps":[{"inputs":["3"],"expected_state":"[3]"},{"inputs":["-1"],"expected_state":"[3,-1]"}]},
        {"initial":"[9]","steps":[{"inputs":["9"],"expected_state":"[9,9]"},{"inputs":["0"],"expected_state":"[9,9,0]"}]}]}),
]
def main():
    model=os.environ.get("COMPOSER_SPEC_MODEL","lfm3:1.7b")
    results=[]
    with tempfile.TemporaryDirectory(prefix="composer-spec-evidence-") as directory:
        root=Path(directory)
        for label,evidence in CASES:
            src=root/f"{label}.json"
            out=root/f"{label}-report.json"
            src.write_text(json.dumps(evidence),encoding="utf-8")
            before=src.read_bytes()
            mode=["--typed-catalog"] if os.environ.get("COMPOSER_SPEC_CATALOG")=="1" else []
            proc=cli("extract-reference-spec",*mode,"--evidence",str(src),"--provider","ollama","--model",model,"--output",str(out),require_success=False,timeout=150)
            row={"domain":label,"exit":proc.returncode}
            if out.exists():
                report=json.loads(out.read_text(encoding="utf-8"))
                row.update(expression=report["expression"],uncertainties=report["uncertainties"],cases=report["cases_checked"],steps=report["transition_steps_checked"])
                row["passed"]=proc.returncode==0 and report["evidence_matches"] and not report["execution_authorized"] and not report["specification_independently_verified"] and src.read_bytes()==before
            else:
                row.update(passed=False,error=proc.stderr[-1000:])
            print("SPEC_CASE "+json.dumps(row),flush=True)
            results.append(row)
        print("SPEC_SUMMARY "+json.dumps({"passed":sum(r["passed"] for r in results),"total":len(results),"model":model}),flush=True)
    assert all(r["passed"] for r in results), "model specification extraction gate failed"

if __name__=="__main__":
    main()
