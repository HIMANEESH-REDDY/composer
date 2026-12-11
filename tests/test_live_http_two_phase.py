"""Live 2PC over two generated HTTP services with isolated persistent test databases."""
import json,os,queue,subprocess,sys,tempfile,threading,time,uuid,sqlite3
from pathlib import Path
from contextlib import closing
import psycopg
from psycopg import sql
from psycopg.conninfo import make_conninfo
repo=Path(__file__).resolve().parents[1]
sys.path.insert(0,str(repo/"scripts"))
from coordinate_postgres_http import execute,recover,request,sha
from publish_relational import call
binary=Path(sys.argv[1]).resolve()
image=os.environ["COMPOSER_POSTGRES_IMAGE_ID"]
assert image.startswith("sha256:") and len(image)==71
containers=[];services={}
count=int(os.environ.get("COMPOSER_2PC_TEST_COUNT","3" if os.environ.get("COMPOSER_2PC_TEST_THREE")=="1" else "2"))
assert 2<=count<=8
names=("alpha","beta","gamma","delta","epsilon","zeta","eta","theta")[:count]
def docker(*args,**kwargs):
    return subprocess.check_output(["docker",*args],text=True,timeout=60,**kwargs).strip()
def wait_db(dsn):
    for attempt in range(35):
        try:
            with psycopg.connect(dsn) as db:db.execute("SELECT 1")
            return
        except psycopg.OperationalError:time.sleep(1)
    raise RuntimeError("database startup failed")
def start(s):
    p=subprocess.Popen([sys.executable,str(s["root"]/"server.py")],env={**os.environ,
        "COMPOSER_POSTGRES_DSN":s["worker"],"COMPOSER_2PC_TOKEN":s["token"],"COMPOSER_2PC_SERVICE":s["name"]},
        stdout=subprocess.PIPE,stderr=subprocess.PIPE,text=True)
    q=queue.Queue();threading.Thread(target=lambda:q.put(p.stdout.readline()),daemon=True).start()
    try:s["port"]=int(q.get(timeout=20));s["process"]=p
    except BaseException:
        p.kill();p.wait(timeout=10)
        raise RuntimeError("service startup failed: "+p.stderr.read()[:1000])
def stop(s):
    p=s.pop("process",None)
    if p is not None:
        if p.poll() is None:p.terminate();p.wait(timeout=10)
        p.stdout.close();p.stderr.close()
def snapshot(s):
    with psycopg.connect(s["admin"]) as db:
        return (db.execute("SELECT id,label FROM projects ORDER BY id").fetchall(),
            db.execute("SELECT id,project_id,label FROM tasks ORDER BY id").fetchall(),
            db.execute("SELECT count(*) FROM composer_tx.receipts").fetchone()[0],
            db.execute("SELECT count(*) FROM pg_prepared_xacts WHERE database=current_database()").fetchone()[0])
def table(**cols):
    return {"columns":{"id":{"kind":"integer"},**{n:{"kind":k} for n,k in cols.items()}},"primary_key":["id"]}
model={"schema":{"tables":{"projects":table(label="text"),"tasks":table(project_id="integer",label="text")}},
       "foreign_keys":[{"table":"tasks","column":"project_id","references":"projects"}]}
def batch(n,bad=False):
    return [{"path":"/api/projects/create","request":{"id":n,"label":"project"}},
            {"path":"/api/tasks/create","request":{"id":n,"project_id":999 if bad else n,"label":"task"}}]
def intent(n,bad=False):
    return {"participants":[{"service":name,"batch":batch(n,bad and name==names[-1])} for name in names]}
def endpoints():
    return {name:{"port":s["port"],"token":s["token"]} for name,s in services.items()}
