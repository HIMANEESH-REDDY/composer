"""Real-model unified construction acceptance: four generated scalar services."""
import json, pathlib, subprocess, sys, tempfile

def stage(name,n):
    join=name=="join"
    op="add_"+name
    args={"left":3,"right":4} if join else {"amount":3}
    delta=7 if join else 3
    effect=("accepts integer left and integer right, increases units by their sum and returns the new units"
        if join else "accepts integer amount, increases units by amount and returns the new units")
    req=f"Build a persistent integer units counter. Operation {op} {effect}. Operation read_units accepts no arguments, does not change units and returns units."
    descriptions={"root":"Root counter adds external amount", "left":"Left counter adds root result",
        "right":"Right counter adds root result", "join":"Join counter adds left result and right result"}
    return {"id":name+"-builder","description":descriptions[name],
        "build":{"kind":"scalar","requirement":req,"initial":{"units":n}},
        "acceptance":{"cases":[
            {"path":"/api/read_units","request":{},"status":200,"response":{"units":n,"result":n}},
            {"path":"/api/"+op,"request":args,"status":200,"response":{"units":n+delta,"result":n+delta}}],
            "restart_cases":[{"path":"/api/read_units","request":{},"status":200,"response":{"units":n+delta,"result":n+delta}}],
            "expected_state":{"units":n+delta}}}

def main():
    exe=pathlib.Path(sys.argv[1]).resolve(strict=True)
    model=sys.argv[2]
    with tempfile.TemporaryDirectory(prefix="composer-unified-http-live-") as tmp:
        root=pathlib.Path(tmp); dest=root/"published"; req=root/"request.json"
        data={"requirement":"Build a counter application with a root counter, a left counter, a right counter, and a join counter. The left counter depends on the root counter. The right counter depends on the root counter. The join counter depends on the left counter. The join counter depends on the right counter. Use add_root with the entry amount, add_left and add_right with the root result, and add_join with left and right results.",
          "catalog":[stage("join",1000),stage("right",100),stage("root",2),stage("left",10)],
          "http_pipeline":{"cases":[{"request":{"amount":3},"response":{"units":1120,"result":1120}},
              {"request":{"amount":2},"response":{"units":1254,"result":1254}}]},"destination":str(dest)}
        if len(sys.argv)>3:
            data["repair_attempts"]=int(sys.argv[3])
        req.write_text(json.dumps(data),encoding="utf-8")
        print("RUNNING real model",model,"repair_attempts",data.get("repair_attempts",0),flush=True)
        try:
            result=subprocess.run([str(exe),model,str(req)],capture_output=True,text=True,timeout=360)
            if result.returncode:
                assert not dest.exists(),"failed build published output"
                print("FAIL",result.stderr[-3000:],flush=True);return 1
            p=json.loads(result.stdout)
            assert p["runtime"]["http_pipeline"]["http_calls"]==8
            assert p["runtime"]["http_pipeline"]["max_wave_width"]==2
            assert p["runtime"]["live_interservice_integration_verified"] is True
            print("PASS",json.dumps({"pipeline":p["runtime"]["http_pipeline"],"repair":p["runtime"].get("autonomous_repair")}),flush=True);return 0
        except subprocess.TimeoutExpired:
            print("TIMEOUT; acceptance unconfirmed",flush=True);return 1
if __name__=="__main__":raise SystemExit(main())
