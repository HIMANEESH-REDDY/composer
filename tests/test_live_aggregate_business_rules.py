"""Independent execution contract for per-parent aggregate limits and multi-entity batches."""
import json, sys, tempfile
from pathlib import Path
from test_live_typed_business_rules import run, verify

def fixture():
    def table(*fields):
        return {"columns":{f:{"kind":"integer"} for f in fields},"primary_key":["id"]}
    return {"schema":{"tables":{"parents":table("id","capacity","max_count"),"children":table("id","parent_id","amount"),"events":table("id","code")}},
            "foreign_keys":[{"table":"children","column":"parent_id","references":"parents"}],
            "business_rules":[
                {"kind":"aggregate_limit","child_table":"children","foreign_key":"parent_id","child_value":"amount","parent_table":"parents","parent_value":"capacity","aggregate":"sum"},
                {"kind":"aggregate_limit","child_table":"children","foreign_key":"parent_id","child_value":None,"parent_table":"parents","parent_value":"max_count","aggregate":"count"}
            ]}

def oracle():
    def case(t,op,body,resp,status=200):
        return {"path":f"/api/{t}/{op}","request":body,"status":status,"response":resp}
    def fail(t,op,body):
        return case(t,op,body,{"error":"constraint rejected"},409)
    def action(t,op,body):
        return {"path":f"/api/{t}/{op}","request":body}
    p={"id":1,"capacity":10,"max_count":2}
    q={"id":2,"capacity":5,"max_count":2}
    r={"id":3,"capacity":0,"max_count":0}
    a={"id":1,"parent_id":1,"amount":6}
    b={"id":2,"parent_id":1,"amount":4}
    c={"id":3,"parent_id":1,"amount":-2}
    moved={**b,"parent_id":2}
    reduced={**p,"capacity":4}
    expanded={**p,"capacity":6}
    event={"id":1,"code":9}
    edited={"id":1,"code":10}
    audit={"id":2,"code":11}
    cases=[
        fail("parents","create",{**r,"capacity":-1}),
        fail("parents","create",{**r,"max_count":-1}),
        case("parents","create",p,p),case("parents","create",q,q),case("parents","create",r,r),
        case("parents","remove",{"id":3},{"id":3,"deleted":True}),
        case("parents","read",{"id":1},p),
        case("children","create",a,a),case("children","create",b,b),
        case("children","create",{"id":4,"parent_id":2,"amount":1},{"id":4,"parent_id":2,"amount":1}),
        case("children","remove",{"id":4},{"id":4,"deleted":True}),
        fail("children","create",{**c,"amount":0}),
        fail("children","update",{**a,"amount":7}),
        fail("parents","update",{**p,"capacity":9}),
        fail("parents","update",{**p,"max_count":1}),
        case("children","read",{"id":1},a),
        case("children","join_parent_id",{"limit":10,"offset":0},[
            {**a,"joined_field_0":1,"parent_capacity":10,"parent_max_count":2},
            {**b,"joined_field_0":1,"parent_capacity":10,"parent_max_count":2}
        ]),
        case("children","update",moved,moved),
        case("children","create",c,c),
        case("parents","update",reduced,reduced),
        fail("children","remove",{"id":3}),
        fail("children","update",{**c,"parent_id":2}),
        case("children","read",{"id":3},c),
        case("events","create",event,event),case("events","read",{"id":1},event),
        case("events","update",edited,edited),case("events","remove",{"id":1},{"id":1,"deleted":True}),
        case("transaction","batch",[action("events","create",audit),action("parents","update",expanded),action("children","remove",{"id":3})],[audit,expanded,{"id":3,"deleted":True}]),
        case("transaction","batch",[action("events","create",event),action("parents","update",{**expanded,"capacity":7}),action("children","create",{**c,"amount":3})],{"error":"constraint rejected"},409),
        case("events","read",{"id":1},{"error":"record not found"},404),
        case("parents","read",{"id":1},expanded),
        case("children","read",{"id":3},{"error":"record not found"},404),
        case("events","read",{"id":2},audit)]
    return {"cases":cases,"expected_rows":{"parents":[expanded,q],"children":[a,moved],"events":[audit]}}

