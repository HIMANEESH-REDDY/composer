"""Held-out natural-language business rules; expectations never sent to the model."""
import json,os,subprocess,sys,tempfile
from pathlib import Path
root=Path(__file__).resolve().parents[1]
infer,compiler=[str(Path(x).resolve()) for x in sys.argv[1:3]]
model=sys.argv[3]
control="--compiler-control" in sys.argv[4:]
# Independent positive control schemas are used only in explicit control mode.
# They are never passed to the inference process or counted as model successes.
controls={
    "metering":["ge(reading,0)","le(reading,limit_value)"],
    "training":["gt(capacity,0)","ge(attendees,0)","le(attendees,capacity)"],
    "archive":["ge(retention_days,7)","lt(retention_days,366)"],
    "inspection":["ge(score,0)","or(not(approved),ge(score,80))"],
    "routing":["or(eq(priority,1),eq(priority,3))"],
}
fixtures=[
 ("metering","Build a CRUD application for water meters. Table meters contains integer id, integer reading, and integer limit_value. Reading must be nonnegative and must not exceed limit_value. No other features.",
 "meters",{"id":1,"reading":2,"limit_value":10},{"id":1,"reading":5,"limit_value":10},
 [{"id":1,"reading":-1,"limit_value":10},{"id":1,"reading":11,"limit_value":10}]),
 ("training","Build a CRUD application for training sessions. Table sessions contains integer id, integer capacity, and integer attendees. Capacity must be greater than zero. Attendees must be nonnegative and cannot exceed capacity. No other features.",
 "sessions",{"id":1,"capacity":8,"attendees":2},{"id":1,"capacity":8,"attendees":8},
 [{"id":1,"capacity":0,"attendees":0},{"id":1,"capacity":8,"attendees":-1},{"id":1,"capacity":8,"attendees":9}]),
 ("archive","Build a CRUD application for archive policies. Table policies contains integer id and integer retention_days. Retention must be at least seven days (7) and strictly less than 366 days. No other features.",
 "policies",{"id":1,"retention_days":7},{"id":1,"retention_days":365},
 [{"id":1,"retention_days":6},{"id":1,"retention_days":366}]),
 ("inspection","Build a CRUD application for inspections. Table inspections contains integer id, integer score and boolean approved. Score must never be negative. If approved is true, score must be at least 80; unapproved inspections may have lower scores. No other features.",
 "inspections",{"id":1,"score":0,"approved":False},{"id":1,"score":80,"approved":True},
 [{"id":1,"score":-1,"approved":False},{"id":1,"score":79,"approved":True}]),
 ("routing","Build a CRUD application for routing policies. Table routes contains integer id and integer priority. Priority must equal either 1 or 3; all other values are invalid. No other features.",
 "routes",{"id":1,"priority":1},{"id":1,"priority":3},
 [{"id":1,"priority":0},{"id":1,"priority":2},{"id":1,"priority":4}])
]
passed=0
for name,req,table,initial,updated,invalid in fixtures:
    with tempfile.TemporaryDirectory(prefix="composer-rule-inference-") as tmp:
        work=Path(tmp);rp=work/"requirement.txt";rp.write_text(req,encoding="utf-8")
        try:
            if control:
                m={"schema":{"tables":{table:{"columns":{key:{"kind":"boolean" if type(value) is bool else "integer"} for key,value in initial.items()},"primary_key":["id"]}}},"row_rules":{table:controls[name]}}
            else:
                run=subprocess.run([infer,model,str(rp)],capture_output=True,text=True,timeout=240)
                if run.returncode:
                    print(name+": inference rejected: "+run.stderr[-600:],flush=True);continue
                result=json.loads(run.stdout);m=result["model"]
            assert set(m["schema"]["tables"])=={table},"table mismatch"
            assert set(m["schema"]["tables"][table]["columns"])==set(initial),"column mismatch"
            assert m.get("row_rules",{}).get(table),"no inferred business rules"
            def case(op,body,response,status=200):
                return {"path":f"/api/{table}/{op}","request":body,"status":status,"response":response}
            cases=[case("create",initial,initial),case("read",{"id":1},initial)]
            for row in invalid:
                cases.extend([case("update",row,{"error":"constraint rejected"},409),case("read",{"id":1},initial)])
                cases.append(case("create",{**row,"id":2},{"error":"constraint rejected"},409))
            cases.extend([case("update",updated,updated),case("remove",{"id":1},{"id":1,"deleted":True}),case("create",updated,updated)])
            mp=work/"model.json";mp.write_text(json.dumps(m),encoding="utf-8")
            op=work/"oracle.json";op.write_text(json.dumps({"cases":cases,"expected_rows":{table:[updated]}}),encoding="utf-8")
            dest=work/"published"
            proof=subprocess.run([sys.executable,str(root/"scripts/publish_relational.py"),compiler,str(mp),str(op),str(dest)],capture_output=True,text=True,timeout=90)
            assert proof.returncode==0,proof.stderr[-1000:]
            assert (dest/"composer-relational-evidence.json").is_file()
            # Negative control: weakening all row rules must be detected by
            # the unchanged independent oracle and leave no published bundle.
            if control:
                weak={**m,"row_rules":{}}
                weak_path=work/"weakened-model.json"
                weak_path.write_text(json.dumps(weak),encoding="utf-8")
                refused=work/"refused"
                rejection=subprocess.run([sys.executable,str(root/"scripts/publish_relational.py"),compiler,str(weak_path),str(op),str(refused)],capture_output=True,text=True,timeout=90)
                assert rejection.returncode!=0 and "independent HTTP case 3 failed" in rejection.stderr,rejection.stderr[-1000:]
                assert not refused.exists(),"incorrect rules were published"
                # Every individual requirement must have an independent witness.
                # Removing one rule at a time must also fail publication.
                for idx in range(len(controls[name])):
                    remaining=controls[name][:idx]+controls[name][idx+1:]
                    mutant={**m,"row_rules":{table:remaining} if remaining else {}}
                    mutant_path=work/f"mutant-{idx}.json"
                    mutant_path.write_text(json.dumps(mutant),encoding="utf-8")
                    mutant_dest=work/f"mutant-{idx}"
                    rejected=subprocess.run([sys.executable,str(root/"scripts/publish_relational.py"),compiler,str(mutant_path),str(op),str(mutant_dest)],capture_output=True,text=True,timeout=90)
                    assert rejected.returncode!=0 and "independent HTTP case" in rejected.stderr,rejected.stderr[-1000:]
                    assert not mutant_dest.exists(),"partially weakened rules were published"
            print(json.dumps({"domain":name,"mode":"compiler_control" if control else "live_model","passed":True,"rules":m["row_rules"],"cases":len(cases),"negative_control":control}),flush=True);passed+=1
        except (AssertionError,KeyError,ValueError,subprocess.TimeoutExpired) as e:
            print(name+": failed: "+str(e),flush=True)
print(f"{'Compiler control' if control else 'Live business-rule inference'} {passed}/{len(fixtures)}",flush=True)
raise SystemExit(0 if passed==len(fixtures) else 1)
