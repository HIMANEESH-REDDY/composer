import json,os,queue,subprocess,sys,tempfile,threading,time,uuid
from pathlib import Path
import psycopg
from psycopg import sql
from psycopg.conninfo import make_conninfo
repo=Path(__file__).resolve().parents[1]
sys.path.insert(0,str(repo/"scripts"))
from publish_relational import call
binary=Path(sys.argv[1]).resolve()
image=os.environ["COMPOSER_POSTGRES_IMAGE_ID"]
assert image.startswith("sha256:") and len(image)==71
name="composer-http-pg-"+uuid.uuid4().hex
password=uuid.uuid4().hex
worker_password=uuid.uuid4().hex
def docker(*args,**kwargs):
    return subprocess.check_output(["docker",*args],text=True,timeout=30,**kwargs).strip()
def table(**cols):
    return {"columns":{"id":{"kind":"integer"},**{n:{"kind":k} for n,k in cols.items()}},"primary_key":["id"]}
model={"schema":{"tables":{"projects":table(label="text"),"tasks":table(project_id="integer",done="boolean",label="text")}},
       "foreign_keys":[{"table":"tasks","column":"project_id","references":"projects"}],"row_rules":{"projects":["gt(id,0)"],"tasks":["gt(id,project_id)"]}}
def start(root,dsn):
    p=subprocess.Popen([sys.executable,str(root/"server.py")],env={**os.environ,"COMPOSER_POSTGRES_DSN":dsn},stdout=subprocess.PIPE,stderr=subprocess.PIPE,text=True)
    q=queue.Queue()
    threading.Thread(target=lambda:q.put(p.stdout.readline()),daemon=True).start()
    try:
        port=int(q.get(timeout=20));return p,f"http://127.0.0.1:{port}"
    except BaseException:
        p.kill();p.wait(timeout=10)
        raise RuntimeError("server startup failed: "+p.stderr.read()[:1000])
def stop(p):
    if p.poll() is None:p.terminate();p.wait(timeout=10)
    p.stdout.close();p.stderr.close()
