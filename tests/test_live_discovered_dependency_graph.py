"""Two-stage, requirements-driven discovery with external behavioral oracles.

Discovery mode only reads public metadata. Construction requires a separate
reviewed approval file and pre-provisioned immutable runtime IDs.
"""
import argparse
import json
from pathlib import Path
import subprocess
import tempfile

def field(name,kind,description):
    return {"name":name,"kind":kind,"description":description}
def case(inp,out):
    return {"input":inp,"expected_output":out}
def slot(description,inputs,outputs,cases):
    return {"interface":{"description":description,"input":inputs,"output":outputs},"contract_cases":cases}

def request(root,args):
    text=field("text","text","plain text to count")
    count=field("count","integer","word count")
    number=field("number","integer","word count passed as integer")
    even=field("even","boolean","whether the word count is even")
    target=root/"target"
    target.mkdir()
    target.joinpath("README.md").write_text("Text analysis application",encoding="utf-8")
    result={"requirement":"Build a word counter and an even number checker. The even number checker depends on the word counter. Count words in the input text, and pass the count to the checker to determine whether the count is even.",
            "slots":[slot("Count words in plain text",[text],[count],[case({"text":"one two three"},{"count":3}),case({"text":"hello world"},{"count":2}),case({"text":""},{"count":0})]),
                     slot("Check whether an integer is even",[number],[even],[case({"number":3},{"even":False}),case({"number":2},{"even":True}),case({"number":0},{"even":True})])],
            "graph_cases":[case({"0":{"text":"one two three"}},{"0":{"count":3},"1":{"even":False}}),
                           case({"0":{"text":"hello world"}},{"0":{"count":2},"1":{"even":True}}),
                           case({"0":{"text":""}},{"0":{"count":0},"1":{"even":True}})],
            "target_root":str(target),"output_root":str(root/"output"),"python_image_id":args.python_image,
            "node_image_id":args.node_image,"approved_sources":[],"excluded_owners":["KUNDURUHIMANEESHREDDY"],"allow_single_runtime":True}
    if args.approvals:
        result["approved_sources"]=json.loads(args.approvals.read_text(encoding="utf-8"))
    return result
def main():
    p=argparse.ArgumentParser()
    p.add_argument("mode",choices=["discover","graph"])
    p.add_argument("exe",type=Path)
    p.add_argument("--model",default="qwen2.5:3b-instruct")
    p.add_argument("--python-image",default="")
    p.add_argument("--node-image",default="")
    p.add_argument("--approvals",type=Path)
    p.add_argument("--evidence",required=True,type=Path)
    args=p.parse_args()
    if args.mode=="graph" and not args.approvals:
        p.error("graph execution requires reviewed source approvals")
    with tempfile.TemporaryDirectory(prefix="composer-dependency-graph-") as tmp:
        root=Path(tmp)
        req=root/"request.json"
        req.write_text(json.dumps({"mode":args.mode,"request":request(root,args)}),encoding="utf-8")
        print("RUNNING",args.mode,flush=True)
        proc=subprocess.run([str(args.exe.resolve(strict=True)),"--model",args.model,"--request",str(req)],capture_output=True,text=True,timeout=300)
        if proc.returncode:
            print("FAIL",proc.stderr[-5000:],flush=True)
            assert not (root/"output").exists()
            return 1
        proof=json.loads(proc.stdout)
        args.evidence.write_text(json.dumps(proof,indent=2),encoding="utf-8")
        if args.mode=="discover":
            assert proof["result"]["discovery_only"] and not proof["result"]["execution_authorized"]
            assert not (root/"output").exists()
        else:
            runtime=proof["result"]["runtime"]
            assert runtime["all_graph_node_outputs_independently_verified"]
            assert runtime["graph_cases_passed"]==3 and runtime["component_count"]==2
            assert runtime["runtime_family_count"]==1 and runtime["polyglot_verified"] is False
            assert (root/"output").is_dir()
        print("PASS",args.mode,json.dumps(proof),flush=True)
        return 0
if __name__=="__main__":
    raise SystemExit(main())
