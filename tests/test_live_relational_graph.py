"""Live DAG acceptance on three generated services and separate databases."""
import json,os,queue,sqlite3,subprocess,sys,tempfile,threading
from pathlib import Path
from contextlib import closing

repo=Path(__file__).resolve().parents[1]
binary=Path(sys.argv[1]).resolve()
sys.path.insert(0,str(repo/"scripts"))
from coordinate_relational import execute
from relational_service_graph import compile_graph

def start(root):
    p=subprocess.Popen([sys.executable,str(root/"server.py"),"--database",str(root/"data.sqlite")],stdout=subprocess.PIPE,stderr=subprocess.PIPE,text=True)
    q=queue.Queue()
    threading.Thread(target=lambda:q.put(p.stdout.readline()),daemon=True).start()
    try:
        port=int(q.get(timeout=15));assert 1<=port<=65535
        return p,port
    except BaseException:
        p.kill();p.wait(timeout=10);raise
def stop(p):
    if p.poll() is None:p.terminate();p.wait(timeout=10)
    p.stdout.close();p.stderr.close()
def rows(root):
    with closing(sqlite3.connect(root/"data.sqlite")) as db:
        return db.execute("SELECT id,label FROM entries ORDER BY id").fetchall()
def node(id,service,num,label,deps):
    return {"id":id,"service":service,"table":"entries","record":{"id":num,"label":label},"depends_on":deps}
# Deliberately reverse declaration order; diamond dependency graph.
workflow={"nodes":[node("finish","audit",4,"complete",["reserve","invoice"]),
    node("reserve","stock",2,"reserved",["begin"]),node("invoice","billing",3,"invoiced",["begin"]),
    node("begin","stock",1,"started",[])]}
assert compile_graph(workflow)[1]==["begin","invoice","reserve","finish"]
bad=json.loads(json.dumps(workflow));bad["nodes"][-1]["depends_on"]=["finish"]
try:compile_graph(bad)
except ValueError:pass
else:raise AssertionError("cycle accepted")
bad=json.loads(json.dumps(workflow));bad["nodes"][0]["depends_on"]=["unknown"]
try:compile_graph(bad)
except ValueError:pass
else:raise AssertionError("missing dependency accepted")
with tempfile.TemporaryDirectory(prefix="composer-dag-") as d:
    root=Path(d);children={};ports={}
    try:
        for service in ("stock","billing","audit"):
            target=root/service;target.mkdir()
            m=target/"model.json"
            m.write_text(json.dumps({"schema":{"tables":{"entries":{"columns":{"id":{"kind":"integer"},"label":{"kind":"text"}},"primary_key":["id"]}}}}))
            draft=json.loads(subprocess.check_output([str(binary),str(m)],timeout=20))
            for n,s in draft["files"].items():(target/n).write_text(s,encoding="utf-8")
            children[service],ports[service]=start(target)
        wp=root/"workflow.json";wp.write_text(json.dumps(workflow))
        pp=root/"ports.json";pp.write_text(json.dumps(ports))
        journal=root/"graph.sqlite"
        crash="import json,os,sys;sys.path.insert(0,sys.argv[1]);from coordinate_relational import execute;execute(json.load(open(sys.argv[2])),json.load(open(sys.argv[3])),sys.argv[4],interrupt=lambda i:os._exit(74) if i==1 else None)"
        proc=subprocess.run([sys.executable,"-c",crash,str(repo/"scripts"),str(wp),str(pp),str(journal)],timeout=30)
        assert proc.returncode==74
        assert rows(root/"stock")==[(1,"started")]
        assert rows(root/"billing")==[(3,"invoiced")]
        assert rows(root/"audit")==[]
        with closing(sqlite3.connect(journal)) as db:
            assert db.execute("SELECT node FROM graph_done").fetchall()==[("begin",)]
        stop(children.pop("billing"))
        try:execute(workflow,ports,journal)
        except OSError:pass
        else:raise AssertionError("missing service accepted")
        assert rows(root/"audit")==[] and rows(root/"stock")==[(1,"started")]
        children["billing"],ports["billing"]=start(root/"billing")
        proof=execute(workflow,ports,journal)
        assert proof["completed"]==4 and execute(workflow,ports,journal)==proof
        assert rows(root/"stock")==[(1,"started"),(2,"reserved")]
        assert rows(root/"billing")==[(3,"invoiced")]
        assert rows(root/"audit")==[(4,"complete")]
        with closing(sqlite3.connect(journal)) as db:
            assert {r[0] for r in db.execute("SELECT node FROM graph_done")}=={"begin","invoice","reserve","finish"}
        # Completed records cannot silently be recreated if external data changes.
        with closing(sqlite3.connect(root/"stock"/"data.sqlite")) as db,db:
            db.execute("DELETE FROM entries WHERE id=1")
        try:execute(workflow,ports,journal)
        except ValueError:pass
        else:raise AssertionError("completed record drift accepted")
        assert rows(root/"stock")==[(2,"reserved")]
        print("DAG acceptance: three generated services, four nodes, diamond dependencies, crash recovery, checkpoint replay, drift rejection PASS")
    finally:
        for p in reversed(list(children.values())):stop(p)
