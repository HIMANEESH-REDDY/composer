"""Held-out three-entity application from prose; no hand-authored bindings."""
import json
from pathlib import Path
import subprocess
import sys
import tempfile

ROOT = Path(__file__).resolve().parents[1]
def main():
    infer, compiler = [str(Path(x).resolve(strict=True)) for x in sys.argv[1:3]]
    model = sys.argv[3]
    with tempfile.TemporaryDirectory(prefix="composer-unfamiliar-app-") as tmp:
        root=Path(tmp)
        req=root/"requirement.txt"
        req.write_text("Build a community workshop tool lending application. Manage members with integer id and text name, tools with integer id and text label, and loans with integer id, member_id referring to members, tool_id referring to tools, and a boolean returned field. Members and tools must exist before a loan can be created. Support CRUD for all three tables, equality filtering of loans, and joining loans with tools or members. No authentication or other features.",encoding="utf-8")
        cases=[]
        def case(table,operation,body,response,status=200):
            cases.append(dict(path=f"/api/{table}/{operation}",request=body,response=response,status=status))
        member={"id":1,"name":"Nora"}; renamed={**member,"name":"Nora R"}
        tool={"id":2,"label":"Clamp"}; changed={**tool,"label":"Bar clamp"}
        loan={"id":3,"member_id":1,"tool_id":2,"returned":False}
        returned={**loan,"returned":True}
        case("loans","create",loan,{"error":"constraint rejected"},409)
        for t,a,b in [("members",member,renamed),("tools",tool,changed)]:
            case(t,"create",a,a);case(t,"read",{"id":a["id"]},a);case(t,"update",b,b)
        case("loans","create",loan,loan);case("loans","read",{"id":3},loan)
        case("loans","update",returned,returned)
        case("loans","by_returned",{"limit":10,"offset":0,"match_value":True},[returned])
        case("loans","join_tool_id",{"limit":10,"offset":0},[{**returned,"parent_id":2,"parent_label":"Bar clamp"}])
        case("loans","join_member_id",{"limit":10,"offset":0},[{**returned,"parent_id":1,"parent_name":"Nora R"}])
        case("members","remove",{"id":1},{"error":"constraint rejected"},409)
        case("tools","remove",{"id":2},{"error":"constraint rejected"},409)
        for t,i in [("loans",3),("members",1),("tools",2)]:
            case(t,"remove",{"id":i},{"id":i,"deleted":True})
        # Keep nonempty state for the independent database check.
        case("members","create",member,member);case("tools","create",tool,tool);case("loans","create",loan,loan)
        oracle=root/"oracle.json"
        oracle.write_text(json.dumps({"cases":cases,"expected_rows":{"members":[member],"tools":[tool],"loans":[{**loan,"returned":0}]}}),encoding="utf-8")
        dest=root/"published"
        command=[sys.executable,str(ROOT/"scripts/construct_inferred_relational.py"),infer,compiler,model,str(req),str(oracle),str(dest)]
        p=subprocess.run(command,capture_output=True,text=True,timeout=360)
        if p.returncode:
            raise RuntimeError(p.stderr[-5000:]+"\n"+p.stdout[-1000:])
        result=json.loads(p.stdout)
        assert result["published"] and result["verification"]["http_cases_passed"]==len(cases)
        m=result["model"]
        assert set(m["schema"]["tables"])=={"members","tools","loans"}
        assert {(x["table"],x["column"],x["references"]) for x in m["foreign_keys"]}=={("loans","member_id","members"),("loans","tool_id","tools")}
        assert (dest/"composer-relational-evidence.json").is_file()
        print(json.dumps({"passed":True,"tables":len(m["schema"]["tables"]),"relationships":len(m["foreign_keys"]),"http_cases":len(cases),"published":True,"independent_rows":True}),flush=True)
        # Repeat the independent publication gate with the same inferred model,
        # not another inference call. A deliberately wrong response must fail
        # specifically at the verifier and must never leave a published bundle.
        model_path=root/"inferred-model.json"
        model_path.write_text(json.dumps(m),encoding="utf-8")
        bad=root/"wrong-oracle.json"
        wrong=json.loads(oracle.read_text(encoding="utf-8"))
        wrong["cases"][0]["response"]={"error":"wrong expectation"}
        bad.write_text(json.dumps(wrong),encoding="utf-8")
        refused=root/"refused"
        negative=subprocess.run([sys.executable,str(ROOT/"scripts/publish_relational.py"),compiler,str(model_path),str(bad),str(refused)],capture_output=True,text=True,timeout=90)
        assert negative.returncode!=0 and "independent HTTP case 1 failed" in negative.stderr, negative.stderr
        assert not refused.exists()
        print(json.dumps({"negative_gate_passed":True,"publication_refused":True}),flush=True)
if __name__=="__main__": main()
