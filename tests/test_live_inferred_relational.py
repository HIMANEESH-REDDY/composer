"""Live local-model schema inference plus independent relational acceptance.

The model receives only a domain requirement, never the expected schema or
behavioral oracle. Requires an explicitly selected, locally installed model.
"""
import json, os, subprocess, sys, tempfile
from pathlib import Path

root=Path(__file__).resolve().parents[1]
infer=Path(sys.argv[1]).resolve()
compiler=Path(sys.argv[2]).resolve()
model=os.environ["COMPOSER_RELATIONAL_MODEL"]
fixtures=[
    ("equipment", "Create a simple CRUD application for equipment and inspection records. Store equipment id (integer) and label (text) in table equipment. In table inspections store id (integer), equipment_id (integer referencing equipment.id), and passed (boolean). No other features.",
     "equipment","label","inspections","equipment_id","passed",True,False),
    ("garden", "Build a CRUD app to manage garden plots and harvest records. Use table plots with integer id and text label. Use table harvests with integer id, integer plot_id referencing plots.id, and integer quantity. No other features.",
     "plots","label","harvests","plot_id","quantity",3,7),
]
passed=0
for name,req,parent,label,child,fk,field,start,end in fixtures:
    with tempfile.TemporaryDirectory(prefix="composer-inference-") as tmp:
        work=Path(tmp); requirement=work/"requirement.txt"; requirement.write_text(req)
        result=subprocess.run([str(infer),model,str(requirement)],capture_output=True,text=True,timeout=180)
        if result.returncode:
            print(name+": inference rejected: "+result.stderr.strip()[:300],flush=True);continue
        try:
            report=json.loads(result.stdout)
            m=report["model"]
            tables=m["schema"]["tables"]
            assert set(tables)=={parent,child},f"tables: expected {sorted([parent,child])}, got {sorted(tables)}"
            assert set(tables[parent]["columns"])=={"id",label},f"parent columns: {sorted(tables[parent]['columns'])}"
            assert set(tables[child]["columns"])=={"id",fk,field},f"child columns: {sorted(tables[child]['columns'])}"
            assert m["foreign_keys"]==[{"table":child,"column":fk,"references":parent}],f"foreign keys: {m['foreign_keys']}"
            a={"id":1,label:"Original"};b={"id":1,label:"Updated"}
            c={"id":2,fk:1,field:start};d={**c,field:end}
            def case(t,op,body,response,status=200):return {"path":f"/api/{t}/{op}","request":body,"status":status,"response":response}
            oracle={"cases":[case(parent,"create",a,a),case(parent,"read",{"id":1},a),case(parent,"update",b,b),
                case(child,"create",c,c),case(child,"read",{"id":2},c),case(child,"update",d,d),
                case(parent,"remove",{"id":1},{"error":"constraint rejected"},409),
                case(child,"remove",{"id":2},{"id":2,"deleted":True}),case(parent,"remove",{"id":1},{"id":1,"deleted":True})],
                "expected_rows":{parent:[],child:[]}}
            mp=work/"model.json";mp.write_text(json.dumps(m));op=work/"oracle.json";op.write_text(json.dumps(oracle))
            verify=subprocess.run([sys.executable,str(root/"scripts/publish_relational.py"),str(compiler),str(mp),str(op),str(work/"published")],capture_output=True,text=True,timeout=60)
            assert verify.returncode==0,verify.stderr
            print(name+": live inference and independent runtime publication PASS",flush=True);passed+=1
        except (AssertionError,KeyError,ValueError) as e:
            print(name+": independent acceptance failed: "+str(e)[:300],flush=True)
print(f"Live inferred relational acceptance {passed}/{len(fixtures)}",flush=True)
raise SystemExit(0 if passed==len(fixtures) else 1)
