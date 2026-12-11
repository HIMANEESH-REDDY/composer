"""Live fenced failover test for owned disposable Docker PostgreSQL 17 clusters.
Uses the same generated HTTP runtime as the native acceptance fixture.
Never promotes an existing database or replays a failed mutation.
"""
import contextlib,json,os,queue,re,subprocess,sys,tempfile,threading,time,uuid
from pathlib import Path
import urllib.request,urllib.error
import psycopg
from psycopg import sql
from psycopg.conninfo import make_conninfo
repo=Path(__file__).resolve().parents[1]
sys.path.insert(0,str(repo/"scripts"))
from publish_relational import call
image=os.environ["COMPOSER_POSTGRES_IMAGE_ID"]
if not re.fullmatch(r"sha256:[0-9a-f]{64}",image):raise ValueError("reviewed local image ID required")
compiler=Path(sys.argv[1]).resolve(strict=True)
suffix=uuid.uuid4().hex
network="composer-ha-net-"+suffix
primary="composer-ha-primary-"+suffix
standby="composer-ha-standby-"+suffix
def docker(*args,env=None,timeout=90,ok=True):
    r=subprocess.run(["docker",*map(str,args)],env=env,capture_output=True,text=True,timeout=timeout)
    if ok and r.returncode:raise RuntimeError("Docker "+str(args[0])+" failed: "+r.stderr[-500:])
    return r.stdout.strip() if ok else r
def remove(name):
    docker("rm","-f","-v",name,ok=False)
def wait(fn,seconds=45):
    until=time.monotonic()+seconds
    while time.monotonic()<until:
        try:
            result=fn()
            if result:return result
        except (psycopg.Error,urllib.error.URLError,OSError):pass
        time.sleep(.25)
    raise TimeoutError("database/service condition not reached")
def query(dsn,statement,args=()):
    with psycopg.connect(dsn,connect_timeout=2,autocommit=True) as db:
        return db.execute(statement,args).fetchall()
def first(dsn,statement,args=()):return query(dsn,statement,args)[0][0]
def host_port(name):return int(docker("port",name,"5432/tcp").splitlines()[0].rsplit(":",1)[1])
def admin(port,pw):
    return make_conninfo(host="127.0.0.1",port=port,dbname="postgres",user="postgres",password=pw)
def stop_service(p):
    if p.poll() is None:p.terminate();p.wait(timeout=10)
    p.stdout.close()
def start_service(bundle,dsn,identity):
    env={k:v for k,v in os.environ.items() if k.upper() in {"SYSTEMROOT","WINDIR","TEMP","TMP","SYSTEMDRIVE","PATH","COMSPEC"}}
    env.update(COMPOSER_POSTGRES_DSN=dsn,COMPOSER_POSTGRES_CLUSTER_ID=identity)
    p=subprocess.Popen([sys.executable,"-I","-B",str(bundle/"server.py")],cwd=bundle,env=env,
        stdout=subprocess.PIPE,stderr=subprocess.DEVNULL,text=True)
    q=queue.Queue(maxsize=1)
    threading.Thread(target=lambda:q.put(p.stdout.readline()),daemon=True).start()
    try:return p,int(q.get(timeout=30))
    except BaseException:stop_service(p);raise
def healthy(origin):
    try:
        with urllib.request.build_opener(urllib.request.ProxyHandler({})).open(origin+"/health",timeout=8) as r:
            return json.loads(r.read())=={"status":"ok","database":"ok"}
    except (urllib.error.URLError,OSError):return False