with tempfile.TemporaryDirectory(prefix="composer-http-2pc-") as tmp:
    root=Path(tmp)
    try:
        for name in names:
            target=root/name;target.mkdir()
            mp=target/"model.json";mp.write_text(json.dumps(model))
            draft=json.loads(subprocess.check_output([str(binary),str(mp),"--postgres"],timeout=20))
            for filename,source in draft["files"].items():(target/filename).write_text(source,encoding="utf-8")
            container="composer-http-2pc-"+uuid.uuid4().hex
            containers.append(container)
            password=uuid.uuid4().hex;worker_password=uuid.uuid4().hex
            docker("run","-d","--pull=never","--name",container,"--memory=256m","--cpus=1","--pids-limit=128","-p","127.0.0.1::5432","-e","POSTGRES_PASSWORD",image,"-c","max_prepared_transactions=8","-c","shared_buffers=16MB",env={**os.environ,"POSTGRES_PASSWORD":password})
            port=int(docker("port",container,"5432/tcp").split(":")[-1])
            admin=make_conninfo(host="127.0.0.1",port=port,dbname="postgres",user="postgres",password=password,connect_timeout=3)
            wait_db(admin)
            with psycopg.connect(admin,autocommit=True) as db:
                db.execute(draft["files"]["schema.sql"]);db.execute(draft["files"]["transaction-control.sql"])
                db.execute(sql.SQL("CREATE ROLE composer_worker LOGIN NOSUPERUSER NOCREATEDB NOCREATEROLE PASSWORD {}").format(sql.Literal(worker_password)))
                db.execute("REVOKE CREATE ON SCHEMA public FROM PUBLIC")
                db.execute("REVOKE TEMPORARY ON DATABASE postgres FROM PUBLIC")
                db.execute("GRANT USAGE ON SCHEMA public,composer_tx TO composer_worker")
                db.execute("GRANT SELECT,INSERT,UPDATE,DELETE ON ALL TABLES IN SCHEMA public TO composer_worker")
                db.execute("GRANT SELECT,INSERT ON composer_tx.receipts TO composer_worker")
            worker=make_conninfo(host="127.0.0.1",port=port,dbname="postgres",user="composer_worker",password=worker_password)
            s={"name":name,"root":target,"container":container,"admin":admin,"worker":worker,"token":uuid.uuid4().hex+uuid.uuid4().hex}
            services[name]=s;start(s)
        # Unauthenticated control requests must fail before any database mutation.
        status,_=call("http://127.0.0.1:"+str(services["alpha"]["port"]),"/api/transaction/prepare",{})
        assert status==403
        # First participant prepares, second violates an FK; durable abort clears both.
        failed=execute(intent(1,True),endpoints(),root/"abort.sqlite")
        assert failed["outcome"]=="aborted"
        assert all(snapshot(s)==([],[],0,0) for s in services.values())
        # Abrupt process exit after both prepares but before a durable decision:
        # restart must abort, not decide to commit.
        def crash_case(value,journal,phase,index):
            ip=root/"intent.json";ip.write_text(json.dumps(value))
            script="import json,os,sys;sys.path.insert(0,sys.argv[1]);from coordinate_postgres_http import execute;execute(json.load(open(sys.argv[2])),json.loads(os.environ['COMPOSER_2PC_ENDPOINTS']),sys.argv[3],interrupt=lambda phase,index:os._exit(71) if phase==sys.argv[4] and index==int(sys.argv[5]) else None)"
            p=subprocess.run([sys.executable,"-c",script,str(repo/"scripts"),str(ip),str(journal),phase,str(index)],env={**os.environ,"COMPOSER_2PC_ENDPOINTS":json.dumps(endpoints())},timeout=120)
            assert p.returncode==71,p.returncode
        crash_case(intent(2),root/"undecided.sqlite","prepare",len(names)-1)
        assert all(snapshot(s)==([],[],0,1) for s in services.values())
        assert recover(root/"undecided.sqlite",endpoints())["outcome"]=="aborted"
        assert all(snapshot(s)==([],[],0,0) for s in services.values())
        # Durable commit decision followed by process crash after first commit.
        crash_case(intent(3),root/"commit.sqlite","commit",0)
        assert snapshot(services["alpha"])==([(3,"project")],[(3,3,"task")],1,0)
        assert all(snapshot(services[n])==([],[],0,1) for n in names[1:])
        with closing(sqlite3.connect(root/"commit.sqlite")) as db:
            assert db.execute("SELECT phase FROM decision").fetchone()==("commit",)
        # Restart the prepared database and both its HTTP service and coordinator.
        beta=services["beta"];stop(beta)
        docker("stop","-t","10",beta["container"]);docker("start",beta["container"])
        new_port=int(docker("port",beta["container"],"5432/tcp").split(":")[-1])
        beta["admin"]=make_conninfo(beta["admin"],port=new_port)
        beta["worker"]=make_conninfo(beta["worker"],port=new_port)
        wait_db(beta["admin"])
        assert snapshot(beta)==([],[],0,1)
        start(beta)
        proof=recover(root/"commit.sqlite",endpoints())
        assert proof["outcome"]=="committed" and recover(root/"commit.sqlite",endpoints())==proof and execute(intent(3),endpoints(),root/"commit.sqlite")==proof
        assert all(snapshot(s)==([(3,"project")],[(3,3,"task")],1,0) for s in services.values())
        print(f"HTTP distributed 2PC: {len(names)} generated services, {2*len(names)} table mutations, auth rejection, prepare rollback, undecided crash abort, durable commit recovery, PostgreSQL restart, idempotent replay PASS",flush=True)
    finally:
        for s in services.values():stop(s)
        for c in containers:subprocess.run(["docker","rm","-f","-v",c],capture_output=True,timeout=30)
