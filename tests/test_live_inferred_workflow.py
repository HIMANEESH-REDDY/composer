"""Real-model workflow inference plus independently authored runtime expectations."""
import json
import subprocess
import sys
import tempfile
from pathlib import Path

from test_live_aggregate_business_rules import fixture
from test_live_typed_business_rules import run

def inference(binary, model, name, requirement, types, values):
    with tempfile.TemporaryDirectory() as tmp:
        root=Path(tmp)
        paths=[root/"model.json",root/"requirement.txt",root/"types.json",root/"inputs.json"]
        for path,value in zip(paths,[json.dumps(model),requirement,json.dumps(types),json.dumps(values)]):
            path.write_text(value,encoding="utf-8")
        draft=json.loads(subprocess.check_output([binary,name,*map(str,paths)],timeout=240))
        assert draft["execution_authorized"] is False and draft["independently_verified"] is False
        return draft["batch"]

def case(table,op,body,result,status=200):
    return {"path":f"/api/{table}/{op}","request":body,"status":status,"response":result}

def expected_create(values):
    return [
        {"path":"/api/parents/create","request":{"id":values["parent"],"capacity":values["capacity"],"max_count":values["maximum"]}},
        {"path":"/api/children/create","request":{"id":values["child"],"parent_id":values["parent"],"amount":values["amount"]}},
        {"path":"/api/events/create","request":{"id":values["event"],"code":values["code"]}},
    ]

def main(infer,compiler,name):
    model=fixture()
    req="Atomically create a parents record with id parent, capacity capacity, max_count maximum; then create a children record with id child, parent_id parent, amount amount; then create an events record with id event, code code. Each named value is the corresponding input parameter. Do not add any mutations."
    values={"parent":31,"capacity":10,"maximum":2,"child":41,"amount":6,"event":51,"code":7}
    types={k:"integer" for k in values}
    valid=inference(infer,model,name,req,types,values)
    assert valid==expected_create(values)
    invalid_values={"parent":32,"capacity":10,"maximum":2,"child":42,"amount":11,"event":52,"code":8}
    invalid=inference(infer,model,name,req,types,invalid_values)
    assert invalid==expected_create(invalid_values)
    p,c,e=[a["request"] for a in valid]
    # The oracle is independent and never passed to the model.
    cases=[case("transaction","batch",valid,[p,c,e]),
           case("transaction","batch",invalid,{"error":"constraint rejected"},409),
           case("parents","read",{"id":32},{"error":"record not found"},404),
           case("children","read",{"id":42},{"error":"record not found"},404),
           case("events","read",{"id":52},{"error":"record not found"},404)]
    # The shared verifier requires successful CRUD routes on each table.
    for table,row in [("parents",p),("children",c),("events",e)]:
        cases.append(case(table,"read",{"id":row["id"]},row))
    p2={"id":99,"capacity":10,"max_count":1}
    c2={"id":99,"parent_id":99,"amount":2}
    e2={"id":99,"code":2}
    for table,row in [("parents",p2),("children",c2),("events",e2)]:
        cases.extend([case(table,"create",row,row),case(table,"update",row,row)])
    for table in ("children","parents","events"):
        cases.append(case(table,"remove",{"id":99},{"id":99,"deleted":True}))
    oracle={"cases":cases,"expected_rows":{"parents":[p],"children":[c],"events":[e]}}
    proof=run(compiler,model,oracle)
    print(json.dumps({"real_model":name,"inferred_batches":2,"proof":proof}),flush=True)

if __name__=="__main__":
    main(str(Path(sys.argv[1]).resolve(strict=True)),str(Path(sys.argv[2]).resolve(strict=True)),sys.argv[3])
