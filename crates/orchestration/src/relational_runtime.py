# Fixed loopback CRUD runtime; no arbitrary SQL or external connections.
import argparse
import json
import sqlite3
from pathlib import Path
from http.server import BaseHTTPRequestHandler, HTTPServer
from contextlib import closing
from collections import OrderedDict
import time

ROOT=Path(__file__).resolve().parent
SAFE=9007199254740991
def ident(s):
    if not s or not s.isascii() or not s[0].islower() or not all(c.islower() or c.isdigit() or c=="_" for c in s):
        raise ValueError("identifier")
    return '"'+s+'"'
def valid(v,t):
    return (t=="integer" and type(v) is int and -SAFE<=v<=SAFE) or (t=="text" and type(v) is str and len(v.encode("utf-8"))<=256) or (t=="boolean" and type(v) is bool)
def check(v,shape):
    if type(v) is not dict or set(v)!=set(shape) or not all(valid(v[k],t) for k,t in shape.items()):
        raise ValueError("invalid fields")
def unique(pairs):
    out={}
    for k,v in pairs:
        if k in out: raise ValueError("duplicate field")
        out[k]=v
    return out
def connect(path):
    db=sqlite3.connect(path,timeout=5)
    db.row_factory=sqlite3.Row
    db.execute("PRAGMA foreign_keys=ON")
    return db
def catalog(db):
    tables={r[1]:(r[2],r[5]) for r in db.execute("PRAGMA main.table_list") if not r[1].startswith("sqlite_")}
    if tables!={n:("table",1) for n in CONFIG["schema"]["tables"]}: raise ValueError("table drift")
    for n,t in CONFIG["schema"]["tables"].items():
        actual={r[1]:(r[2],r[3],r[5],r[6]) for r in db.execute("PRAGMA main.table_xinfo("+ident(n)+")")}
        types={"integer":"INTEGER","boolean":"INTEGER","text":"TEXT"}
        expected={k:(types[c["kind"]],1,int(k=="id"),0) for k,c in t["columns"].items()}
        if actual!=expected: raise ValueError("column drift")
        actual_fk={(r[3],r[2],r[4],r[6]) for r in db.execute("PRAGMA main.foreign_key_list("+ident(n)+")")}
        expected_fk={(f["column"],f["references"],"id","RESTRICT") for f in CONFIG["foreign_keys"] if f["table"]==n}
        if actual_fk!=expected_fk: raise ValueError("foreign key drift")
    observed_triggers={r[0]:r[1] for r in db.execute("SELECT name,sql FROM sqlite_schema WHERE type='trigger'")}
    if observed_triggers!=CONFIG.get("business_triggers",{}): raise ValueError("business trigger drift")
    if db.execute("PRAGMA foreign_key_check").fetchone(): raise ValueError("foreign key violation")
# Fixed opt-in candidate. No caller-provided SQL, no changes to existing files.
TUNING_DEFAULT="baseline"
TUNING_INDEXES=None
def index_candidates():
    pairs=sorted({(r["table"],r["filter"]) for r in CONFIG["routes"].values()
                  if r.get("query") and r.get("filter") not in (None,"id")})
    if TUNING_INDEXES is None:return pairs[:16]
    selected=[tuple(p) for p in TUNING_INDEXES]
    if len(selected)>16 or len(set(selected))!=len(selected) or any(p not in pairs for p in selected):raise ValueError("invalid index plan")
    return selected
def initialize(path,tuning="baseline"):
    new=not path.exists()
    with closing(connect(path)) as db, db:
        if new:
            db.executescript(CONFIG["ddl"])
            if tuning=="indexed_cache":
                for i,(table,column) in enumerate(index_candidates()):
                    db.execute("CREATE INDEX "+ident("composer_idx_"+str(i))+" ON "+ident(table)+"("+ident(column)+")")
        catalog(db)

