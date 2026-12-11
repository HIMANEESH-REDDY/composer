"""Frozen natural-language layout inference and withheld named evidence."""
import json, os, tempfile
from pathlib import Path
from test_pinned_public_multifile import cli

# No component layout, field type declarations, effect ASTs or rule catalog
# are supplied to the inference model. Observations remain local.
REQUIREMENT = ("Build a stock movement application with two components named receive and ship. "
    "The shared state is a signed integer stock. Each component accepts a signed integer quantity. "
    "Receive increases stock by quantity; ship decreases stock by quantity. "
    "Each returns the updated stock as an integer. Persist the net movement in the integer database row net: "
    "receive adds quantity itself and ship adds negative quantity.")
def fixture():
    rows=[("receive",[(5,2,7,2),(20,4,24,4),(11,5,16,5),(1,5,6,5)]),
          ("ship",[(25,4,21,-4),(30,2,28,-2),(8,7,1,-7)])]
    traces=[]
    for initial,events,net in [(10,[("receive",7,17),("ship",3,14),("receive",2,16),("ship",9,7)],-3),
                                (0,[("receive",4,4),("ship",1,3),("receive",8,11),("ship",10,1)],1)]:
        traces.append({"initial_state":{"stock":initial},"transitions":[{"component":name,"operation":{"quantity":q},"expected_state":{"stock":n},"expected_result":n} for name,q,n in events],
            "database":{"python_image_id":"sha256:"+"a"*64,"expected_rows":{"net":net}}})
    return {"requirement":REQUIREMENT,"traces":traces,"calibration":[{"component":name,"samples":[
        {"state":{"stock":s},"operation":{"quantity":q},"expected_state":{"stock":n},"expected_result":n,"expected_database_additions":{"net":d}} for s,q,n,d in samples]} for name,samples in rows]}

def main():
    model=os.environ.get("COMPOSER_SPEC_MODEL","lfm3:1.7b")
    with tempfile.TemporaryDirectory(prefix="composer-layout-live-") as tmp:
        root=Path(tmp);ev=root/"evidence.json";out=root/"report.json"
        ev.write_text(json.dumps(fixture()),encoding="utf-8");before=ev.read_bytes()
        mode=["--calibrated-schema"] if os.environ.get("COMPOSER_LAYOUT_CALIBRATED")=="1" else (["--staged"] if os.environ.get("COMPOSER_LAYOUT_STAGED")=="1" else [])
        p=cli("infer-application-layout",*mode,REQUIREMENT,"--evidence",str(ev),"--provider","ollama","--model",model,"--output",str(out),require_success=False,timeout=240)
        row={"exit":p.returncode,"passed":False,"model":model}
        if out.exists():
            r=json.loads(out.read_text(encoding="utf-8"));x=r.get("extracted")
            row.update(inference_mode=r["inference_mode"],layout=r["layout"],checks=x["contract"]["transitions_derived"] if x else 0, database_checks=x["contract"]["database_contracts_derived"] if x else 0)
            row["passed"]=bool(p.returncode==0 and x and x["evidence_matches"] and row["checks"]==8 and row["database_checks"]==2 and not r["execution_authorized"] and not r["independently_verified"] and before==ev.read_bytes() and (os.environ.get("COMPOSER_LAYOUT_CALIBRATED")!="1" or r["inference_mode"]=="calibration_grounded"))
        else: row["error"]=p.stderr[-1500:]
        print("INFERRED_LAYOUT_CASE "+json.dumps(row),flush=True)
        assert row["passed"]
if __name__=="__main__":main()
