"""Positive and negative publication acceptance; expected values withheld from compiler."""
import json
from pathlib import Path
import subprocess
import sys
import tempfile

root=Path(__file__).resolve().parents[1]
binary=Path(sys.argv[1]).resolve()
script=root/"scripts"/"publish_relational.py"
with tempfile.TemporaryDirectory(prefix="composer-publish-test-") as d:
    d=Path(d)
    model=d/"model.json"; oracle=d/"oracle.json"
    model.write_text(json.dumps({"schema":{"tables":{"notes":{"columns":{"id":{"kind":"integer"},"label":{"kind":"text"}},"primary_key":["id"]}}}}))
    def case(op,request,response,status=200):
        return {"path":"/api/notes/"+op,"request":request,"status":status,"response":response}
    a={"id":1,"label":"first"}; b={"id":1,"label":"updated"}
    evidence={"cases":[case("create",a,a),case("read",{"id":1},a),case("update",b,b),
        case("remove",{"id":1},{"id":1,"deleted":True}),case("read",{"id":1},{"error":"record not found"},404),
        case("create",b,b)],"expected_rows":{"notes":[b]}}
    def run(name):
        return subprocess.run([sys.executable,str(script),str(binary),str(model),str(oracle),str(d/name)],capture_output=True,text=True,timeout=60)
    bad=json.loads(json.dumps(evidence));bad["cases"][1]["response"]["label"]="incorrect"
    oracle.write_text(json.dumps(bad))
    assert run("rejected").returncode!=0 and not (d/"rejected").exists()
    oracle.write_text(json.dumps(evidence))
    result=run("published")
    assert result.returncode==0,result.stderr
    ledger=json.loads((d/"published"/"composer-relational-evidence.json").read_text())
    assert ledger["http_cases_passed"]==6 and ledger["independent_database_rows_checked"]
    assert not (d/"published"/"state.sqlite").exists()
    assert run("published").returncode!=0
    print("Atomic relational publication: failed contract rejected, verified bundle published, overwrite rejected PASS")
