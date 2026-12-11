"""Fixed independent verifier; no oracle data is sent to the inference model."""
import json, queue, re, sqlite3, subprocess, sys, tempfile, threading, urllib.request, urllib.error
from contextlib import closing
from pathlib import Path

def run(stage, oracle):
    if set(oracle)!={"cases","restart_cases","expected_state"}:
        raise ValueError("invalid acceptance fields")
    cases,rest=oracle["cases"],oracle["restart_cases"]
    if not isinstance(cases,list) or not isinstance(rest,list) or not 1<=len(cases)<=64 or not 1<=len(rest)<=16:
        raise ValueError("invalid acceptance case count")
    paths=set(json.loads((stage/"openapi.json").read_text(encoding="utf-8"))["paths"])
    expected=oracle["expected_state"]
    if not isinstance(expected,dict) or not expected or "composer_id" in expected:
        raise ValueError("invalid expected state")
    class NoRedirect(urllib.request.HTTPRedirectHandler):
        def redirect_request(self,*args,**kwargs): return None
    opener=urllib.request.build_opener(urllib.request.ProxyHandler({}),NoRedirect())
    covered=set()
    with tempfile.TemporaryDirectory(prefix="composer-scalar-acceptance-") as tmp:
        db=Path(tmp)/"state.sqlite"
        def check(batch):
            child=subprocess.Popen([sys.executable,"-B",str(stage/"server.py"),"--database",str(db)],cwd=tmp,stdout=subprocess.PIPE,stderr=subprocess.DEVNULL,text=True)
            try:
                ready=queue.Queue(maxsize=1)
                threading.Thread(target=lambda:ready.put(child.stdout.readline()),daemon=True).start()
                port=int(ready.get(timeout=15))
                for i,c in enumerate(batch):
                    if set(c)!={"path","request","status","response"} or c["path"] not in paths or not re.fullmatch(r"/api/[a-z][a-z0-9_]*",c["path"]) or type(c["status"]) is not int:
                        raise ValueError("invalid acceptance case")
                    req=urllib.request.Request(f"http://127.0.0.1:{port}"+c["path"],data=json.dumps(c["request"]).encode(),headers={"Content-Type":"application/json"},method="POST")
                    try: response=opener.open(req,timeout=5)
                    except urllib.error.HTTPError as exc: response=exc
                    with response:
                        raw=response.read(1048577)
                        if len(raw)>1048576 or response.code!=c["status"] or json.dumps(json.loads(raw),sort_keys=True)!=json.dumps(c["response"],sort_keys=True):
                            raise ValueError(f"independent HTTP case {i+1} failed")
                    if c["status"]==200: covered.add(c["path"])
            finally:
                if child.poll() is None: child.terminate()
                try: child.wait(timeout=5)
                except subprocess.TimeoutExpired: child.kill(); child.wait(timeout=5)
                child.stdout.close()
        def check_db():
            with closing(sqlite3.connect(db)) as conn:
                conn.row_factory=sqlite3.Row
                rows=[dict(r) for r in conn.execute("SELECT * FROM application_state")]
                if len(rows)!=1 or rows[0].pop("composer_id",None)!=1:
                    raise ValueError("unexpected singleton state")
                for k,v in expected.items():
                    if type(v) is bool and rows[0].get(k) in (0,1): rows[0][k]=bool(rows[0][k])
                if json.dumps(rows[0],sort_keys=True)!=json.dumps(expected,sort_keys=True):
                    raise ValueError("independent state mismatch")
        check(cases);check_db();check(rest);check_db()
    if covered!=paths: raise ValueError("not every generated operation has successful independent coverage")
    return {"http_cases":len(cases)+len(rest),"all_operations_exercised":True,"database_verified":True,"restart_verified":True}
print(json.dumps(run(Path(sys.argv[1]),json.load(sys.stdin))))
