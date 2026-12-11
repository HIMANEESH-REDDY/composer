"""Independent process crash and recovery test on two generated service instances."""
import json,os,queue,sqlite3,subprocess,sys,tempfile,threading
from pathlib import Path
from contextlib import closing

repo=Path(__file__).resolve().parents[1]
binary=Path(sys.argv[1]).resolve()
script=repo/"scripts/coordinate_relational.py"
sys.path.insert(0,str(repo/"scripts"))
from coordinate_relational import execute

def start(root,port=0):
    child=subprocess.Popen([sys.executable,str(root/"server.py"),"--database",str(root/"state.sqlite"),"--port",str(port)],stdout=subprocess.PIPE,stderr=subprocess.PIPE,text=True)
    out=queue.Queue()
    threading.Thread(target=lambda:out.put(child.stdout.readline()),daemon=True).start()
    try:
        return child,int(out.get(timeout=15))
    except BaseException:
        child.kill();child.wait(timeout=10);raise
def stop(child):
    if child.poll() is None:child.terminate();child.wait(timeout=10)
    child.stdout.close();child.stderr.close()
def rows(root,table):
    with closing(sqlite3.connect(root/"state.sqlite")) as db:
        return db.execute(f'SELECT id,label FROM "{table}" ORDER BY id').fetchall()

with tempfile.TemporaryDirectory(prefix="composer-multiservice-") as d:
    root=Path(d);children=[]
    for service,table in [("catalog","items"),("audit","entries")]:
        target=root/service;target.mkdir()
        model=target/"model.json"
        model.write_text(json.dumps({"schema":{"tables":{table:{"columns":{"id":{"kind":"integer"},"label":{"kind":"text"}},"primary_key":["id"]}}}}))
        draft=json.loads(subprocess.check_output([str(binary),str(model)],timeout=20))
        for n,s in draft["files"].items():(target/n).write_text(s,encoding="utf-8")
    workflow={"steps":[{"service":"catalog","table":"items","record":{"id":11,"label":"notebook"}},
                       {"service":"audit","table":"entries","record":{"id":22,"label":"created notebook"}}]}
    journal=root/"journal.sqlite"
    try:
        a,ap=start(root/"catalog");children.append(a)
        b,bp=start(root/"audit");children.append(b)
        ports={"catalog":ap,"audit":bp}
        wp=root/"workflow.json";wp.write_text(json.dumps(workflow))
        pp=root/"ports.json";pp.write_text(json.dumps(ports))
        # Crash after the first service committed, before any final journal update.
        crash="import json,os,sys;sys.path.insert(0,sys.argv[1]);from coordinate_relational import execute;execute(json.load(open(sys.argv[2])),json.load(open(sys.argv[3])),sys.argv[4],interrupt=lambda i:os._exit(73) if i==0 else None)"
        failed=subprocess.run([sys.executable,"-c",crash,str(script.parent),str(wp),str(pp),str(journal)],timeout=30)
        assert failed.returncode==73
        assert rows(root/"catalog","items")==[(11,"notebook")]
        assert rows(root/"audit","entries")==[]
        # Also restart the second independently running service and use its new port.
        stop(b);children.remove(b)
        try:execute(workflow,ports,journal)
        except OSError:pass
        else:raise AssertionError("unavailable service was not rejected")
        b,bp=start(root/"audit");children.append(b);ports["audit"]=bp
        proof=execute(workflow,ports,journal)
        assert proof["completed"]==2
        assert execute(workflow,ports,journal)==proof
        assert rows(root/"catalog","items")==[(11,"notebook")]
        assert rows(root/"audit","entries")==[(22,"created notebook")]
        with closing(sqlite3.connect(journal)) as db:
            assert db.execute("SELECT completed FROM workflow").fetchone()==(2,)
        wrong=json.loads(json.dumps(workflow));wrong["steps"][0]["record"]["label"]="conflict"
        try:execute(wrong,ports,journal)
        except ValueError:pass
        else:raise AssertionError("changed intent accepted")
        assert rows(root/"catalog","items")==[(11,"notebook")]
        print("Two generated services: coordinator process crash, service restart, roll-forward, idempotent replay, intent conflict rejection PASS",flush=True)
    finally:
        for child in reversed(children):stop(child)
