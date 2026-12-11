"""Durable replay of a reviewed graph against the same idempotent service DB.

The caller must supply a stable trusted service identity and invocation callback
that transmits the key to the opt-in fullstack request ledger. No generic HTTP
retry is safe. Each node commits separately; this is not graph-wide ACID.
"""
import hashlib
import json
import re
import sqlite3
import uuid
from contextlib import closing
from pathlib import Path
from verified_dependency_graph import compile_graph, execute_graph
from verified_record_flow import record


def canonical(value):return json.dumps(value,sort_keys=True,separators=(',',':'),ensure_ascii=True)


def execute_durable(plan,openapi,approved,records,journal,service_identity,invoke):
    source,_=compile_graph(plan,openapi,approved)
    if type(records) is not list or not 1<=len(records)<=8:raise ValueError('invalid record count')
    records=[record(v,source) for v in records]
    if type(service_identity) is not str or re.fullmatch(r'[a-zA-Z0-9_-]{1,128}',service_identity) is None:raise ValueError('stable service identity required')
    intent=canonical({'plan':plan,'openapi':openapi,'approved':approved,'records':records,'service':service_identity})
    if len(intent.encode())>262144:raise ValueError('intent exceeds bound')
    path=Path(journal)
    if path.is_symlink():raise ValueError('journal link rejected')
    with closing(sqlite3.connect(path,timeout=5)) as db:
        db.execute('PRAGMA synchronous=FULL')
        with db:
            db.execute('BEGIN IMMEDIATE')
            db.execute('CREATE TABLE IF NOT EXISTS graph_replay(id INTEGER PRIMARY KEY CHECK(id=1), run_id TEXT NOT NULL, intent TEXT NOT NULL) STRICT')
            db.execute('INSERT OR IGNORE INTO graph_replay VALUES(1,?,?)',(uuid.uuid4().hex,intent))
            run_id,saved=db.execute('SELECT run_id,intent FROM graph_replay WHERE id=1').fetchone()
            if saved!=intent or re.fullmatch(r'[0-9a-f]{32}',run_id) is None:raise ValueError('journal intent mismatch')
        # Serialize coordinators sharing this journal. Intent is committed before
        # any request. Replay traverses the same graph with cached responses.
        with db:
            db.execute('BEGIN IMMEDIATE')
            ordinal=0
            def call(route,body):
                nonlocal ordinal
                key=hashlib.sha256(canonical([run_id,ordinal,route]).encode()).hexdigest()
                ordinal+=1
                return invoke(route,body,key)
            proof=execute_graph(plan,openapi,approved,records,call)
    return {**proof,'run_id':run_id,'scope':'durable idempotent replay against same trusted service database; not graph-wide ACID'}