def perform_query(db,route,data):
    limit,offset=data["limit"],data["offset"]
    if not 1<=limit<=100 or not 0<=offset<=1000000:
        raise ValueError("pagination bounds")
    table=ident(route["table"])
    sql="SELECT t.*"
    join=route.get("join")
    if join:
        for col in CONFIG["schema"]["tables"][join["parent"]]["columns"]:
            sql+=", p."+ident(col)+" AS "+ident(join.get("aliases",{}).get(col,"parent_"+col))
    sql+=" FROM "+table+" AS t"
    if join:
        sql+=" JOIN "+ident(join["parent"])+" AS p ON t."+ident(join["column"])+"=p.id"
    args=[]
    if route.get("filter") is not None:
        sql+=" WHERE t."+ident(route["filter"])+"=?"
        args.append(data["match_value"])
    sql+=" ORDER BY t.id LIMIT ? OFFSET ?"
    results=[]
    for row in db.execute(sql,args+[limit,offset]):
        result=dict(row)
        for field in route.get("computed_fields",[]):
            left=result[field["left"]]
            right=result[field["right"]]
            if type(left) is not int or type(right) is not int or not -SAFE<=left<=SAFE or not -SAFE<=right<=SAFE:
                raise ValueError("invalid projection operands")
            operation=field["operation"]
            if operation=="add": value=left+right
            elif operation=="subtract": value=left-right
            elif operation=="multiply": value=left*right
            else: raise ValueError("invalid projection operation")
            if not -SAFE<=value<=SAFE: raise ValueError("projection exceeds safe integer range")
            result[field["name"]]=value
        for key,kind in route["response"].items():
            if kind=="boolean":
                if result[key] not in (0,1): raise ValueError("invalid stored boolean")
                result[key]=bool(result[key])
        check(result,route["response"])
        results.append(result)
    return results


def perform(db,route,data):
    if route.get("query"): return perform_query(db,route,data)
    table=ident(route["table"])
    op=route["operation"]
    names=list(route["request"])
    if op=="create":
        db.execute("INSERT INTO "+table+"("+",".join(map(ident,names))+") VALUES ("+",".join("?" for _ in names)+")",[data[n] for n in names])
    elif op=="update":
        cols=[n for n in names if n!="id"]
        if cols:
            cur=db.execute("UPDATE "+table+" SET "+",".join(ident(n)+"=?" for n in cols)+" WHERE id=?",[data[n] for n in cols]+[data["id"]])
            if cur.rowcount!=1: raise LookupError()
    elif op=="delete":
        cur=db.execute("DELETE FROM "+table+" WHERE id=?",(data["id"],))
        if cur.rowcount!=1: raise LookupError()
        return {"id":data["id"],"deleted":True}
    row=db.execute("SELECT * FROM "+table+" WHERE id=?",(data["id"],)).fetchone()
    if row is None: raise LookupError()
    result=dict(row)
    for k,t in route["response"].items():
        if t=="boolean":
            if result[k] not in (0,1): raise ValueError("invalid stored boolean")
            result[k]=bool(result[k])
    check(result,route["response"])
    return result
INTEGRITY_ERRORS=(sqlite3.IntegrityError,)
DATABASE_ERRORS=(sqlite3.Error,)
def execute_request(database,route,data):
    if route.get("batch"):
        if type(data) is not list or not 1<=len(data)<=16: raise ValueError("batch bounds")
        validated=[]
        for item in data:
            if type(item) is not dict or set(item)!={"path","request"} or type(item["path"]) is not str: raise ValueError("invalid batch operation")
            target=CONFIG["routes"].get(item["path"],{})
            if target.get("operation") not in ("create","update","delete"): raise ValueError("mutation required")
            check(item["request"],target["request"])
            validated.append((target,item["request"]))
        with closing(connect(database)) as db,db:
            db.execute("BEGIN IMMEDIATE")
            return [perform(db,target,request) for target,request in validated]
    check(data,route["request"])
    with closing(connect(database)) as db,db:
        db.execute("BEGIN IMMEDIATE")
        return perform(db,route,data)
class ReadCache:
    """One read-only connection; invalidate on every external SQLite commit."""
    def __init__(self,path):
        self.db=connect(path)
        self.db.execute("PRAGMA query_only=ON")
        self.version=self.db.execute("PRAGMA data_version").fetchone()[0]
        self.values=OrderedDict();self.seen=OrderedDict()
        self.hits=0;self.misses=0;self.invalidations=0
        self.bytes=0
    def close(self):self.db.close()
    def refresh(self):
        version=self.db.execute("PRAGMA data_version").fetchone()[0]
        if version!=self.version:
            self.version=version;self.values.clear();self.seen.clear();self.bytes=0;self.invalidations+=1
        return version
    def read(self,route,data):
        check(data,route["request"])
        if not (route.get("query") or route.get("operation")=="read"):
            raise ValueError("cache accepts read-only routes")
        version=self.refresh()
        key=json.dumps([route["name"],data],sort_keys=True,separators=(",",":"),ensure_ascii=True)
        if key in self.values:
            self.hits+=1;self.values.move_to_end(key)
            return json.loads(self.values[key])
        self.misses+=1
        # A read transaction provides a consistent snapshot even with an
        # external writer. Cache only if the observed version stays stable.
        self.db.execute("BEGIN")
        try:result=perform(self.db,route,data)
        finally:self.db.rollback()
        if self.refresh()!=version:return result
        count=self.seen.get(key,0)+1
        self.seen[key]=count;self.seen.move_to_end(key)
        if len(self.seen)>128:self.seen.popitem(last=False)
        if count>=2:
            raw=json.dumps(result,ensure_ascii=True,separators=(",",":"))
            size=len(key)+len(raw)
            if size<=65536:
                while self.values and (len(self.values)>=64 or self.bytes+size>262144):
                    old,value=self.values.popitem(last=False);self.bytes-=len(old)+len(value)
                self.values[key]=raw;self.bytes+=size
        return result