with tempfile.TemporaryDirectory(prefix="composer-http-pg-") as tmp:
    root=Path(tmp)
    mp=root/"model.json";mp.write_text(json.dumps(model))
    draft=json.loads(subprocess.check_output([str(binary),str(mp),"--postgres"],timeout=20))
    for n,s in draft["files"].items():(root/n).write_text(s,encoding="utf-8")
    assert "BIGINT" in draft["files"]["schema.sql"] and ") STRICT;" not in draft["files"]["schema.sql"]
    server=None
    try:
        docker("run","-d","--rm","--pull=never","--name",name,"--memory=384m","--cpus=1","-p","127.0.0.1::5432","-e","POSTGRES_PASSWORD",image,env={**os.environ,"POSTGRES_PASSWORD":password})
        port=int(docker("port",name,"5432/tcp").split(":")[-1])
        admin=make_conninfo(host="127.0.0.1",port=port,dbname="postgres",user="postgres",password=password,connect_timeout=3)
        for attempt in range(30):
            try:
                with psycopg.connect(admin) as db: db.execute("SELECT 1")
                break
            except psycopg.OperationalError:time.sleep(1)
        else:raise RuntimeError("database not ready")
        with psycopg.connect(admin,autocommit=True) as db:
            db.execute(draft["files"]["schema.sql"])
            db.execute(sql.SQL("CREATE ROLE composer_worker LOGIN NOSUPERUSER NOCREATEDB NOCREATEROLE PASSWORD {}").format(sql.Literal(worker_password)))
            db.execute("REVOKE CREATE ON SCHEMA public FROM PUBLIC")
            db.execute("REVOKE TEMPORARY ON DATABASE postgres FROM PUBLIC")
            db.execute("GRANT USAGE ON SCHEMA public TO composer_worker")
            db.execute("GRANT SELECT,INSERT,UPDATE,DELETE ON ALL TABLES IN SCHEMA public TO composer_worker")
        worker=make_conninfo(host="127.0.0.1",port=port,dbname="postgres",user="composer_worker",password=worker_password)
        server,origin=start(root,worker)
        def expect(path,body,status,result=None):
            got,data=call(origin,path,body)
            assert got==status,(path,got,data)
            if result is not None:assert data==result,(path,data,result)
            return data
        project={"id":1,"label":"O'Reilly"}
        task={"id":2,"project_id":1,"done":False,"label":"first"}
        expect("/api/projects/create",project,200,project)
        expect("/api/projects/create",{"id":-1,"label":"invalid"},409)
        expect("/api/tasks/create",task,200,task)
        expect("/api/tasks/read",{"id":2},200,task)
        task={**task,"done":True}
        expect("/api/tasks/update",task,200,task)
        expect("/api/tasks/by_done",{"limit":10,"offset":0,"match_value":True},200,[task])
        expect("/api/tasks/join_project_id",{"limit":10,"offset":0},200,[{**task,"parent_id":1,"parent_label":"O'Reilly"}])
        expect("/api/projects/remove",{"id":1},409)
        batch="/api/transaction/batch"
        create=lambda t,row:{"path":"/api/"+t+"/create","request":row}
        expect(batch,[create("projects",{"id":3,"label":"rollback"}),create("tasks",{"id":4,"project_id":999,"done":False,"label":"bad"})],409)
        with psycopg.connect(admin) as db:
            assert db.execute("SELECT id,label FROM projects ORDER BY id").fetchall()==[(1,"O'Reilly")]
        p2={"id":3,"label":"committed"};t2={"id":4,"project_id":3,"done":False,"label":"batch"}
        expect(batch,[create("projects",p2),create("tasks",{**t2,"id":3})],409)
        expect(batch,[create("projects",p2),create("tasks",t2)],200,[p2,t2])
        stop(server);server=None
        server,origin=start(root,worker)
        expect("/api/tasks/read",{"id":4},200,t2)
        expect(batch,[{"path":"/api/tasks/remove","request":{"id":4}},{"path":"/api/projects/remove","request":{"id":3}}],200,[{"id":4,"deleted":True},{"id":3,"deleted":True}])
        with psycopg.connect(admin) as db:
            assert db.execute("SELECT id,label FROM projects ORDER BY id").fetchall()==[(1,"O'Reilly")]
            assert db.execute("SELECT id,project_id,done,label FROM tasks ORDER BY id").fetchall()==[(2,1,True,"first")]
        print("PostgreSQL generated HTTP: CRUD, filtering, joins, FK enforcement, batch rollback/commit, service restart, independent rows PASS")
        # Independently verify horizontal application replicas against ONE
        # isolated PostgreSQL database. No production DSN is accessed.
        import contextlib,importlib.util,urllib.request,urllib.error
        from concurrent.futures import ThreadPoolExecutor
        spec=importlib.util.spec_from_file_location("pool",repo/"crates/orchestration/src/pg_replica_pool.py")
        poolmod=importlib.util.module_from_spec(spec);spec.loader.exec_module(poolmod)
        token=uuid.uuid4().hex+uuid.uuid4().hex
        with contextlib.ExitStack() as stack:
            replicas=poolmod.launch(root,2,worker,stack)
            pool=poolmod.Pool(replicas,poolmod.public_routes(root))
            gateway=stack.enter_context(poolmod.server_for(pool,token))
            thread=threading.Thread(target=gateway.serve_forever,daemon=True);thread.start()
            stack.callback(lambda:(gateway.shutdown(),thread.join(10)))
            def routed(path,obj):
                req=urllib.request.Request(f"http://127.0.0.1:{gateway.server_port}"+path,
                    data=json.dumps(obj).encode(),headers={"Content-Type":"application/json","Authorization":"Bearer "+token})
                opener=urllib.request.build_opener(urllib.request.ProxyHandler({}))
                try:r=opener.open(req,timeout=30)
                except urllib.error.HTTPError as e:r=e
                with r:return r.status,json.loads(r.read())
            # Two parallel clients per wave, independent IDs and exact results.
            with ThreadPoolExecutor(max_workers=2) as ex:
                for i in range(100,112,2):
                    rows=[{"id":n,"label":f"project-{n}"} for n in (i,i+1)]
                    futures=[ex.submit(routed,"/api/projects/create",row) for row in rows]
                    assert [f.result() for f in futures]==[(200,row) for row in rows]
                conflict={"id":200,"label":"only-once"}
                fs=[ex.submit(routed,"/api/projects/create",conflict) for _ in range(2)]
                assert sorted(f.result()[0] for f in fs)==[200,409]
            assert all(v>0 for v in pool.counts.values())
            assert routed("/api/projects/read",{"id":200})==(200,conflict)
            # Verify stable idle backend IDs across multiple accepted reads.
            def connection_ids():
                with psycopg.connect(admin) as db:
                    return {r[0] for r in db.execute("SELECT pid FROM pg_stat_activity WHERE usename='composer_worker' AND state='idle'")}
            # A prior unique-key rejection discards its connection. Warm both.
            for i in range(4):assert routed("/api/projects/read",{"id":200})==(200,conflict)
            before=connection_ids()
            assert len(before)>=2
            for i in range(4):assert routed("/api/projects/read",{"id":200})==(200,conflict)
            assert connection_ids()==before
            def factory(index):
                with contextlib.ExitStack() as candidate:
                    r=poolmod.launch(root,1,worker,candidate,index)[0]
                    stack.enter_context(candidate.pop_all())
                    return r
            scaling=poolmod.ScaleController(pool,2,3,factory,lambda r:poolmod.stop(r.process))
            # Controlled pressure input to test actual launch/drain with the
            # real DB. This does not claim a production workload forecast.
            for _ in range(2):
                with pool.lock:pool.saturated+=2
                scaling.tick()
            assert len(pool.replicas)==3
            for _ in range(6):assert routed("/api/projects/read",{"id":200})==(200,conflict)
            assert pool.counts[2]>0
            scaling.tick()
            for _ in range(6):scaling.tick()
            assert len(pool.replicas)==2
            # Fail the first replica; route to the other without replay.
            poolmod.stop(replicas[0].process)
            assert routed("/api/projects/create",{"id":201,"label":"failover"})==(200,{"id":201,"label":"failover"})
            assert routed("/api/projects/read",{"id":100})==(200,{"id":100,"label":"project-100"})
            with psycopg.connect(admin) as db:
                assert db.execute("SELECT id,label FROM projects ORDER BY id").fetchall()==[(1,"O'Reilly")]+[(i,f"project-{i}") for i in range(100,112)]+[(200,"only-once"),(201,"failover")]
                assert db.execute("SELECT id,project_id,done,label FROM tasks ORDER BY id").fetchall()==[(2,1,True,"first")]
        print("PostgreSQL shared persistence: 2 replicas, concurrent inserts, conflicting unique key, failover and independent rows PASS",flush=True)
    finally:
        if server is not None:stop(server)
        subprocess.run(["docker","rm","-f",name],capture_output=True,timeout=30)
