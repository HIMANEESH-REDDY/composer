"""Live handoff checks using generated scalar HTTP/SQLite applications.

Controlled requirements and fixture adapter mappings; no model inference or
upstream discovery is claimed. Independent expected rows never enter the runner.
"""
import hashlib
import json
import queue
import sqlite3
import subprocess
import sys
import tempfile
import threading
import urllib.request
from contextlib import closing
from pathlib import Path
sys.path.insert(0,str(Path(__file__).resolve().parents[1]/"scripts"))
from verified_record_flow import execute_flow

CASES=[
    dict(name="inventory", requirement="""State count as integer.
State active as boolean.
Component replenish.
Accept amount as integer.
Result as integer.
Update count to add(count,amount).
Return add(count,amount).
End.
Component set_active.
Accept enabled as boolean.
Result as boolean.
Update active to enabled.
Return enabled.
End.""",initial={"count":10,"active":False},
         plan={"source":{"units":"integer","flag":"boolean"},"adapted":{"quantity":"integer","status":"boolean"},"operations":[{"operation":"replenish","arguments":{"amount":"quantity"}},{"operation":"set_active","arguments":{"enabled":"status"}}]},
         rows=[{"units":3,"flag":True},{"units":2,"flag":False}],
         adapt=lambda v:{"quantity":v["units"],"status":v["flag"]},
         responses=[{"count":13,"active":False,"result":13},{"count":13,"active":True,"result":True},{"count":15,"active":True,"result":15},{"count":15,"active":False,"result":False}],stored=(15,0),columns="count,active"),
    dict(name="shipment",requirement="""State total as integer.
State label as text.
Component record_weight.
Accept weight as integer.
Result as integer.
Update total to add(total,weight).
Return add(total,weight).
End.
Component relabel.
Accept name as text.
Result as text.
Update label to name.
Return name.
End.""",initial={"total":1,"label":"initial"},
         plan={"source":{"grams":"integer","tag":"string"},"adapted":{"mass":"integer","description":"string"},"operations":[{"operation":"record_weight","arguments":{"weight":"mass"}},{"operation":"relabel","arguments":{"name":"description"}}]},
         rows=[{"grams":4,"tag":"east"},{"grams":9,"tag":"west"}],
         adapt=lambda v:{"mass":v["grams"],"description":v["tag"]},
         responses=[{"total":5,"label":"initial","result":5},{"total":5,"label":"east","result":"east"},{"total":14,"label":"east","result":14},{"total":14,"label":"west","result":"west"}],stored=(14,"west"),columns="total,label")]

class NoRedirect(urllib.request.HTTPRedirectHandler):
    def redirect_request(self,*args,**kwargs):return None


def main():
    exe=Path(sys.argv[1]).resolve(strict=True)
    print("CLI_SHA256",hashlib.sha256(exe.read_bytes()).hexdigest(),flush=True)
    for f in CASES:
        with tempfile.TemporaryDirectory(prefix="composer-record-flow-") as tmp:
            root=Path(tmp);req=root/"requirement.txt";initial=root/"initial.json"
            req.write_text(f["requirement"],encoding="utf-8");initial.write_text(json.dumps(f["initial"]),encoding="utf-8")
            draft=json.loads(subprocess.check_output([str(exe),str(req),str(initial)],timeout=30))
            assert draft["independently_verified"] is False and draft["execution_authorized"] is False
            assert set(draft["files"])=={"server.py","client.mts","schema.sql","schema.json","openapi.json","component_0.py","component_1.py"}
            for n,src in draft["files"].items():(root/n).write_text(src,encoding="utf-8")
            catalog=json.loads(draft["files"]["openapi.json"]);db=root/"state.sqlite"
            with open(root/"stderr.log","w",encoding="utf-8") as err:
                child=subprocess.Popen([sys.executable,"-B",str(root/"server.py"),"--database",str(db)],cwd=root,stdout=subprocess.PIPE,stderr=err,text=True)
                q=queue.Queue();threading.Thread(target=lambda:q.put(child.stdout.readline()),daemon=True).start()
                try:
                    port=int(q.get(timeout=15));assert 1<=port<=65535
                    opener=urllib.request.build_opener(urllib.request.ProxyHandler({}),NoRedirect())
                    calls=[]
                    def invoke(path,payload):
                        calls.append(path)
                        req=urllib.request.Request(f"http://127.0.0.1:{port}"+path,data=json.dumps(payload).encode(),headers={"Content-Type":"application/json"},method="POST")
                        with opener.open(req,timeout=5) as r:
                            assert r.status==200
                            raw=r.read(65537);assert len(raw)<=65536
                            return json.loads(raw)
                    def bad_adapter(v):
                        out=f["adapt"](v)
                        if v==f["rows"][-1]:out[next(iter(out))]=None
                        return out
                    try:execute_flow(f["plan"],catalog,f["rows"],bad_adapter,invoke)
                    except ValueError:pass
                    else:raise AssertionError("invalid late adapter accepted")
                    assert not calls
                    proof=execute_flow(f["plan"],catalog,f["rows"],f["adapt"],invoke)
                    assert proof["independently_verified"] is False
                    assert [x["response"] for x in proof["trace"]]==f["responses"]
                finally:
                    if child.poll() is None:child.terminate();child.wait(timeout=10)
                    child.stdout.close()
            with closing(sqlite3.connect(db)) as conn:
                assert conn.execute("SELECT "+f["columns"]+" FROM application_state").fetchall()==[f["stored"]]
            print(f["name"]+": invalid adapter rejected before calls, four live HTTP assertions and independent SQLite row PASS",flush=True)
    print("LIVE RECORD FLOW 2/2",flush=True)
if __name__=="__main__":main()