def database_health(database):
    with closing(connect(database)) as db:
        if db.execute("PRAGMA quick_check").fetchall()!=[("ok",)]: raise ValueError("database integrity")
def authorize_control(headers): return False
class Handler(BaseHTTPRequestHandler):
    def setup(self):
        super().setup()
        self.connection.settimeout(5)
    def log_message(self,*args): pass
    def send(self,status,body,kind="application/json"):
        self.send_response(status)
        self.send_header("Content-Type",kind)
        self.send_header("Content-Length",str(len(body)))
        self.send_header("Cache-Control","no-store")
        self.send_header("X-Content-Type-Options","nosniff")
        self.send_header("Content-Security-Policy","default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; object-src 'none'; frame-ancestors 'none'; base-uri 'none'")
        self.end_headers()
        self.wfile.write(body)
    def reply(self,status,obj):
        self.send(status,json.dumps(obj,ensure_ascii=True).encode())
    def allowed(self):
        origin="http://127.0.0.1:"+str(self.server.server_port)
        return self.headers.get("Host")==origin[7:] and self.headers.get("Origin") in (None,origin)
    def do_GET(self):
        if not self.allowed(): return self.reply(403,{"error":"origin rejected"})
        if self.path=="/health":
            try:
                database_health(self.server.database)
                return self.reply(200,{"status":"ok","database":"ok"})
            except DATABASE_ERRORS+(ValueError,):
                return self.reply(503,{"status":"unhealthy"})
        if self.path=="/manifest.json": return self.reply(200,{k:v for k,v in CONFIG["routes"].items() if not v.get("batch") and not v.get("control")})
        static={"/":("index.html","text/html; charset=utf-8"),"/ui.js":("ui.js","text/javascript; charset=utf-8")}
        if self.path not in static: return self.reply(404,{"error":"not found"})
        name,kind=static[self.path]
        return self.send(200,(ROOT/name).read_bytes(),kind)
    def do_POST(self):
        if not self.allowed(): return self.reply(403,{"error":"origin rejected"})
        route=CONFIG["routes"].get(self.path)
        if route is None: return self.reply(404,{"error":"not found"})
        if route.get("control") and not authorize_control(self.headers): return self.reply(403,{"error":"control authorization required"})
        if self.headers.get("Transfer-Encoding") or self.headers.get_content_type()!="application/json": return self.reply(415,{"error":"expected JSON"})
        try:
            lengths=self.headers.get_all("Content-Length") or []
            if len(lengths)!=1 or not 0<int(lengths[0])<=65536: raise ValueError("length")
            data=json.loads(self.rfile.read(int(lengths[0])),object_pairs_hook=unique)
            cache=getattr(self.server,"read_cache",None)
            result=cache.read(route,data) if cache is not None and (route.get("query") or route.get("operation")=="read") else execute_request(self.server.database,route,data)
            return self.reply(200,result)
        except LookupError: return self.reply(404,{"error":"record not found"})
        except INTEGRITY_ERRORS: return self.reply(409,{"error":"constraint rejected"})
        except (ValueError,UnicodeError,OverflowError): return self.reply(400,{"error":"invalid request"})
        except DATABASE_ERRORS: return self.reply(500,{"error":"database error"})
def main():
    parser=argparse.ArgumentParser()
    parser.add_argument("--database",type=Path,required=True)
    parser.add_argument("--port",type=int,default=0)
    parser.add_argument("--tuning",choices=["baseline","indexed_cache"],default=TUNING_DEFAULT)
    args=parser.parse_args()
    initialize(args.database,args.tuning)
    with HTTPServer(("127.0.0.1",args.port),Handler) as server:
        server.database=args.database
        server.read_cache=ReadCache(args.database) if args.tuning=="indexed_cache" else None
        try:
            print(server.server_port,flush=True)
            server.serve_forever()
        finally:
            if server.read_cache is not None:server.read_cache.close()