with tempfile.TemporaryDirectory(prefix="composer-docker-ha-") as tmp,contextlib.ExitStack() as stack:
    root=Path(tmp);bundle=root/"bundle";bundle.mkdir()
    pw=uuid.uuid4().hex;worker_pw=uuid.uuid4().hex;repl_pw=uuid.uuid4().hex
    model={"schema":{"tables":{"notes":{"columns":{"id":{"kind":"integer"},"label":{"kind":"text"}},"primary_key":["id"]}}}}
    mp=root/"model.json";mp.write_text(json.dumps(model))
    draft=json.loads(subprocess.check_output([str(compiler),str(mp),"--postgres"],timeout=30))
    for name,contents in draft["files"].items():(bundle/name).write_text(contents,encoding="utf-8")
    docker("network","create",network)
    stack.callback(lambda:docker("network","rm",network,ok=False))
    stack.callback(remove,primary)
    docker("run","-d","--pull=never","--name",primary,"--network",network,"--network-alias","primary",
        "--memory=384m","--cpus=1","--pids-limit=128","-p","127.0.0.1::5432","-e","POSTGRES_PASSWORD",
        image,"-c","shared_buffers=16MB","-c","wal_level=replica","-c","max_wal_senders=4",
        env={**os.environ,"POSTGRES_PASSWORD":pw})
    p1=host_port(primary);a1=admin(p1,pw)
    wait(lambda:first(a1,"SELECT 1")==1)
    with psycopg.connect(a1,autocommit=True) as db:
        db.execute(draft["files"]["schema.sql"])
        db.execute(sql.SQL("CREATE ROLE composer_worker LOGIN NOSUPERUSER NOCREATEDB NOCREATEROLE PASSWORD {}").format(sql.Literal(worker_pw)))
        db.execute(sql.SQL("CREATE ROLE composer_replicator LOGIN REPLICATION PASSWORD {}").format(sql.Literal(repl_pw)))
        db.execute("REVOKE CREATE ON SCHEMA public FROM PUBLIC")
        db.execute("GRANT USAGE ON SCHEMA public TO composer_worker")
        db.execute("GRANT SELECT,INSERT,UPDATE,DELETE ON ALL TABLES IN SCHEMA public TO composer_worker")
        db.execute("GRANT EXECUTE ON FUNCTION pg_catalog.pg_control_system() TO composer_worker")
    identity=first(a1,"SELECT system_identifier::text FROM pg_control_system()")
    docker("exec","-u","postgres",primary,"sh","-c",
        "printf '\\nhost replication composer_replicator all scram-sha-256\\n' >> \"$PGDATA/pg_hba.conf\"; pg_ctl reload -D \"$PGDATA\"")
    uid=docker("exec",primary,"id","-u","postgres")
    gid=docker("exec",primary,"id","-g","postgres")
    assert uid.isdecimal() and gid.isdecimal()
    stack.callback(remove,standby)
    # Private ephemeral passfile used by basebackup and WAL receiver; the
    # password is not a command argument. Both containers are disposable.
    script=('umask 077; printf "%s\\n" "$COMPOSER_TEST_PASSLINE" > /tmp/composer-repl.pgpass; '
        'unset COMPOSER_TEST_PASSLINE; '
        'pg_basebackup -D "$PGDATA" -R -X stream --no-password '
        '--dbname="host=primary port=5432 user=composer_replicator application_name=composer_standby passfile=/tmp/composer-repl.pgpass sslmode=disable" '
        '&& exec postgres -D "$PGDATA" -c listen_addresses=0.0.0.0 -c shared_buffers=16MB')
    docker("run","-d","--pull=never","--name",standby,"--network",network,"--user","postgres",
        "--memory=384m","--cpus=1","--pids-limit=128","-p","127.0.0.1::5432",
        "--tmpfs",f"/var/lib/postgresql/data:rw,size=192m,uid={uid},gid={gid},mode=0700",
        "-e","COMPOSER_TEST_PASSLINE","--entrypoint","sh",image,"-c",script,
        env={**os.environ,"COMPOSER_TEST_PASSLINE":"primary:5432:replication:composer_replicator:"+repl_pw})
    p2=host_port(standby);a2=admin(p2,pw)
    wait(lambda:first(a2,"SELECT pg_is_in_recovery()") is True)
    assert first(a2,"SELECT system_identifier::text FROM pg_control_system()")==identity
    with psycopg.connect(a1,autocommit=True) as db:
        db.execute("ALTER SYSTEM SET synchronous_standby_names TO 'composer_standby'")
        db.execute("ALTER SYSTEM SET synchronous_commit TO 'remote_apply'")
        db.execute("SELECT pg_reload_conf()")
    wait(lambda:first(a1,"SELECT count(*) FROM pg_stat_replication WHERE application_name='composer_standby' AND sync_state='sync'")==1)
    print("Synchronous physical standby established",flush=True)
    dsn=make_conninfo(host="127.0.0.1,127.0.0.1",port=f"{p1},{p2}",dbname="postgres",user="composer_worker",password=worker_pw,sslmode="disable")
    process,http_port=start_service(bundle,dsn,identity)
    stack.callback(stop_service,process)
    origin=f"http://127.0.0.1:{http_port}"
    before={"id":1,"label":"before failover"}
    assert call(origin,"/api/notes/create",before)==(200,before)
    assert query(a2,"SELECT id,label FROM notes ORDER BY id")==[(1,"before failover")]
    # Explicitly fence the owned primary with Docker stop. Inspect stopped
    # state and restart policy and independently reject its TCP connection.
    docker("stop","-t","15",primary)
    assert docker("inspect","--format","{{.State.Running}}",primary)=="false"
    assert docker("inspect","--format","{{.HostConfig.RestartPolicy.Name}}",primary)=="no"
    try:query(a1,"SELECT 1")
    except psycopg.OperationalError:pass
    else:raise AssertionError("old primary reachable after stop")
    docker("exec","-u","postgres",standby,"sh","-c","pg_ctl promote -w -t 45 -D \"$PGDATA\"")
    wait(lambda:first(a2,"SELECT pg_is_in_recovery()") is False)
    wait(lambda:healthy(origin))
    assert call(origin,"/api/notes/read",{"id":1})==(200,before)
    after={"id":2,"label":"after failover"}
    assert call(origin,"/api/notes/create",after)==(200,after)
    assert query(a2,"SELECT id,label FROM notes ORDER BY id")==[(1,"before failover"),(2,"after failover")]
    assert docker("inspect","--format","{{.State.Running}}",primary)=="false"
    try:bad,_=start_service(bundle,dsn,"1")
    except (ValueError,queue.Empty):pass
    else:stop_service(bad);raise AssertionError("wrong cluster identity accepted")
    print("PASS: real synchronous PostgreSQL replica, stopped/fenced primary, explicit promotion, automatic client reconnection, exact independent rows, wrong-identity refusal",flush=True)
