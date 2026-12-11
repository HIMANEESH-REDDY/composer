"""Offline SQLite evolution using the reviewed Composer relational compiler.

Requires exclusive database access; never executes caller-supplied SQL. Both
catalogs are checked inside a single transaction. Existing rows must match
the prior model before any DDL. The caller supplies trusted compiler paths.
"""
import json, sqlite3, sys, subprocess
from pathlib import Path
from contextlib import closing

def read_plan(binary, request):
    return json.loads(subprocess.check_output([str(Path(binary).resolve(strict=True)),str(Path(request).resolve(strict=True))],timeout=30))

def ident(name):
    if not name or not name.isascii() or not name[0].islower() or not all(c.islower() or c.isdigit() or c=="_" for c in name):
        raise ValueError("invalid identifier")
    return '"'+name+'"'

def catalog(db,model):
    tables=model["schema"]["tables"]
    observed={r[1]:(r[2],r[5]) for r in db.execute("PRAGMA main.table_list") if not r[1].startswith("sqlite_")}
    if observed!={t:("table",1) for t in tables}: raise ValueError("table drift")
    # Do not admit custom triggers/views or extra indexes in this bounded runtime.
    if db.execute("SELECT 1 FROM sqlite_schema WHERE type IN ('trigger','view') OR (type='index' AND sql IS NOT NULL)").fetchone():
        raise ValueError("unexpected schema objects")
    for table,defn in tables.items():
        types={"integer":"INTEGER","text":"TEXT","boolean":"INTEGER"}
        cols={r[1]:(r[2],r[3],r[5],r[6]) for r in db.execute("PRAGMA main.table_xinfo("+ident(table)+")")}
        expected={c:(types[v["kind"]],1,int(c=="id"),0) for c,v in defn["columns"].items()}
        if cols!=expected: raise ValueError("column drift")
        fk={(r[3],r[2],r[4],r[5],r[6]) for r in db.execute("PRAGMA main.foreign_key_list("+ident(table)+")")}
        want={(f["column"],f["references"],"id","NO ACTION","RESTRICT") for f in model.get("foreign_keys",[]) if f["table"]==table}
        if fk!=want: raise ValueError("foreign key drift")
        for col,v in defn["columns"].items():
            q=ident(col)
            predicate={"integer":f"typeof({q})!='integer' OR {q} NOT BETWEEN -9007199254740991 AND 9007199254740991",
                       "boolean":f"typeof({q})!='integer' OR {q} NOT IN (0,1)",
                       "text":f"typeof({q})!='text' OR length(CAST({q} AS BLOB))>256"}[v["kind"]]
            if db.execute("SELECT 1 FROM "+ident(table)+" WHERE "+predicate+" LIMIT 1").fetchone():
                raise ValueError("stored value outside application bounds")
    if db.execute("PRAGMA foreign_key_check").fetchone(): raise ValueError("foreign key violation")

def evolve(binary,request,database):
    plan=read_plan(binary,request)
    path=Path(database).resolve(strict=True)
    if not path.is_file(): raise ValueError("existing database required")
    with closing(sqlite3.connect(path.as_uri()+"?mode=rw",uri=True,timeout=5)) as db:
        db.execute("PRAGMA foreign_keys=ON")
        db.execute("PRAGMA trusted_schema=OFF")
        db.execute("BEGIN EXCLUSIVE")
        try:
            catalog(db,plan["current"])
            for statement in plan["statements"]:
                db.execute(statement)
            catalog(db,plan["desired"])
            db.commit()
        except BaseException:
            db.rollback()
            raise
    return {"statements_applied":len(plan["statements"]),"catalogs_checked":True}

if __name__=="__main__":
    if len(sys.argv)!=4: raise SystemExit("usage: evolve_relational.py <trusted compiler> <request.json> <existing database>")
    print(json.dumps(evolve(*sys.argv[1:])))
