"""Bounded durable roll-forward workflow for two local generated CRUD services.

Each step creates a record with an explicit stable integer id. Replay checks
the actual row, never overwrites a conflicting row. The caller owns both
services and must exclude competing writers. This is not distributed ACID,
compensation, or a general-purpose transaction coordinator.
"""
import argparse
import hashlib
import json
import re
import sqlite3
from contextlib import closing
from pathlib import Path
from publish_relational import call, read_json

def canonical(value):
    return json.dumps(value,sort_keys=True,separators=(",",":"),ensure_ascii=True)
def validate(workflow):
    if type(workflow) is not dict or set(workflow)!={"steps"} or type(workflow["steps"]) is not list or len(workflow["steps"])!=2:
        raise ValueError("exactly two ordered service steps required")
    services=set()
    for step in workflow["steps"]:
        if type(step) is not dict or set(step)!={"service","table","record"}:
            raise ValueError("invalid workflow step")
        for k in ("service","table"):
            if type(step[k]) is not str or not re.fullmatch(r"[a-z][a-z0-9_]{0,47}",step[k]):
                raise ValueError("invalid service/table name")
        services.add(step["service"])
        row=step["record"]
        if type(row) is not dict or type(row.get("id")) is not int or not -9007199254740991<=row["id"]<=9007199254740991:
            raise ValueError("stable integer id required")
        if len(row)>16 or any(not re.fullmatch(r"[a-z][a-z0-9_]{0,47}",k) or type(v) not in (str,int,bool) for k,v in row.items()):
            raise ValueError("invalid scalar record")
    if len(services)!=2: raise ValueError("two distinct services required")
    return services

def reconcile(origin,step):
    base="/api/"+step["table"]
    row=step["record"]
    status,observed=call(origin,base+"/read",{"id":row["id"]})
    if status==404:
        status,observed=call(origin,base+"/create",row)
        if status==409:
            status,observed=call(origin,base+"/read",{"id":row["id"]})
    if status!=200 or canonical(observed)!=canonical(row):
        raise ValueError("service record conflict or unavailable")
    # Re-read committed state independently of the create response.
    status,observed=call(origin,base+"/read",{"id":row["id"]})
    if status!=200 or canonical(observed)!=canonical(row):
        raise ValueError("service read-back mismatch")

def execute(workflow,ports,journal,*,interrupt=None):
    if type(workflow) is dict and "nodes" in workflow:
        from relational_service_graph import execute_graph
        return execute_graph(workflow,ports,journal,interrupt=interrupt)
    services=validate(workflow)
    if type(ports) is not dict or set(ports)!=services or len(set(ports.values()))!=2 or any(type(p) is not int or not 1<=p<=65535 for p in ports.values()):
        raise ValueError("two distinct loopback service ports required")
    digest=hashlib.sha256(canonical(workflow).encode()).hexdigest()
    path=Path(journal)
    if path.is_symlink(): raise ValueError("journal link rejected")
    with closing(sqlite3.connect(path,timeout=5)) as db:
        db.execute("PRAGMA journal_mode=DELETE")
        db.execute("PRAGMA synchronous=FULL")
        with db:
            db.execute("BEGIN IMMEDIATE")
            if db.execute("SELECT 1 FROM sqlite_schema WHERE name='graph_intent'").fetchone(): raise ValueError("graph journal cannot be reused for legacy workflow")
            db.execute("CREATE TABLE IF NOT EXISTS workflow (id INTEGER PRIMARY KEY CHECK(id=1), digest TEXT NOT NULL, intent TEXT NOT NULL, completed INTEGER NOT NULL CHECK(completed BETWEEN 0 AND 2))")
            db.execute("INSERT OR IGNORE INTO workflow VALUES(1,?,?,0)",(digest,canonical(workflow)))
        # Serialize coordinators on this journal, including remote operations.
        # A separate durable intent transaction above precedes any service call.
        db.execute("BEGIN IMMEDIATE")
        try:
            saved=db.execute("SELECT digest,intent,completed FROM workflow WHERE id=1").fetchone()
            if saved[:2]!=(digest,canonical(workflow)):
                raise ValueError("journal belongs to different workflow")
            # Reconcile all steps even on replay. A recorded completed step is
            # not permission to recreate a missing record after external deletion.
            prior=saved[2]
            for index,step in enumerate(workflow["steps"]):
                origin="http://127.0.0.1:"+str(ports[step["service"]])
                if index<prior:
                    status,row=call(origin,"/api/"+step["table"]+"/read",{"id":step["record"]["id"]})
                    if status!=200 or canonical(row)!=canonical(step["record"]):
                        raise ValueError("previously completed record changed")
                else:
                    reconcile(origin,step)
                    if interrupt is not None: interrupt(index)
            db.execute("UPDATE workflow SET completed=2 WHERE id=1")
            db.commit()
        except BaseException:
            db.rollback()
            raise
    return {"workflow_sha256":digest,"completed":2,"scope":"two-service idempotent roll-forward; not distributed ACID"}

if __name__=="__main__":
    p=argparse.ArgumentParser()
    p.add_argument("workflow");p.add_argument("ports");p.add_argument("journal")
    a=p.parse_args()
    print(json.dumps(execute(read_json(a.workflow),read_json(a.ports),a.journal)))
