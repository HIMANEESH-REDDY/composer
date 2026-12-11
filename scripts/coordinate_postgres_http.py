"""Trusted local HTTP two-phase coordinator for generated PostgreSQL services.
Requires dedicated service identities, authenticated loopback endpoints, an
exclusive journal directory and no competing coordinators outside this journal.
Credentials are not written to the journal. No claim of production readiness.
"""
import argparse
import hashlib
import json
import os
import re
import sqlite3
import urllib.request
import urllib.error
import uuid
from contextlib import closing
from pathlib import Path

def canonical(value):
    return json.dumps(value,sort_keys=True,separators=(",",":"),ensure_ascii=True)
def sha(value):
    return hashlib.sha256(canonical(value).encode()).hexdigest()
def validate(intent,endpoints):
    if type(intent) is not dict or set(intent)!={"participants"} or type(intent["participants"]) is not list or not 2<=len(intent["participants"])<=8:
        raise ValueError("2-8 participants required")
    names=set()
    for p in intent["participants"]:
        if type(p) is not dict or set(p)!={"service","batch"} or type(p["service"]) is not str or not re.fullmatch(r"[a-z][a-z0-9_]{0,47}",p["service"]):
            raise ValueError("invalid participant")
        names.add(p["service"])
        if type(p["batch"]) is not list or not 1<=len(p["batch"])<=16 or len(canonical(p["batch"]).encode())>50000:
            raise ValueError("invalid batch bounds")
    if len(names)!=len(intent["participants"]) or type(endpoints) is not dict or set(endpoints)!=names:raise ValueError("distinct participant identities required")
    ports=set();tokens=set()
    for endpoint in endpoints.values():
        if type(endpoint) is not dict or set(endpoint)!={"port","token"} or type(endpoint["port"]) is not int or not 1<=endpoint["port"]<=65535 or type(endpoint["token"]) is not str or not re.fullmatch(r"[0-9a-f]{64}",endpoint["token"]):
            raise ValueError("invalid endpoint")
        ports.add(endpoint["port"]);tokens.add(endpoint["token"])
    if len(ports)!=len(names) or len(tokens)!=len(names):raise ValueError("distinct ports and credentials required")

def request(endpoint,action,body):
    class NoRedirect(urllib.request.HTTPRedirectHandler):
        def redirect_request(self,*args,**kwargs):return None
    opener=urllib.request.build_opener(urllib.request.ProxyHandler({}),NoRedirect())
    req=urllib.request.Request("http://127.0.0.1:"+str(endpoint["port"])+"/api/transaction/"+action,
        data=canonical(body).encode(),headers={"Content-Type":"application/json","Authorization":"Bearer "+endpoint["token"]},method="POST")
    with opener.open(req,timeout=12) as response:
        raw=response.read(65537)
        if response.status!=200 or len(raw)>65536:raise ValueError("unexpected participant response")
        result=json.loads(raw)
    if type(result) is not dict or set(result)!={"state"} or result["state"] not in ("prepared","committed","absent"):
        raise ValueError("invalid participant state")
    return result["state"]

