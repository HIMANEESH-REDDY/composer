"""Separate route/effect calibration; replay the unchanged warehouse holdout."""
import json, os, tempfile
from pathlib import Path
from test_live_application_model import fixture
from test_pinned_public_multifile import cli

def main():
    evidence=fixture()
    rows=[
        (0,[(5,2,7,2),(20,4,24,4),(11,5,16,5)]),
        (1,[(25,4,21,-4),(30,2,28,-2),(8,7,1,-7)]),
    ]
    evidence["calibration"]=[{"group_index":g,"component_index":0,"samples":[
        {"state":{"stock":s},"operation":{"quantity":q},"expected_state":{"stock":next_stock},
         "expected_result":next_stock,"expected_database_additions":{"net":delta}}
        for s,q,next_stock,delta in samples]} for g,samples in rows]
    model=os.environ.get("COMPOSER_SPEC_MODEL","lfm3:1.7b")
    with tempfile.TemporaryDirectory(prefix="composer-app-calibrated-") as tmp:
        root=Path(tmp);src=root/"evidence.json";out=root/"report.json"
        src.write_text(json.dumps(evidence),encoding="utf-8");before=src.read_bytes()
        p=cli("extract-application-model","--evidence",str(src),"--provider","ollama","--model",model,"--output",str(out),require_success=False,timeout=240)
        row={"exit":p.returncode,"passed":False,"model":model}
        if out.exists():
            r=json.loads(out.read_text(encoding="utf-8"))
            row.update(selections=r["model_selections"],calibration_observations=r["calibration_observations"],transitions=r["contract"]["transitions_derived"],database_checks=r["contract"]["database_contracts_derived"],rules=r["formal_model"]["rules"])
            row["passed"]=p.returncode==0 and r["evidence_matches"] and r["calibration_observations"]==6 and r["calibration_sha256"] and not r["execution_authorized"] and not r["independently_verified"] and src.read_bytes()==before
            row["passed"]=bool(row["passed"])
        else: row["error"]=p.stderr[-1500:]
        print("CALIBRATED_APPLICATION_MODEL_CASE "+json.dumps(row),flush=True)
        assert row["passed"],"calibrated application extraction rejected"
if __name__=="__main__":main()
