# Fixed loopback-only runtime for Composer's generated scalar applications.
# No production credentials, arbitrary SQL, user-provided code or external network.
import argparse
import re
import json
import sqlite3
from http.server import BaseHTTPRequestHandler, HTTPServer
from pathlib import Path

MAX_SAFE = 9007199254740991

def unique_object(pairs):
    out = {}
    for key, value in pairs:
        if key in out:
            raise ValueError("duplicate field")
        out[key] = value
    return out

def valid(value, kind):
    return ((kind == "i64" and type(value) is int and -MAX_SAFE <= value <= MAX_SAFE)
            or (kind == "bool" and type(value) is bool)
            or (kind == "String" and type(value) is str and len(value.encode("utf-8")) <= 256))

def validate(obj, fields):
    if type(obj) is not dict or set(obj) != {f["name"] for f in fields}:
        raise ValueError("invalid fields")
    if not all(valid(obj[f["name"]], f["ty"]) for f in fields):
        raise ValueError("invalid field value")

def ident(name):
    # Only compiler-validated schema names reach SQL identifiers.
    if not name or not name.isascii() or not name[0].islower() or not all(c.islower() or c.isdigit() or c == "_" for c in name):
        raise ValueError("invalid identifier")
    return '"' + name + '"'

LEDGER_DDL = "CREATE TABLE composer_requests (request_key TEXT PRIMARY KEY NOT NULL, route TEXT NOT NULL, request TEXT NOT NULL, response TEXT NOT NULL) STRICT"

def catalog(db, durable=False):
    table_list = db.execute("PRAGMA main.table_list").fetchall()
    tables = {r[1]: (r[2], r[5]) for r in table_list if not r[1].startswith("sqlite_")}
    wanted_tables = {"application_state": ("table", 1)}
    if durable:
        wanted_tables["composer_requests"] = ("table", 1)
        ledger = db.execute("SELECT sql FROM sqlite_schema WHERE name='composer_requests' AND type='table'").fetchone()
        if ledger != (LEDGER_DDL,):
            raise ValueError("request ledger catalog drift")
    if tables != wanted_tables:
        raise ValueError("unexpected database tables or strictness")
    cols = db.execute("PRAGMA main.table_xinfo('application_state')").fetchall()
    expected = CONFIG["schema"]["tables"]["application_state"]
    types = {"integer":"INTEGER", "boolean":"INTEGER", "text":"TEXT"}
    observed = {r[1]: (r[2], r[3], r[5], r[6]) for r in cols}
    wanted = {n:(types[c["kind"]],1,1 if n == "composer_id" else 0,0)
              for n,c in expected["columns"].items()}
    if observed != wanted:
        raise ValueError("database catalog drift")

def read_state(db):
    names = [f["name"] for f in CONFIG["fields"]]
    rows = db.execute("SELECT composer_id," + ",".join(map(ident,names)) + " FROM application_state").fetchall()
    if len(rows) != 1 or rows[0][0] != 1:
        raise ValueError("unexpected singleton state")
    state = dict(zip(names, rows[0][1:]))
    for f in CONFIG["fields"]:
        if f["ty"] == "bool":
            if state[f["name"]] not in (0,1):
                raise ValueError("invalid stored boolean")
            state[f["name"]] = bool(state[f["name"]])
    validate(state, CONFIG["fields"])
    return state

def initialize(path, durable=False):
    new = not path.exists()
    with sqlite3.connect(path, timeout=5) as db:
        if new:
            db.executescript(CONFIG["ddl"])
            names = list(CONFIG["initial"])
            db.execute("INSERT INTO application_state(composer_id," + ",".join(map(ident,names)) +
                       ") VALUES (" + ",".join("?" for _ in range(len(names)+1)) + ")",
                       [1] + [CONFIG["initial"][n] for n in names])
        if durable and new:
            db.execute(LEDGER_DDL)
        catalog(db, durable)
        read_state(db)

