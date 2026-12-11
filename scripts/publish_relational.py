"""Verify a compiler-generated relational bundle and publish it by Windows rename.

The compiler never sees the independent acceptance contract. Local compiler and
Python interpreter are trusted. Generated code is the fixed Composer template.
No production database, arbitrary SQL, or external network is used.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import queue
import re
import sqlite3
import subprocess
import sys
import tempfile
import threading
import time
import urllib.error
import urllib.request
from contextlib import closing

FILES={"server.py","schema.sql","schema.json","client.mts","openapi.json","index.html","ui.js"}
def read_json(path,limit=1048576):
    with open(path,"rb") as f:
        data=f.read(limit+1)
    if len(data)>limit: raise ValueError("JSON input exceeds limit")
    return json.loads(data)
def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()
def call(origin,path,body):
    if not re.fullmatch(r"/api/[a-z][a-z0-9_]*/[a-z][a-z0-9_]*",path):
        raise ValueError("invalid route")
    req=urllib.request.Request(origin+path,data=json.dumps(body).encode(),headers={"Content-Type":"application/json"},method="POST")
    # Do not use system proxy settings or follow redirects.
    class NoRedirect(urllib.request.HTTPRedirectHandler):
        def redirect_request(self,*args,**kwargs): return None
    opener=urllib.request.build_opener(urllib.request.ProxyHandler({}),NoRedirect())
    try:
        response=opener.open(req,timeout=5)
    except urllib.error.HTTPError as exc:
        response=exc
    with response:
        raw=response.read(1048577)
        if len(raw)>1048576: raise ValueError("response too large")
        return response.code,json.loads(raw)

def verify(stage,model,oracle,tuning=None,profile=False):
    if set(oracle)!={"cases","expected_rows"} or not isinstance(oracle["cases"],list) or not 1<=len(oracle["cases"])<=128:
        raise ValueError("invalid independent acceptance contract")
    tables=model["schema"]["tables"]
    if set(oracle["expected_rows"])!=set(tables): raise ValueError("oracle must cover every table")
    required={f"/api/{t}/{op}" for t in tables for op in ("create","read","update","remove")}
    rules=model.get("business_rules",[])
    denied={f"/api/{r['table']}/remove" for r in rules if r["kind"]=="state_transition" and not r["allow_delete"]}
    required-=denied
    covered=set();rejected=set();latencies=[]
    if rules: required.add("/api/transaction/batch")
    with tempfile.TemporaryDirectory(prefix="composer-relational-proof-") as work:
        database=Path(work)/"state.sqlite"
        with open(Path(work)/"stderr.log","w",encoding="utf-8") as err:
            child=subprocess.Popen([sys.executable,"-B",str(stage/"server.py"),"--database",str(database)]+(["--tuning",tuning] if tuning else []),stdout=subprocess.PIPE,stderr=err,text=True)
            try:
                ready=queue.Queue(maxsize=1)
                threading.Thread(target=lambda:ready.put(child.stdout.readline()),daemon=True).start()
                port=int(ready.get(timeout=15))
                if not 1<=port<=65535: raise ValueError("invalid server port")
                origin=f"http://127.0.0.1:{port}"
                for i,case in enumerate(oracle["cases"]):
                    if set(case)!={"path","request","status","response"} or type(case["status"]) is not int:
                        raise ValueError("invalid case")
                    start=time.perf_counter_ns()
                    observed=call(origin,case["path"],case["request"])
                    latencies.append(time.perf_counter_ns()-start)
                    if observed[0]!=case["status"] or json.dumps(observed[1],sort_keys=True)!=json.dumps(case["response"],sort_keys=True):
                        raise ValueError(f"independent HTTP case {i+1} failed")
                    if case["status"]==200: covered.add(case["path"])
                    if case["status"]==409: rejected.add(case["path"])
                if not required<=covered or not denied<=rejected:
                    raise ValueError("oracle must exercise permitted CRUD routes and rejected forbidden deletes")
                if rules and "/api/transaction/batch" not in rejected:
                    raise ValueError("oracle must exercise rejected atomic batch")
                child.terminate()
                child.wait(timeout=10)
                with closing(sqlite3.connect(database)) as db:
                    db.row_factory=sqlite3.Row
                    actual_tables={r[0] for r in db.execute("SELECT name FROM sqlite_schema WHERE type='table' AND name NOT LIKE 'sqlite_%'")}
                    if actual_tables!=set(tables): raise ValueError("unexpected database tables")
                    for name in sorted(tables):
                        if not re.fullmatch(r"[a-z][a-z0-9_]*",name): raise ValueError("invalid table")
                        actual=[dict(row) for row in db.execute(f'SELECT * FROM "{name}" ORDER BY id')]
                        for row in actual:
                            for col, definition in tables[name]["columns"].items():
                                if definition["kind"]=="boolean":
                                    if type(row[col]) is not int or row[col] not in (0,1):
                                        raise ValueError("invalid stored boolean")
                                    row[col]=bool(row[col])
                        if json.dumps(actual,sort_keys=True)!=json.dumps(oracle["expected_rows"][name],sort_keys=True): raise ValueError(f"independent row mismatch: {name}")
                    if db.execute("PRAGMA foreign_key_check").fetchone(): raise ValueError("foreign key violation")
            finally:
                if child.poll() is None:
                    child.kill()
                    child.wait(timeout=10)
                child.stdout.close()
    proof={"http_cases_passed":len(oracle["cases"]),"all_crud_routes_exercised":True,"independent_database_rows_checked":True}
    if profile:proof["request_ns"]=latencies;proof["batch_ns"]=sum(latencies)
    return proof

def publish(binary,model_path,oracle_path,destination):
    if os.name!="nt": raise ValueError("Windows no-replacement directory rename is required")
    destination=Path(destination)
    if not destination.is_absolute(): raise ValueError("absolute destination required")
    destination=destination.parent.resolve(strict=True)/destination.name
    if os.path.lexists(destination): raise FileExistsError("destination already exists")
    model_hash=digest(Path(model_path))
    oracle_hash=digest(Path(oracle_path))
    model=read_json(model_path)
    oracle=read_json(oracle_path)
    raw=subprocess.check_output([str(Path(binary).resolve(strict=True)),str(Path(model_path).resolve(strict=True))],timeout=30)
    if len(raw)>4194304: raise ValueError("draft too large")
    draft=json.loads(raw)
    if draft.get("independently_verified") is not False or set(draft["files"])!=FILES: raise ValueError("unexpected draft")
    with tempfile.TemporaryDirectory(prefix=".composer-relational-",dir=destination.parent) as scratch:
        stage=Path(scratch)/"bundle"
        stage.mkdir()
        for name,source in draft["files"].items():
            (stage/name).write_text(source,encoding="utf-8")
        hashes={name:digest(stage/name) for name in sorted(FILES)}
        proof=verify(stage,model,oracle)
        if {p.name for p in stage.iterdir()}!=FILES or hashes!={name:digest(stage/name) for name in sorted(FILES)}:
            raise ValueError("generated source changed during verification")
        if model_hash!=digest(Path(model_path)) or oracle_hash!=digest(Path(oracle_path)): raise ValueError("input changed during verification")
        (stage/"composer-relational-evidence.json").write_text(json.dumps({
            **proof,"scope":"bounded loopback relational HTTP acceptance, not production readiness",
            "source_sha256":hashes,"model_sha256":model_hash,
            "acceptance_sha256":oracle_hash
        },indent=2),encoding="utf-8")
        os.rename(stage,destination)  # Windows refuses an existing destination.
    return proof

if __name__=="__main__":
    parser=argparse.ArgumentParser()
    for arg in ("binary","model","oracle","destination"): parser.add_argument(arg)
    a=parser.parse_args()
    print(json.dumps(publish(a.binary,a.model,a.oracle,a.destination)))
