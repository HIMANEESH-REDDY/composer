"""Independent HTTP and database acceptance for typed business constraints."""
import json, subprocess, sys, tempfile
from pathlib import Path
sys.path.insert(0,str(Path(__file__).resolve().parents[1]/"scripts"))
from publish_relational import verify

def fixture():
    def table(*fields):
        return {"columns":{f:{"kind":"integer"} for f in fields},"primary_key":["id"]}
    return {"schema":{"tables":{"projects":table("id","limit_value"),"jobs":table("id","project_id","cost","state")}},
            "foreign_keys":[{"table":"jobs","column":"project_id","references":"projects"}],
            "business_rules":[{"kind":"parent_compare","child_table":"jobs","foreign_key":"project_id","child_value":"cost","parent_table":"projects","parent_value":"limit_value","comparison":"le"},
                              {"kind":"state_transition","table":"jobs","column":"state","initial":[0],"transitions":[[0,1],[1,2]],"allow_delete":False}]}

def oracle():
    def case(t,op,body,resp,status=200):
        return {"path":f"/api/{t}/{op}","request":body,"status":status,"response":resp}
    def fail(t,op,body):
        return case(t,op,body,{"error":"constraint rejected"},409)
    def action(t,op,body):
        return {"path":f"/api/{t}/{op}","request":body}
    p={"id":1,"limit_value":10}
    j={"id":1,"project_id":1,"cost":8,"state":0}
    active={**j,"state":1}
    done={**j,"state":2}
    p2={"id":2,"limit_value":20}
    low={**p,"limit_value":7}
    cases=[case("projects","create",p,p),case("projects","read",{"id":1},p),
           case("projects","create",p2,p2),case("projects","remove",{"id":2},{"id":2,"deleted":True}),
           fail("jobs","create",{**j,"cost":11}),fail("jobs","create",{**j,"state":2}),
           case("jobs","create",j,j),case("jobs","read",{"id":1},j),
           fail("projects","update",low),case("projects","read",{"id":1},p),
           fail("jobs","update",{**j,"cost":11}),fail("jobs","update",done),fail("jobs","remove",{"id":1}),
           case("jobs","update",active,active),
           case("transaction","batch",[action("projects","update",{**p,"limit_value":12}),action("jobs","update",{**active,"cost":13})],{"error":"constraint rejected"},409),
           case("projects","read",{"id":1},p),case("jobs","read",{"id":1},active),
           case("transaction","batch",[action("projects","update",{**p,"limit_value":12}),action("jobs","update",done)],[{**p,"limit_value":12},done]),
           case("jobs","read",{"id":1},done),fail("jobs","update",active),
           case("projects","update",{**p,"limit_value":9},{**p,"limit_value":9})]
    return {"cases":cases,"expected_rows":{"projects":[{**p,"limit_value":9}],"jobs":[done]}}

def run(binary,model,expect):
    with tempfile.TemporaryDirectory() as tmp:
        root=Path(tmp); path=root/"model.json";path.write_text(json.dumps(model),encoding="utf-8")
        draft=json.loads(subprocess.check_output([binary,str(path)],timeout=30))
        assert draft["independently_verified"] is False
        stage=root/"bundle";stage.mkdir()
        for name,source in draft["files"].items():
            (stage/name).write_text(source,encoding="utf-8")
        return verify(stage,model,expect)

if __name__=="__main__":
    binary=str(Path(sys.argv[1]).resolve())
    model=fixture();expect=oracle()
    if len(sys.argv)==5 and sys.argv[2]=="--live":
        from construct_inferred_relational import construct
        requirement="""Build a CRUD app with two tables. projects has integer id and integer limit_value. jobs has integer id, integer project_id referencing projects.id, integer cost and integer state. Each job cost must be at most its linked project's limit_value; enforce this when creating or updating a job and when reducing a project's limit. New jobs start in state 0. A job can change state only from 0 to 1, or 1 to 2; leaving state unchanged is allowed. Jobs must never be deleted. Projects can be deleted if unreferenced. Support atomic ordered batches of mutations that entirely roll back on any rejection. No other features."""
        with tempfile.TemporaryDirectory() as tmp:
            root=Path(tmp)
            req=root/"req.txt";req.write_text(requirement,encoding="utf-8")
            expected=root/"oracle.json";expected.write_text(json.dumps(expect),encoding="utf-8")
            result=construct(sys.argv[3],binary,sys.argv[4],req,expected,root/"verified")
            assert result["published"] and result["verification"]["http_cases_passed"]==len(expect["cases"])
            print(json.dumps({"mode":"live_model","attempts":result["inference_attempts"],"verification":result["verification"],"rules":result["model"].get("business_rules",[])}),flush=True)
        raise SystemExit(0)
    proof=run(binary,model,expect)
    print(json.dumps(proof),flush=True)
    for i in range(len(model["business_rules"])):
        mutant={**model,"business_rules":model["business_rules"][:i]+model["business_rules"][i+1:]}
        try:run(binary,mutant,expect)
        except ValueError as err:
            assert "independent HTTP case" in str(err),str(err)
        else:raise AssertionError("weakened rule passed")
    print("2/2 rule-removal mutations rejected",flush=True)
