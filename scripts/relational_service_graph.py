"""Bounded dependency-graph extension of Composer's existing relational coordinator.

Each node creates one stable record in a reviewed loopback service. Durable
per-node checkpoints permit replay after a coordinator crash. Not distributed
ACID: partial effects are visible, no compensation, trusted port mappings,
and no external writers during execution.
"""
import hashlib
import re
import sqlite3
from contextlib import closing
from pathlib import Path

def compile_graph(workflow):
    if type(workflow) is not dict or set(workflow)!={"nodes"} or type(workflow["nodes"]) is not list or not 2<=len(workflow["nodes"])<=32:
        raise ValueError("graph requires 2-32 nodes")
    def name(value):
        return type(value) is str and re.fullmatch(r"[a-z][a-z0-9_]{0,47}",value) is not None
    nodes={}
    records=set()
    services=set()
    for node in workflow["nodes"]:
        if type(node) is not dict or set(node)!={"id","depends_on","service","table","record"}:
            raise ValueError("invalid node fields")
        if not all(name(node[k]) for k in ("id","service","table")) or node["id"] in nodes:
            raise ValueError("invalid or duplicate node")
        deps=node["depends_on"]
        if type(deps) is not list or not all(name(x) for x in deps) or len(set(deps))!=len(deps):
            raise ValueError("invalid dependencies")
        row=node["record"]
        if type(row) is not dict or not 1<=len(row)<=16 or type(row.get("id")) is not int:
            raise ValueError("stable integer id required")
        for k,v in row.items():
            if not name(k) or type(v) not in (str,int,bool):
                raise ValueError("invalid scalar record")
            if type(v) is int and not -9007199254740991<=v<=9007199254740991:
                raise ValueError("integer out of bounds")
            if type(v) is str and len(v.encode("utf-8"))>256:
                raise ValueError("text out of bounds")
        target=(node["service"],node["table"],row["id"])
        if target in records: raise ValueError("duplicate record target")
        records.add(target);services.add(node["service"]);nodes[node["id"]]=node
    if not 2<=len(services)<=8: raise ValueError("graph requires 2-8 services")
    if any(not set(n["depends_on"])<=set(nodes) for n in nodes.values()):
        raise ValueError("missing dependency")
    order=[]; done=set()
    while len(done)<len(nodes):
        ready=sorted(k for k,n in nodes.items() if k not in done and set(n["depends_on"])<=done)
        if not ready: raise ValueError("dependency cycle")
        for k in ready: order.append(k);done.add(k)
    return nodes,order,services

def execute_graph(workflow,ports,journal,*,interrupt=None):
    # Reuse the original coordinator's HTTP transport and read-back semantics.
    from coordinate_relational import canonical,reconcile,call
    nodes,order,services=compile_graph(workflow)
    if type(ports) is not dict or set(ports)!=services or any(type(p) is not int or not 1<=p<=65535 for p in ports.values()) or len(set(ports.values()))!=len(ports):
        raise ValueError("distinct loopback ports required")
    intent=canonical(workflow);digest=hashlib.sha256(intent.encode()).hexdigest()
    path=Path(journal)
    if path.is_symlink():raise ValueError("journal link rejected")
    with closing(sqlite3.connect(path,timeout=5)) as db:
        db.execute("PRAGMA journal_mode=DELETE")
        db.execute("PRAGMA synchronous=FULL")
        db.execute("PRAGMA foreign_keys=ON")
        with db:
            db.execute("BEGIN IMMEDIATE")
            if db.execute("SELECT 1 FROM sqlite_schema WHERE name='workflow'").fetchone():
                raise ValueError("legacy journal cannot be reused for graph")
            db.execute("CREATE TABLE IF NOT EXISTS graph_intent(id INTEGER PRIMARY KEY CHECK(id=1),digest TEXT NOT NULL,intent TEXT NOT NULL)")
            db.execute("CREATE TABLE IF NOT EXISTS graph_done(node TEXT PRIMARY KEY)")
            db.execute("INSERT OR IGNORE INTO graph_intent VALUES(1,?,?)",(digest,intent))
            if db.execute("SELECT digest,intent FROM graph_intent WHERE id=1").fetchone()!=(digest,intent):
                raise ValueError("journal belongs to different graph")
        # Each node is serialized by the journal's write lock. The next node
        # never starts until the previous node's completion is durable.
        for index,k in enumerate(order):
            node=nodes[k]
            with db:
                db.execute("BEGIN IMMEDIATE")
                done={r[0] for r in db.execute("SELECT node FROM graph_done")}
                if not done<=set(nodes) or any(not set(nodes[n]["depends_on"])<=done for n in done):
                    raise ValueError("invalid checkpoint dependency state")
                if not set(node["depends_on"])<=done:raise ValueError("dependency not completed")
                origin="http://127.0.0.1:"+str(ports[node["service"]])
                if k in done:
                    status,row=call(origin,"/api/"+node["table"]+"/read",{"id":node["record"]["id"]})
                    if status!=200 or canonical(row)!=canonical(node["record"]):
                        raise ValueError("completed record changed")
                else:
                    reconcile(origin,node)
                    if interrupt is not None:interrupt(index)
                    db.execute("INSERT INTO graph_done VALUES(?)",(k,))
        if db.execute("SELECT count(*) FROM graph_done").fetchone()!=(len(nodes),):
            raise ValueError("incomplete graph")
    return {"workflow_sha256":digest,"completed":len(nodes),"order":order,"scope":"bounded dependency graph roll-forward; not distributed ACID"}
