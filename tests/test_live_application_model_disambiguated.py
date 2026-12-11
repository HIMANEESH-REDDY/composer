"""Disambiguated calibration and additional independently fixed boundary trace."""
import json, os, tempfile
from pathlib import Path
from test_live_application_model import fixture
from test_pinned_public_multifile import cli

def main():
    evidence=fixture()
    rows=[(0,[(5,2,7,2),(20,4,24,4),(11,5,16,5),(1,5,6,5)]),
          (1,[(25,4,21,-4),(30,2,28,-2),(8,7,1,-7)])]
    evidence["calibration"]=[{"group_index":g,"component_index":0,"samples":[
        {"state":{"stock":s},"operation":{"quantity":q},"expected_state":{"stock":n},
         "expected_result":n,"expected_database_additions":{"net":d}}
        for s,q,n,d in samples]} for g,samples in rows]
    operations=[(0,4,4),(1,1,3),(0,8,11),(1,10,1)]
    steps=[{"group_index":g,"component_index":0,"operation":{"quantity":q}} for g,q,_ in operations]
    database={"python_image_id":"sha256:"+("a"*64)}
    evidence["traces"].append({"initial_state":{"stock":0},"transitions":steps,"database":database})
    evidence["acceptance"].append({"initial_state":{"stock":0},"transitions":[{**s,"expected_state":{"stock":n},"expected_result":n} for s,(_,_,n) in zip(steps,operations)],"database":{**database,"expected_rows":{"net":1}}})
    model=os.environ.get("COMPOSER_SPEC_MODEL","lfm3:1.7b")
    with tempfile.TemporaryDirectory(prefix="composer-app-disambiguated-") as tmp:
        root=Path(tmp);src=root/"evidence.json";out=root/"report.json"
        src.write_text(json.dumps(evidence),encoding="utf-8");before=src.read_bytes()
        p=cli("extract-application-model","--evidence",str(src),"--provider","ollama","--model",model,"--output",str(out),require_success=False,timeout=240)
        row={"exit":p.returncode,"passed":False,"model":model}
        if out.exists():
            r=json.loads(out.read_text(encoding="utf-8"))
            effect=r["formal_model"]["rules"][0]["database_additions"]["net"]
            row.update(selections=r["model_selections"],observations=r["calibration_observations"],transitions=r["contract"]["transitions_derived"],database_checks=r["contract"]["database_contracts_derived"],incoming_effect=effect)
            row["passed"]=p.returncode==0 and r["evidence_matches"] and effect=={"kind":"input","index":1} and r["calibration_observations"]==7 and r["contract"]["transitions_derived"]==8 and not r["execution_authorized"] and not r["independently_verified"] and before==src.read_bytes()
        else: row["error"]=p.stderr[-1500:]
        print("DISAMBIGUATED_APP_CASE "+json.dumps(row),flush=True)
        assert row["passed"]
if __name__=="__main__":main()