def reference(model,expect):
    """Handwritten SQL control; not evidence for the Rust compiler."""
    ddl="""CREATE TABLE parents(id INTEGER NOT NULL PRIMARY KEY,capacity INTEGER NOT NULL,max_count INTEGER NOT NULL) STRICT;
CREATE TABLE children(id INTEGER NOT NULL PRIMARY KEY,parent_id INTEGER NOT NULL,amount INTEGER NOT NULL,FOREIGN KEY(parent_id) REFERENCES parents(id) ON DELETE RESTRICT) STRICT;
CREATE TABLE events(id INTEGER NOT NULL PRIMARY KEY,code INTEGER NOT NULL) STRICT;"""
    triggers={}
    for i,r in enumerate(model["business_rules"]):
        expr,limit=("COALESCE(SUM(amount),0)","capacity") if r["aggregate"]=="sum" else ("COUNT(*)","max_count")
        def condition(group):
            return f"EXISTS (SELECT 1 FROM parents p WHERE p.id={group} AND (SELECT {expr} FROM children WHERE parent_id=p.id)>p.{limit})"
        for name,event,table,cond in [
            ("insert","INSERT","children",condition("NEW.parent_id")),
            ("update","UPDATE","children",condition("NEW.parent_id")+" OR "+condition("OLD.parent_id")),
            ("delete","DELETE","children",condition("OLD.parent_id")),
            ("parent_insert","INSERT","parents",condition("NEW.id")),
            ("parent_update","UPDATE","parents",condition("NEW.id"))]:
            key=f"ref_{i}_{name}"
            triggers[key]=f"CREATE TRIGGER {key} AFTER {event} ON {table} WHEN {cond} BEGIN SELECT RAISE(ABORT,'rejected'); END"
    routes={}
    for t,definition in model["schema"]["tables"].items():
        row={k:v["kind"] for k,v in definition["columns"].items()}
        for op in ("create","read","update","delete"):
            routes[f"/api/{t}/"+("remove" if op=="delete" else op)]={"table":t,"operation":op,"request":row if op in ("create","update") else {"id":"integer"},"response":{"id":"integer","deleted":"boolean"} if op=="delete" else row}
    routes["/api/children/join_parent_id"]={"table":"children","operation":"join_parent_id","query":True,"filter":None,"join":{"column":"parent_id","parent":"parents","aliases":{"id":"joined_field_0","capacity":"parent_capacity","max_count":"parent_max_count"}},"request":{"limit":"integer","offset":"integer"},"response":{"id":"integer","parent_id":"integer","amount":"integer","joined_field_0":"integer","parent_capacity":"integer","parent_max_count":"integer"}}
    routes["/api/transaction/batch"]={"batch":True}
    config={**model,"routes":routes,"ddl":ddl+"\n"+"\n".join(sql+";" for sql in triggers.values()),"business_triggers":triggers}
    with tempfile.TemporaryDirectory() as tmp:
        stage=Path(tmp)
        runtime=(Path(__file__).resolve().parents[1]/"crates/orchestration/src/relational_runtime.py").read_text()
        (stage/"server.py").write_text(runtime+"\nCONFIG=json.loads("+repr(json.dumps(config))+")\nmain()\n")
        return verify(stage,model,expect)

if __name__=="__main__":
    model=fixture();expect=oracle()
    control=sys.argv[1]=="--reference"
    execute=reference if control else lambda m,e:run(str(Path(sys.argv[1]).resolve()),m,e)
    print(json.dumps({"mode":"reference_sql" if control else "generated","proof":execute(model,expect)}),flush=True)
    for i in range(len(model["business_rules"])):
        mutant={**model,"business_rules":model["business_rules"][:i]+model["business_rules"][i+1:]}
        try:execute(mutant,expect)
        except ValueError as err:
            assert "independent HTTP case" in str(err),str(err)
        else:raise AssertionError("aggregate mutant passed")
    print("2/2 aggregate-rule mutations rejected",flush=True)