class Handler(BaseHTTPRequestHandler):
    def setup(self):
        super().setup()
        self.connection.settimeout(5)
    def log_message(self,*args):
        pass
    def reply(self,status,value):
        body=json.dumps(value,ensure_ascii=True,separators=(",",":")).encode()
        self.send_response(status)
        self.send_header("Content-Type","application/json")
        self.send_header("Cache-Control","no-store")
        self.send_header("Content-Length",str(len(body)))
        self.end_headers()
        self.wfile.write(body)
    def do_GET(self):
        origin="http://127.0.0.1:"+str(self.server.server_port)
        if self.headers.get("Host")!=origin[7:] or self.headers.get("Origin") not in (None,origin):
            return self.reply(403,{"error":"origin rejected"})
        if self.path!="/health": return self.reply(404,{"error":"unknown route"})
        try:
            with sqlite3.connect(self.server.database,timeout=2) as db:
                if db.execute("PRAGMA quick_check").fetchall()!=[("ok",)]: raise ValueError("database integrity")
                read_state(db)
            return self.reply(200,{"status":"ok","database":"ok"})
        except (sqlite3.Error,ValueError):
            return self.reply(503,{"status":"unhealthy"})
    def do_POST(self):
        origin = "http://127.0.0.1:" + str(self.server.server_port)
        if self.headers.get("Host") != origin[7:] or self.headers.get("Origin") not in (None,origin):
            return self.reply(403,{"error":"origin rejected"})
        route=CONFIG["routes"].get(self.path)
        if route is None:
            return self.reply(404,{"error":"unknown route"})
        if self.headers.get("Transfer-Encoding") or self.headers.get_content_type() != "application/json":
            return self.reply(415,{"error":"expected JSON"})
        try:
            lengths=self.headers.get_all("Content-Length") or []
            if len(lengths)!=1 or not 0<int(lengths[0])<=65536:
                raise ValueError("invalid length")
            raw=self.rfile.read(int(lengths[0]))
            op=json.loads(raw,object_pairs_hook=unique_object)
            validate(op,route["fields"])
            key_headers = self.headers.get_all("Idempotency-Key") or []
            durable = self.server.durable
            if durable:
                if len(key_headers) != 1 or not re.fullmatch(r"[0-9a-f]{64}", key_headers[0]):
                    raise ValueError("durable request key required")
                key = key_headers[0]
                request = json.dumps(op,sort_keys=True,separators=(",",":"),ensure_ascii=True)
            elif key_headers:
                raise ValueError("idempotency not enabled")
            with sqlite3.connect(self.server.database,timeout=5) as db:
                if durable:
                    db.execute("PRAGMA synchronous=FULL")
                db.execute("BEGIN IMMEDIATE")
                if durable:
                    saved = db.execute("SELECT route,request,response FROM composer_requests WHERE request_key=?",(key,)).fetchone()
                    if saved is not None:
                        if saved[:2] != (self.path,request):
                            return self.reply(409,{"error":"request key conflict"})
                        return self.reply(200,json.loads(saved[2],object_pairs_hook=unique_object))
                    if db.execute("SELECT count(*) FROM composer_requests").fetchone()[0]>=4096:
                        raise ValueError("request ledger capacity reached")
                state=read_state(db)
                output=HANDLERS[route["index"]]({"state":state,"operation":op})
                next_state=output["state"]
                validate(next_state,CONFIG["fields"])
                if not valid(output["result"],route["result_type"]):
                    raise ValueError("invalid result")
                names=list(next_state)
                cursor=db.execute("UPDATE application_state SET " + ",".join(ident(n)+"=?" for n in names) +
                                  " WHERE composer_id=1",[next_state[n] for n in names])
                if cursor.rowcount!=1:
                    raise ValueError("invalid update")
                result={**next_state,"result":output["result"]}
                if durable:
                    db.execute("INSERT INTO composer_requests VALUES (?,?,?,?)",(key,self.path,request,json.dumps(result,sort_keys=True,separators=(",",":"),ensure_ascii=True)))
            return self.reply(200,result)
        except (ValueError,ArithmeticError,UnicodeError):
            return self.reply(400,{"error":"operation rejected"})
        except sqlite3.Error:
            return self.reply(500,{"error":"database error"})

def main():
    parser=argparse.ArgumentParser()
    parser.add_argument("--database",type=Path,required=True)
    parser.add_argument("--port",type=int,default=0)
    parser.add_argument("--durable-workflow",action="store_true")
    args=parser.parse_args()
    initialize(args.database,args.durable_workflow)
    with HTTPServer(("127.0.0.1",args.port),Handler) as server:
        server.database=args.database
        server.durable=args.durable_workflow
        print(server.server_port,flush=True)
        server.serve_forever()
