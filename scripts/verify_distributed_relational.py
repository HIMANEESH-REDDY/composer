"""Independent acceptance of staged generated PostgreSQL HTTP services.

Trusted local Docker and Python dependencies. No production databases or
remote hosts. All test databases, credentials and journals are disposable.
"""
import json, os, queue, re, runpy, sqlite3, subprocess, sys, tempfile, threading, time, uuid
from pathlib import Path
from contextlib import closing
import psycopg
from psycopg import sql
from psycopg.conninfo import make_conninfo

def verify(root,contract):
    image=contract["image_id"]
    if not re.fullmatch(r"sha256:[0-9a-f]{64}",image):raise ValueError("pinned image required")
    inspect=subprocess.check_output(["docker","image","inspect","--format","{{.Id}}",image],text=True,timeout=20).strip()
    if inspect!=image:raise ValueError("local image identity mismatch")
    participants=contract["participants"]
    coordinator=root/"coordinate_postgres_http.py"
    execute=runpy.run_path(str(coordinator))["execute"]
    intent={"participants":[{"service":p["service"],"batch":p["batch"]} for p in participants]}
    services=[];containers=[]
    def docker(*args,**kwargs):
        return subprocess.check_output(["docker",*args],text=True,timeout=60,**kwargs).strip()
    def start(s):
        p=subprocess.Popen([sys.executable,"-I","-B",str(s["root"]/"server.py")],env={**os.environ,
          "COMPOSER_POSTGRES_DSN":s["worker"],"COMPOSER_2PC_SERVICE":s["name"],"COMPOSER_2PC_TOKEN":s["token"]},
          stdout=subprocess.PIPE,stderr=subprocess.DEVNULL,text=True)
        s["process"]=p
        q=queue.Queue();threading.Thread(target=lambda:q.put(p.stdout.readline()),daemon=True).start()
        s["port"]=int(q.get(timeout=20))
        if not 1<=s["port"]<=65535:raise ValueError("invalid service port")
    def stop(s):
        p=s.pop("process",None)
        if p:
            if p.poll() is None:p.terminate();p.wait(timeout=10)
            p.stdout.close()
    def snapshot(s):
        with psycopg.connect(s["admin"]) as db:
            rows={}
            for table in s["tables"]:
                observed=db.execute(sql.SQL("SELECT to_jsonb(t) FROM (SELECT * FROM public.{} ORDER BY id LIMIT 257) t").format(sql.Identifier(table))).fetchall()
                if len(observed)>256:raise ValueError("row bound exceeded")
                rows[table]=[r[0] for r in observed]
            receipts=db.execute("SELECT count(*) FROM composer_tx.receipts").fetchone()[0]
            pending=db.execute("SELECT count(*) FROM pg_prepared_xacts WHERE database=current_database()").fetchone()[0]
            return rows,receipts,pending
    def empty(s):return {t:[] for t in s["tables"]}
    def same(a,b):return json.dumps(a,sort_keys=True,separators=(",",":"))==json.dumps(b,sort_keys=True,separators=(",",":"))
    try:
        for p in participants:
            name=p["service"];target=root/name
            tables=list(p["model"]["schema"]["tables"])
            expected=p["expected_rows"]
            if set(expected)!=set(tables) or not any(expected.values()) or any(type(v) is not list or len(v)>256 for v in expected.values()):
                raise ValueError("independent expected rows required for every table")
            container="composer-publish-2pc-"+uuid.uuid4().hex
            containers.append(container)
            password=uuid.uuid4().hex;worker_password=uuid.uuid4().hex
            docker("run","-d","--pull=never","--name",container,"--memory=256m","--cpus=1","--pids-limit=128",
              "-p","127.0.0.1::5432","-e","POSTGRES_PASSWORD",image,"-c","max_prepared_transactions=8",
              "-c","shared_buffers=16MB",env={**os.environ,"POSTGRES_PASSWORD":password})
            port=int(docker("port",container,"5432/tcp").split(":")[-1])
            admin=make_conninfo(host="127.0.0.1",port=port,dbname="postgres",user="postgres",password=password,connect_timeout=3)
            for _ in range(30):
                try:
                    with psycopg.connect(admin) as db:db.execute("SELECT 1")
                    break
                except psycopg.OperationalError:time.sleep(1)
            else:raise ValueError("database not ready")
            with psycopg.connect(admin,autocommit=True) as db:
                db.execute((target/"schema.sql").read_text(encoding="utf-8"))
                db.execute((target/"transaction-control.sql").read_text(encoding="utf-8"))
                db.execute(sql.SQL("CREATE ROLE composer_worker LOGIN NOSUPERUSER NOCREATEDB NOCREATEROLE PASSWORD {}").format(sql.Literal(worker_password)))
                db.execute("REVOKE CREATE ON SCHEMA public FROM PUBLIC")
                db.execute("REVOKE TEMPORARY ON DATABASE postgres FROM PUBLIC")
                db.execute("GRANT USAGE ON SCHEMA public,composer_tx TO composer_worker")
                db.execute("GRANT SELECT,INSERT,UPDATE,DELETE ON ALL TABLES IN SCHEMA public TO composer_worker")
                db.execute("GRANT SELECT,INSERT ON composer_tx.receipts TO composer_worker")
            worker=make_conninfo(host="127.0.0.1",port=port,dbname="postgres",user="composer_worker",password=worker_password)
            s={"name":name,"root":target,"tables":tables,"expected":expected,"admin":admin,"worker":worker,"token":uuid.uuid4().hex+uuid.uuid4().hex}
            services.append(s);start(s)
        def endpoints():return {s["name"]:{"port":s["port"],"token":s["token"]} for s in services}
        with tempfile.TemporaryDirectory(prefix="composer-distributed-proof-") as tmp:
            work=Path(tmp);ip=work/"intent.json";ip.write_text(json.dumps(intent),encoding="utf-8")
            child_code="import json,os,runpy,sys;execute=runpy.run_path(sys.argv[1])['execute'];execute(json.load(open(sys.argv[2],encoding='utf-8')),json.loads(os.environ['COMPOSER_2PC_ENDPOINTS']),sys.argv[3],interrupt=lambda phase,index:os._exit(73) if phase==sys.argv[4] and index==int(sys.argv[5]) else None)"
            def crash(journal,phase,index):
                proc=subprocess.run([sys.executable,"-I","-B","-c",child_code,str(coordinator),str(ip),str(journal),phase,str(index)],
                  env={**os.environ,"COMPOSER_2PC_ENDPOINTS":json.dumps(endpoints())},capture_output=True,timeout=120)
                if proc.returncode!=73:raise ValueError("coordinator did not reach injected crash")
            abort=work/"abort.sqlite"
            crash(abort,"prepare",len(services)-1)
            if any(snapshot(s)!=(empty(s),0,1) for s in services):raise ValueError("prepared isolation failed")
            if execute(intent,endpoints(),abort)["outcome"]!="aborted":raise ValueError("undecided abort failed")
            if any(snapshot(s)!=(empty(s),0,0) for s in services):raise ValueError("rollback evidence failed")
            commit=work/"commit.sqlite"
            crash(commit,"commit",0)
            if not same(snapshot(services[0]),(services[0]["expected"],1,0)):raise ValueError("independent first participant rows differ")
            if any(snapshot(s)!=(empty(s),0,1) for s in services[1:]):raise ValueError("remaining prepared state differs")
            with closing(sqlite3.connect(commit)) as db:
                if db.execute("SELECT phase FROM decision").fetchone()!=("commit",):raise ValueError("missing durable commit")
            for s in services[1:]:stop(s);start(s)
            proof=execute(intent,endpoints(),commit)
            if proof["outcome"]!="committed" or execute(intent,endpoints(),commit)!=proof:raise ValueError("recovery replay failed")
            for s in services:
                if not same(snapshot(s),(s["expected"],1,0)):raise ValueError("independent final rows differ")
        return {"participants":len(services),"independent_rows_verified":True,"undecided_abort_verified":True,"commit_crash_recovery_verified":True,"idempotent_replay_verified":True,"scope":"same-host generated HTTP services and disposable PostgreSQL instances"}
    finally:
        for s in services:stop(s)
        for c in containers:
            subprocess.run(["docker","rm","-f","-v",c],capture_output=True,timeout=60,check=True)

if __name__=="__main__":
    print(json.dumps(verify(Path(sys.argv[1]).resolve(),json.load(sys.stdin))))
