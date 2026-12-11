"""Independent acceptance for typed row-level business constraints."""
import json,subprocess,sys,tempfile,sqlite3,queue,threading
from pathlib import Path
from contextlib import closing
sys.path.insert(0,str(Path(__file__).resolve().parents[1]/"scripts"))
from publish_relational import call
binary=Path(sys.argv[1]).resolve()
model={"schema":{"tables":{"inventory":{"columns":{k:{"kind":t} for k,t in
    {"id":"integer","stock":"integer","reserved":"integer","active":"boolean"}.items()},"primary_key":["id"]}}},
    "row_rules":{"inventory":["ge(stock,0)","and(ge(reserved,0),le(reserved,stock))","or(active,eq(reserved,0))"]}}
with tempfile.TemporaryDirectory(prefix="composer-business-rule-") as d:
    root=Path(d);mp=root/"model.json"
    mp.write_text(json.dumps(model),encoding="utf-8")
    draft=json.loads(subprocess.check_output([str(binary),str(mp)],timeout=30))
    for n,s in draft["files"].items():(root/n).write_text(s,encoding="utf-8")
    db=root/"data.sqlite"
    p=subprocess.Popen([sys.executable,str(root/"server.py"),"--database",str(db)],stdout=subprocess.PIPE,stderr=subprocess.PIPE,text=True)
    q=queue.Queue();threading.Thread(target=lambda:q.put(p.stdout.readline()),daemon=True).start()
    try:
        origin="http://127.0.0.1:"+str(int(q.get(timeout=20)))
        create="/api/inventory/create";update="/api/inventory/update";read="/api/inventory/read"
        row={"id":1,"stock":10,"reserved":3,"active":True}
        assert call(origin,create,row)==(200,row)
        for bad in ({**row,"stock":-1},{**row,"reserved":11},{**row,"active":False}):
            assert call(origin,update,bad)==(409,{"error":"constraint rejected"})
            assert call(origin,read,{"id":1})==(200,row)
        good={**row,"reserved":0,"active":False}
        assert call(origin,update,good)==(200,good)
        with closing(sqlite3.connect(db)) as conn:
            try:conn.execute("UPDATE inventory SET reserved=1 WHERE id=1")
            except sqlite3.IntegrityError:conn.rollback()
            else:raise AssertionError("direct SQL bypassed rule")
            assert conn.execute("SELECT stock,reserved,active FROM inventory").fetchall()==[(10,0,0)]
        print("Inventory row business rules: valid operation, three invalid transitions, direct DB enforcement PASS")
    finally:
        p.terminate();p.wait(timeout=10);p.stdout.close();p.stderr.close()
    for invalid in ("add(stock,reserved)","eq(unknown,1)","gt(add(stock,1),reserved)"):
        model["row_rules"]["inventory"]=[invalid];mp.write_text(json.dumps(model),encoding="utf-8")
        assert subprocess.run([str(binary),str(mp)],capture_output=True,timeout=20).returncode!=0
    print("Invalid types, unknown fields and unsupported arithmetic rejected PASS")