def execute(intent,endpoints,journal,*,interrupt=None,recovery_only=False):
    validate(intent,endpoints)
    fingerprint=sha(intent)
    path=Path(journal)
    if path.is_symlink():raise ValueError("journal link rejected")
    if recovery_only and not path.is_file():raise ValueError("recovery journal must exist")
    with closing(sqlite3.connect(path.resolve().as_uri()+"?mode=rw",uri=True,timeout=15) if recovery_only else sqlite3.connect(path,timeout=15)) as db:
        db.execute("PRAGMA journal_mode=DELETE")
        db.execute("PRAGMA synchronous=FULL")
        with db:
            db.execute("BEGIN IMMEDIATE")
            if recovery_only:
                if db.execute("SELECT count(*) FROM decision WHERE id=1").fetchone()[0]!=1:raise ValueError("no recorded decision")
                fresh=False
            else:
                db.execute("CREATE TABLE IF NOT EXISTS decision(id INTEGER PRIMARY KEY CHECK(id=1), fingerprint TEXT NOT NULL, intent TEXT NOT NULL, txid TEXT NOT NULL, phase TEXT NOT NULL CHECK(phase IN ('preparing','commit','abort','done_commit','done_abort')))")
                fresh=db.execute("INSERT OR IGNORE INTO decision VALUES(1,?,?,?,'preparing')",(fingerprint,canonical(intent),uuid.uuid4().hex)).rowcount==1
        # Intent has been synced before any remote operation.
        def load():
            record=db.execute("SELECT fingerprint,intent,txid,phase FROM decision WHERE id=1").fetchone()
            if record[:2]!=(fingerprint,canonical(intent)) or not re.fullmatch(r"[0-9a-f]{32}",record[2]):
                raise ValueError("journal intent mismatch")
            return record[2],record[3]
        def send(p,action,txid):
            body={"service":p["service"],"transaction":txid,"digest":sha(p["batch"])}
            if action=="prepare":body["batch"]=p["batch"]
            return request(endpoints[p["service"]],action,body)
        with db:
            db.execute("BEGIN IMMEDIATE")
            txid,phase=load()
            if phase=="preparing":
                # Any interrupted, undecided preparation is aborted, not replayed.
                decision="abort"
                if fresh:
                    try:
                        for index,p in enumerate(intent["participants"]):
                            if send(p,"prepare",txid)!="prepared":raise ValueError("participant did not prepare")
                            if interrupt:interrupt("prepare",index)
                        decision="commit"
                    except Exception:
                        decision="abort"
                db.execute("UPDATE decision SET phase=? WHERE id=1",(decision,))
        # Never perform a participant COMMIT before the commit decision has synced.
        with db:
            db.execute("BEGIN IMMEDIATE")
            txid,phase=load()
            if phase in ("commit","done_commit"):
                for index,p in enumerate(intent["participants"]):
                    if send(p,"commit",txid)!="committed":raise ValueError("commit not confirmed")
                    if interrupt:interrupt("commit",index)
                db.execute("UPDATE decision SET phase='done_commit' WHERE id=1")
                outcome="committed"
            elif phase in ("abort","done_abort"):
                for p in intent["participants"]:
                    if send(p,"abort",txid)!="absent":raise ValueError("abort not confirmed")
                db.execute("UPDATE decision SET phase='done_abort' WHERE id=1")
                outcome="aborted"
            else:raise ValueError("undecided journal")
    return {"transaction":txid,"outcome":outcome,"participants":len(intent["participants"]),"intent_sha256":fingerprint}

def recover(journal,endpoints):
    """Resume the existing durable decision, never prepare a new transaction."""
    path=Path(journal)
    if path.is_symlink() or not path.is_file():raise ValueError("existing journal required")
    with closing(sqlite3.connect(path.resolve().as_uri()+"?mode=ro",uri=True,timeout=15)) as db:
        row=db.execute("SELECT intent,fingerprint FROM decision WHERE id=1").fetchone()
        if row is None or len(row[0])>1048576:raise ValueError("missing or oversized recovery intent")
        intent=json.loads(row[0])
        if sha(intent)!=row[1]:raise ValueError("journal fingerprint mismatch")
    return execute(intent,endpoints,path,recovery_only=True)

if __name__=="__main__":
    parser=argparse.ArgumentParser()
    parser.add_argument("intent");parser.add_argument("journal")
    args=parser.parse_args()
    def read_json(path):
        with open(path,"rb") as f: data=f.read(1048577)
        if len(data)>1048576:raise ValueError("intent file exceeds limit")
        return json.loads(data)
    # Endpoint tokens are passed via environment; no secrets in journal or args.
    endpoints=json.loads(os.environ["COMPOSER_2PC_ENDPOINTS"])
    if args.recover:
        if args.journal is not None:parser.error("recovery takes only a journal path")
        print(json.dumps(recover(args.intent,endpoints)))
    else:
        if args.journal is None:parser.error("intent and journal required")
        print(json.dumps(execute(read_json(args.intent),endpoints,args.journal)))
