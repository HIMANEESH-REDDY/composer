"""Opt-in physical PostgreSQL failover acceptance in owned disposable clusters.
Requires explicit native bin directory, generated compiler binary, psycopg.
Never points pg_ctl at caller data directories or promotes a production server.
"""
import argparse,contextlib,json,os,queue,socket,subprocess,sys,tempfile,threading,time,uuid
from pathlib import Path
import psycopg
from psycopg import sql
from psycopg.conninfo import make_conninfo
parser=argparse.ArgumentParser()
parser.add_argument("--bin-dir",type=Path,required=True)
parser.add_argument("--compiler",type=Path,required=True)
a=parser.parse_args()
bins=a.bin_dir.resolve(strict=True)
compiler=a.compiler.resolve(strict=True)
def tool(name):
    p=bins/(name+(".exe" if os.name=="nt" else ""))
    if not p.is_file():raise ValueError("required native PostgreSQL binary missing: "+name)
    return str(p)
for name in ("initdb","pg_ctl","pg_basebackup","postgres"):tool(name)
def cmd(name,*args,env=None,ok=True,timeout=90):
    r=subprocess.run([tool(name),*map(str,args)],env=env,capture_output=True,timeout=timeout)
    if ok and r.returncode:raise RuntimeError(name+" failed (credentials and raw stderr omitted)")
    return r
def port():
    with socket.socket() as s:
        s.bind(("127.0.0.1",0));return s.getsockname()[1]
def wait(fn,seconds=30):
    end=time.monotonic()+seconds
    while time.monotonic()<end:
        try:
            v=fn()
            if v:return v
        except psycopg.Error:pass
        time.sleep(.25)
    raise TimeoutError("independent database condition not reached")
def query(dsn,statement,args=()):
    with psycopg.connect(dsn,connect_timeout=2,autocommit=True) as db:
        return db.execute(statement,args).fetchall()
def qfirst(dsn,statement,args=()):return query(dsn,statement,args)[0][0]
def start_cluster(root,d,listen_port):
    cmd("pg_ctl","start","-w","-t","45","-D",d,"-l",root/(d.name+".log"),
        "-o",f"-p {listen_port} -h 127.0.0.1")
def stop_cluster(d):
    if cmd("pg_ctl","status","-D",d,ok=False).returncode==0:
        cmd("pg_ctl","stop","-w","-t","45","-m","fast","-D",d)
def child_service(bundle,dsn,identity):
    env={k:v for k,v in os.environ.items() if k.upper() in {"SYSTEMROOT","WINDIR","TEMP","TMP","PATH","SYSTEMDRIVE","COMSPEC"}}
    env.update(COMPOSER_POSTGRES_DSN=dsn,COMPOSER_POSTGRES_CLUSTER_ID=identity)
    p=subprocess.Popen([sys.executable,"-I","-B",str(bundle/"server.py")],env=env,
        stdout=subprocess.PIPE,stderr=subprocess.DEVNULL,text=True,cwd=bundle)
    q=queue.Queue(maxsize=1)
    threading.Thread(target=lambda:q.put(p.stdout.readline()),daemon=True).start()
    try:return p,int(q.get(timeout=30))
    except BaseException:p.kill();p.wait(timeout=10);p.stdout.close();raise
def stop_service(p):
    if p.poll() is None:p.terminate();p.wait(timeout=15)
    p.stdout.close()
