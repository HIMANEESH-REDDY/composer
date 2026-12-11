"""Live migration acceptance with existing data and independent catalog assertions."""
import json,sqlite3,subprocess,sys,tempfile
from pathlib import Path
from contextlib import closing
repo=Path(__file__).resolve().parents[1]
compiler=Path(sys.argv[1]).resolve()
evolver=Path(sys.argv[2]).resolve()
def table(**cols):
    return {"columns":{"id":{"kind":"integer"},**{n:{"kind":k} for n,k in cols.items()}},"primary_key":["id"]}
current={"schema":{"tables":{"teams":table(name="text")}}}
desired={"schema":{"tables":{"teams":table(name="text",active="boolean",note="text"),"members":table(team_id="integer",name="text")}},"foreign_keys":[{"table":"members","column":"team_id","references":"teams"}]}
with tempfile.TemporaryDirectory(prefix="composer-evolve-") as tmp:
    root=Path(tmp);model=root/"model.json";req=root/"request.json";db=root/"data.sqlite"
    model.write_text(json.dumps(current))
    draft=json.loads(subprocess.check_output([str(compiler),str(model)],timeout=15))
    with closing(sqlite3.connect(db)) as conn,conn:
        conn.executescript(draft["files"]["schema.sql"])
        conn.execute("INSERT INTO teams VALUES (1,'Core')")
    request={"current":current,"desired":desired,"defaults":{"teams":{"active":True,"note":"O'Reilly"}}}
    req.write_text(json.dumps(request))
    def run():return subprocess.run([sys.executable,str(repo/"scripts/evolve_relational.py"),str(evolver),str(req),str(db)],capture_output=True,text=True,timeout=30)
    result=run();assert result.returncode==0,result.stderr
    with closing(sqlite3.connect(db)) as conn,conn:
        assert conn.execute("SELECT id,name,active,note FROM teams").fetchall()==[(1,"Core",1,"O'Reilly")]
        conn.execute("PRAGMA foreign_keys=ON")
        conn.execute("INSERT INTO members(id,name,team_id) VALUES (1,'Member',1)")
        try:conn.execute("INSERT INTO members(id,name,team_id) VALUES (2,'Invalid',9)")
        except sqlite3.IntegrityError:pass
        else:raise AssertionError("foreign key not enforced")
    assert run().returncode!=0 # wrong baseline must fail
    with closing(sqlite3.connect(db)) as conn:
        assert conn.execute("SELECT id,name,active,note FROM teams").fetchall()==[(1,"Core",1,"O'Reilly")]
        assert conn.execute("SELECT id,name,team_id FROM members").fetchall()==[(1,"Member",1)]
    model.write_text(json.dumps(desired))
    new=json.loads(subprocess.check_output([str(compiler),str(model)],timeout=15))
    for n,s in new["files"].items():(root/n).write_text(s,encoding="utf-8")
    # New generated runtime must accept the migrated catalog.
    subprocess.run([sys.executable,"-c","import server,sys; from pathlib import Path; server.initialize(Path(sys.argv[1]))",str(db)],cwd=root,check=True,timeout=15)
    print("Relational evolution: typed defaults, existing rows, new foreign-key table, drift rejection, new runtime compatibility PASS")
