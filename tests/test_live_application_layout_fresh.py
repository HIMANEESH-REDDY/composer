"""Fresh text application inference; no supplied typed layout."""
import json, os, tempfile
from pathlib import Path
from test_pinned_public_multifile import cli
REQUIREMENT=("Build a text history application with components append and normalize. "
    "The shared state is a string named history. The append component accepts one string named text "
    "and concatenates it after history without a separator, storing and returning the result. "
    "The normalize component takes no arguments, converts only ASCII uppercase letters in history "
    "to lowercase, stores and returns the result. There is no database.")
def main():
    append=[("X","y","Xy"),("a","B","aB"),("","Ab","Ab")]
    normal=[("AbC","abc"),("Z \u00c9","z \u00c9"),("A!","a!")]
    e={"requirement":REQUIREMENT,"calibration":[
        {"component":"append","samples":[{"state":{"history":s},"operation":{"text":t},"expected_state":{"history":n},"expected_result":n,"expected_database_additions":{}} for s,t,n in append]},
        {"component":"normalize","samples":[{"state":{"history":s},"operation":{},"expected_state":{"history":n},"expected_result":n,"expected_database_additions":{}} for s,n in normal]}],
        "traces":[{"initial_state":{"history":"UP"},"transitions":[
            {"component":"append","operation":{"text":"\u00c9A"},"expected_state":{"history":"UP\u00c9A"},"expected_result":"UP\u00c9A"},
            {"component":"normalize","operation":{},"expected_state":{"history":"up\u00c9a"},"expected_result":"up\u00c9a"},
            {"component":"append","operation":{"text":"Z"},"expected_state":{"history":"up\u00c9aZ"},"expected_result":"up\u00c9aZ"}]}]}
    with tempfile.TemporaryDirectory(prefix="composer-layout-fresh-") as tmp:
        root=Path(tmp);ev=root/"evidence.json";out=root/"report.json"
        ev.write_text(json.dumps(e),encoding="utf-8");before=ev.read_bytes()
        mode=["--calibrated-schema"] if os.environ.get("COMPOSER_LAYOUT_CALIBRATED")=="1" else (["--staged"] if os.environ.get("COMPOSER_LAYOUT_STAGED")=="1" else [])
        p=cli("infer-application-layout",*mode,REQUIREMENT,"--evidence",str(ev),"--provider","ollama","--model",os.environ.get("COMPOSER_SPEC_MODEL","lfm3:1.7b"),"--output",str(out),require_success=False,timeout=240)
        row={"exit":p.returncode,"passed":False}
        if out.exists():
            r=json.loads(out.read_text(encoding="utf-8"));x=r.get("extracted")
            row.update(inference_mode=r["inference_mode"],layout=r["layout"],checks=x["contract"]["transitions_derived"] if x else 0)
            row["passed"]=bool(p.returncode==0 and x and x["evidence_matches"] and row["checks"]==3 and not r["execution_authorized"] and not r["independently_verified"] and before==ev.read_bytes() and (os.environ.get("COMPOSER_LAYOUT_CALIBRATED")!="1" or r["inference_mode"]=="calibration_grounded"))
        else:row["error"]=p.stderr[-1500:]
        print("FRESH_LAYOUT_CASE "+json.dumps(row),flush=True)
        assert row["passed"]
if __name__=="__main__":main()