repo=Path(__file__).resolve().parents[1]
sys.path.insert(0,str(repo/"scripts"))
from publish_relational import call
# Own all cluster state and ephemeral credentials, never use a supplied DSN.
with tempfile.TemporaryDirectory(prefix="composer-native-ha-") as tmp,contextlib.ExitStack() as stack:
    root=Path(tmp);primary=root/"primary";standby=root/"standby";bundle=root/"bundle";bundle.mkdir()
    pw=uuid.uuid4().hex;worker_pw=uuid.uuid4().hex;repl_pw=uuid.uuid4().hex
    pwfile=root/"init-password";pwfile.write_text(pw+"\n");os.chmod(pwfile,0o600)
    cmd("initdb","-D",primary,"-U","postgres","--auth=scram-sha-256","--pwfile",pwfile,"--no-locale","--encoding=UTF8")
    pwfile.unlink()
    p1,p2=port(),port()
    while p2==p1:p2=port()
    stack.callback(stop_cluster,primary)
    start_cluster(root,primary,p1)
    admin1=make_conninfo(host="127.0.0.1",port=p1,dbname="postgres",user="postgres",password=pw)
    admin2=make_conninfo(host="127.0.0.1",port=p2,dbname="postgres",user="postgres",password=pw)
    model={"schema":{"tables":{"notes":{"columns":{"id":{"kind":"integer"},"label":{"kind":"text"}},"primary_key":["id"]}}}}
    mp=root/"model.json";mp.write_text(json.dumps(model))
    draft=json.loads(subprocess.check_output([str(compiler),str(mp),"--postgres"],timeout=30))
    for name,data in draft["files"].items():(bundle/name).write_text(data,encoding="utf-8")
    with psycopg.connect(admin1,autocommit=True) as db:
        db.execute(draft["files"]["schema.sql"])
        db.execute(sql.SQL("CREATE ROLE composer_worker LOGIN NOSUPERUSER NOCREATEDB NOCREATEROLE PASSWORD {}").format(sql.Literal(worker_pw)))
        db.execute(sql.SQL("CREATE ROLE composer_replicator LOGIN REPLICATION PASSWORD {}").format(sql.Literal(repl_pw)))
        db.execute("REVOKE CREATE ON SCHEMA public FROM PUBLIC")
        db.execute("GRANT USAGE ON SCHEMA public TO composer_worker")
        db.execute("GRANT SELECT,INSERT,UPDATE,DELETE ON ALL TABLES IN SCHEMA public TO composer_worker")
        db.execute("GRANT EXECUTE ON FUNCTION pg_catalog.pg_control_system() TO composer_worker")
    identity=qfirst(admin1,"SELECT system_identifier::text FROM pg_control_system()")
    # pg_basebackup -R writes recovery configuration; use a private password file
    # rather than placing a credential in process arguments.
    passfile=root/"replication.pgpass";passfile.write_text(f"127.0.0.1:{p1}:replication:composer_replicator:{repl_pw}\n")
    os.chmod(passfile,0o600)
    repl=make_conninfo(host="127.0.0.1",port=p1,user="composer_replicator",application_name="composer_standby",passfile=str(passfile),sslmode="disable")
    cmd("pg_basebackup","-D",standby,"-R","-X","stream","--dbname",repl,"--no-password")
    stack.callback(stop_cluster,standby)
    start_cluster(root,standby,p2)
    wait(lambda:qfirst(admin2,"SELECT pg_is_in_recovery()") is True)
    assert qfirst(admin2,"SELECT system_identifier::text FROM pg_control_system()")==identity
    with psycopg.connect(admin1,autocommit=True) as db:
        db.execute("ALTER SYSTEM SET synchronous_standby_names TO 'composer_standby'")
        db.execute("ALTER SYSTEM SET synchronous_commit TO 'remote_apply'")
        db.execute("SELECT pg_reload_conf()")
    wait(lambda:qfirst(admin1,"SELECT count(*) FROM pg_stat_replication WHERE application_name='composer_standby' AND sync_state='sync'")==1)
    dsn=make_conninfo(host="127.0.0.1,127.0.0.1",port=f"{p1},{p2}",dbname="postgres",user="composer_worker",password=worker_pw,sslmode="disable")
    process,http_port=child_service(bundle,dsn,identity)
    stack.callback(stop_service,process)
    origin=f"http://127.0.0.1:{http_port}"
    def expect(path,body,result):
        assert call(origin,path,body)==(200,result)
    row={"id":1,"label":"before failover"}
    expect("/api/notes/create",row,row)
    assert query(admin2,"SELECT id,label FROM notes ORDER BY id")==[(1,"before failover")]
    # Fencing is explicit and applies ONLY to the owned test primary.
    stop_cluster(primary)
    assert cmd("pg_ctl","status","-D",primary,ok=False).returncode!=0
    try:query(admin1,"SELECT 1")
    except psycopg.OperationalError:pass
    else:raise AssertionError("old test primary still accepting connections")
    cmd("pg_ctl","promote","-w","-t","45","-D",standby)
    wait(lambda:qfirst(admin2,"SELECT pg_is_in_recovery()") is False)
    # First health probe may discard the disconnected session; only health is
    # retried, never the mutation.
    import urllib.request,urllib.error
    def healthy():
        try:
            with urllib.request.build_opener(urllib.request.ProxyHandler({})).open(origin+"/health",timeout=8) as r:
                return json.loads(r.read())=={"status":"ok","database":"ok"}
        except (OSError,urllib.error.URLError):return False
    wait(healthy,45)
    expect("/api/notes/read",{"id":1},row)
    after={"id":2,"label":"after failover"}
    expect("/api/notes/create",after,after)
    assert query(admin2,"SELECT id,label FROM notes ORDER BY id")==[(1,"before failover"),(2,"after failover")]
    # Wrong system identifier must prevent startup, no writes to unrelated DB.
    try:bad,_=child_service(bundle,dsn,"1")
    except (ValueError,queue.Empty):pass
    else:stop_service(bad);raise AssertionError("wrong cluster identity admitted")
    print("PASS: actual synchronous standby, fenced test-primary stop, explicit promotion, client reconnect, exact independent rows")
