"""Live metadata-only upstream discovery with no supplied repository catalog."""
import json
import pathlib
import re
import subprocess
import sys
import tempfile

def slot(description, output, kind):
    return {"interface": {"description": description,
            "input": [{"name": "text", "kind": "text", "description": "input text"}],
            "output": [{"name": output, "kind": kind, "description": description}]},
            "contract_cases": []}

def main():
    exe = pathlib.Path(sys.argv[1]).resolve(strict=True)
    with tempfile.TemporaryDirectory(prefix="composer-discovery-") as tmp:
        root = pathlib.Path(tmp)
        req = {"mode":"discover", "request":{
            "requirement":"Build text analysis with a word counter and a sentiment analyzer.",
            "slots":[slot("Count words in plain text", "count", "integer"),
                     slot("Analyze sentiment of plain text", "sentiment", "text")],
            "graph_cases": [], "target_root":str(root), "output_root":str(root/"output"),
            "python_image_id":"", "node_image_id":"", "approved_sources":[],
            "excluded_owners":["KUNDURUHIMANEESHREDDY"]}}
        path = root/"request.json"
        path.write_text(json.dumps(req),encoding="utf-8")
        print("RUNNING live public discovery with no candidate list",flush=True)
        p=subprocess.run([str(exe),"--model",sys.argv[2],"--request",str(path)],capture_output=True,text=True,timeout=240)
        if p.returncode:
            print("FAIL",p.stderr[-5000:],flush=True)
            assert not (root/"output").exists()
            return 1
        payload=json.loads(p.stdout)
        proof=payload["result"]
        assert proof["discovery_only"] is True
        assert proof["behavior_verified"] is False
        assert proof["execution_authorized"] is False
        assert len(proof["slots"]) == 2
        for found in proof["slots"]:
            assert found["candidates"]
            for candidate in found["candidates"]:
                assert candidate["repository"].startswith("https://github.com/")
                assert re.fullmatch(r"[0-9a-fA-F]{40}",candidate["commit"])
                assert candidate["declared_license"] in {"MIT","Apache-2.0","BSD-2-Clause","BSD-3-Clause","ISC"}
        assert not (root/"output").exists()
        print("PASS metadata discovery only",json.dumps(payload),flush=True)
        return 0

if __name__=="__main__":
    raise SystemExit(main())
