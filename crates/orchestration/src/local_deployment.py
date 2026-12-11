"""Trusted local release manager; appended to the fixed HTTP pipeline library."""
import argparse,hashlib,os,shutil,sqlite3,stat,uuid
from contextlib import contextmanager

def sha(data): return hashlib.sha256(data).hexdigest()
def canonical(value): return json.dumps(value,ensure_ascii=False,sort_keys=True,separators=(",",":"),allow_nan=False).encode("utf-8")
def emit(value): print(json.dumps(value,allow_nan=False),flush=True)
def regular(path,limit=4*LIMIT):
    info=path.lstat()
    if not stat.S_ISREG(info.st_mode) or getattr(info,"st_file_attributes",0)&1024 or info.st_size>limit:
        raise ValueError("invalid release file")
    data=path.read_bytes()
    if len(data)>limit: raise ValueError("release file exceeds limit")
    return data
def directory(path):
    info=path.lstat()
    if not stat.S_ISDIR(info.st_mode) or getattr(info,"st_file_attributes",0)&1024:
        raise ValueError("invalid release directory")
    return path
def checked(root,rel):
    p=root
    for part in rel.split("/")[:-1]: p=directory(p/part)
    return regular(p/rel.split("/")[-1])
def safe_id(value):
    if not isinstance(value,str) or not re.fullmatch("[0-9a-f]{64}",value): raise ValueError("invalid release ID")
    return value
def digest_match(data,digest):
    if sha(data)!=safe_id(digest): raise ValueError("release integrity mismatch")
    return data
def verify_bundle(root,oracle,expected_evidence=None):
    directory(root)
    evbytes=regular(root/"composer-construction-evidence.json",4*LIMIT)
    if expected_evidence is not None: digest_match(evbytes,expected_evidence)
    evidence=json.loads(evbytes,object_pairs_hook=unique)
    rt=evidence["runtime"]; proof=rt["http_pipeline"]
    if evidence["published"] is not True or evidence["application_bundle_verified"] is not True or rt["live_interservice_integration_verified"] is not True or proof["independent_end_to_end_verified"] is not True:
        raise ValueError("verified HTTP bundle required")
    digest_match(canonical(oracle),proof["oracle_sha256"])
    files={"composer-construction-evidence.json":evbytes}
    for name,key in [("architecture-plan.json","architecture_sha256"),("unified-model.json","model_sha256")]:
        files[name]=digest_match(regular(root/name),evidence[key])
    for name,key in [("http-pipeline.json","manifest_sha256"),("http-pipeline.py","driver_sha256")]:
        files[name]=digest_match(regular(root/name),proof[key])
    manifest=load(files["http-pipeline.json"]); validate_manifest(manifest)
    if manifest["steps"]!=proof["routes"]: raise ValueError("manifest evidence mismatch")
    expected_adapters={s["adapter"] for s in manifest["steps"] if s["adapter"] is not None}
    if set(proof["adapter_sha256"])!=expected_adapters: raise ValueError("adapter coverage mismatch")
    for name,digest in proof["adapter_sha256"].items():
        files[name]=digest_match(regular(root/name),digest)
    for s in manifest["steps"]:
        rel=s["service"]+"/"+s["bundle"]
        hashes=rt["stage_proofs"][s["service"]]["source_sha256"]
        if not {"server.py","openapi.json"}.issubset(hashes) or len(hashes)>32: raise ValueError("missing service files")
        for name,digest in hashes.items():
            if not re.fullmatch(r"[a-zA-Z0-9_][a-zA-Z0-9_.-]{0,127}",name): raise ValueError("invalid service file")
            files[rel+"/"+name]=digest_match(checked(root,rel+"/"+name),digest)
    return sha(evbytes),manifest,files
def environment():
    # Standard library only. Do not forward provider tokens, proxy settings,
    # user Python paths or arbitrary environment overrides.
    allowed={"SYSTEMROOT","WINDIR","TEMP","TMP","SYSTEMDRIVE","COMSPEC","PATH"}
    env={k:v for k,v in os.environ.items() if k.upper() in allowed}
    env.update(PYTHONNOUSERSITE="1",PYTHONUTF8="1",PYTHONDONTWRITEBYTECODE="1")
    return env
def dependency_check():
    if sys.version_info<(3,10) or sqlite3.sqlite_version_info<(3,37,0):
        raise ValueError("Python >=3.10 and SQLite >=3.37 required")
    with sqlite3.connect(":memory:") as db:
        db.execute("CREATE TABLE dependency_probe(x INTEGER) STRICT")
        if db.execute("PRAGMA quick_check").fetchall()!=[("ok",)]: raise ValueError("SQLite dependency check failed")
    return {"python":sys.version.split()[0],"sqlite":sqlite3.sqlite_version,"external_packages":0}
def health(ports,processes):
    opener=urllib.request.build_opener(urllib.request.ProxyHandler({}),NoRedirect())
    for service,port in ports.items():
        if processes[service].poll() is not None: raise ValueError("service stopped")
        with opener.open(f"http://127.0.0.1:{port}/health",timeout=5) as response:
            if response.status!=200 or load(response.read(4096))!={"status":"ok","database":"ok"}:
                raise ValueError("service health rejected")
    return len(ports)
def requests_from(oracle):
    if type(oracle) is not dict or set(oracle)!={"cases"} or not 1<=len(oracle["cases"])<=32:
        raise ValueError("invalid deployment acceptance")
    if any(type(c) is not dict or set(c)!={"request","response"} or type(c["request"]) is not dict or type(c["response"]) is not dict for c in oracle["cases"]):
        raise ValueError("invalid deployment acceptance case")
    return [c["request"] for c in oracle["cases"]],[c["response"] for c in oracle["cases"]]
def smoke(root,manifest,oracle,inline=False):
    req,expected=requests_from(oracle)
    waves,roots,sinks=validate_manifest(manifest)
    with tempfile.TemporaryDirectory(prefix="composer-deploy-smoke-") as tmp, ExitStack() as stack:
        ports,processes=start_services(root,manifest,tmp,stack,environment())
        count=health(ports,processes)
        actual=execute_requests(root,req,waves,roots,sinks,ports,inline=inline)
        if actual["responses"]!=expected or actual["http_calls"]!=len(req)*len(ports):
            raise ValueError("deployment acceptance mismatch")
        health(ports,processes)
    return {"healthy_services":count,"http_cases_passed":len(req),"http_calls":actual["http_calls"]}
def atomic_json(path,value):
    temp=path.parent/(".pointer-"+uuid.uuid4().hex)
    try:
        with temp.open("xb") as f:
            f.write(canonical(value));f.flush();os.fsync(f.fileno())
        os.replace(temp,path)
    finally:
        if temp.exists():temp.unlink()
@contextmanager
def locked(root):
    root.mkdir(exist_ok=True)
    directory(root)
    lock=root/".deployment-lock"
    lock.mkdir()
    try:
        releases=root/"releases";releases.mkdir(exist_ok=True);directory(releases)
        yield releases
    finally: lock.rmdir()
def pointer(root):
    p=root/"active.json"
    if not p.exists():return {"active":None,"previous":None}
    value=load(regular(p,LIMIT))
    if set(value)!={"active","previous"}: raise ValueError("invalid release pointer")
    safe_id(value["active"])
    if value["previous"] is not None:safe_id(value["previous"])
    return value
def release(releases,rid):
    r=directory(releases/safe_id(rid))
    bundle=directory(r/"bundle")
    oracle=load(regular(r/"oracle.json",LIMIT))
    _,manifest,files=verify_bundle(bundle,oracle,rid)
    # Reject extra executable/importable content, including reparse points.
    expected=set(files)
    actual=set()
    for parent,dirs,names in os.walk(bundle,followlinks=False):
        for d in dirs: directory(Path(parent)/d)
        for name in names:
            path=Path(parent)/name
            regular(path)
            actual.add(path.relative_to(bundle).as_posix())
    if actual!=expected:raise ValueError("release contains unexpected files")
    data=directory(r/"data")
    for p in data.iterdir():
        if not re.fullmatch(r"service-[0-7]\.sqlite(?:-journal|-wal|-shm)?",p.name):raise ValueError("unexpected data file")
        info=p.lstat()
        if not stat.S_ISREG(info.st_mode) or getattr(info,"st_file_attributes",0)&1024:raise ValueError("invalid data file")
    return bundle,manifest,oracle,data
def ready(releases,rid):
    bundle,manifest,oracle,data=release(releases,rid)
    with ExitStack() as stack:
        ports,processes=start_services(bundle,manifest,data,stack,environment())
        return health(ports,processes)
def install(root,releases,source,oracle):
    prior=pointer(root)
    rid,manifest,files=verify_bundle(source,oracle)
    if rid==prior["active"]:raise ValueError("release already active")
    dest=releases/rid
    if dest.exists():raise ValueError("release already installed; use rollback")
    stage=releases/(".stage-"+uuid.uuid4().hex)
    stage.mkdir()
    moved=False
    try:
        bundle=stage/"bundle";bundle.mkdir();(stage/"data").mkdir()
        for name,data in files.items():
            path=bundle/name;path.parent.mkdir(parents=True,exist_ok=True)
            with path.open("xb") as f:f.write(data)
        (stage/"oracle.json").write_bytes(canonical(oracle))
        metrics=smoke(bundle,manifest,oracle)
        # Provision independent persistent state, not the mutated smoke DB.
        with ExitStack() as stack:
            ports,processes=start_services(bundle,manifest,stage/"data",stack,environment())
            health(ports,processes)
        verify_bundle(bundle,oracle,rid)
        stage.rename(dest);moved=True
        atomic_json(root/"active.json",{"active":rid,"previous":prior["active"]})
        return {"active":rid,"previous":prior["active"],"deployment_verified":True,"health":metrics,"dependencies":dependency_check(),
                "state_scope":"release-specific SQLite; no data migration"}
    except BaseException:
        if moved and pointer(root)["active"]!=rid:shutil.rmtree(dest)
        raise
    finally:
        if stage.exists():shutil.rmtree(stage)
def rollback(root,releases):
    prior=pointer(root)
    rid=prior["previous"]
    if rid is None:raise ValueError("no previous release")
    bundle,manifest,oracle,_=release(releases,rid)
    metrics=smoke(bundle,manifest,oracle)
    ready(releases,rid)
    atomic_json(root/"active.json",{"active":rid,"previous":prior["active"]})
    return {"active":rid,"previous":prior["active"],"rollback_verified":True,"health":metrics}
def serve(root,releases):
    prior=pointer(root)
    rid=prior["active"]
    if rid is None:raise ValueError("no active release")
    # Hold the deployment lock for the session. Roll back only before
    # accepting any traffic. Never replay a possibly committed mutation.
    with ExitStack() as stack:
        def start_active(rid):
            bundle,manifest,_,data=release(releases,rid)
            waves,roots,sinks=validate_manifest(manifest)
            with ExitStack() as launch:
                ports,processes=start_services(bundle,manifest,data,launch,environment())
                count=health(ports,processes)
                stack.enter_context(launch.pop_all())
            return bundle,waves,roots,sinks,ports,processes,count
        try: active=start_active(rid)
        except Exception:
            result=rollback(root,releases)
            rid=result["active"]
            active=start_active(rid)
            emit({"startup_rollback":result})
        bundle,waves,roots,sinks,ports,processes,count=active
        emit({"active":rid,"healthy_services":count,"ports":ports})
        while True:
            line=sys.stdin.buffer.readline(LIMIT+1)
            if not line:break
            value=load(line)
            if value=={"health":True}:
                emit({"healthy_services":health(ports,processes)});continue
            if type(value) is not dict or set(value)!={"requests"} or type(value["requests"]) is not list or not 1<=len(value["requests"])<=32:
                raise ValueError("invalid supervisor request")
            health(ports,processes)
            emit(execute_requests(bundle,value["requests"],waves,roots,sinks,ports))
def main_deployment():
    parser=argparse.ArgumentParser(description="Deploy a trusted Composer HTTP bundle locally")
    parser.add_argument("action",choices=["install","rollback","serve","status"])
    parser.add_argument("root",type=Path)
    parser.add_argument("--bundle",type=Path);parser.add_argument("--oracle",type=Path);parser.add_argument("--oracle-stdin",action="store_true")
    args=parser.parse_args()
    dependency_check()
    if not args.root.is_absolute():raise ValueError("absolute deployment root required")
    root=args.root
    if not root.parent.is_dir():raise ValueError("deployment parent must exist")
    directory(root.parent)
    if args.action=="install":
        if args.bundle is None or (args.oracle is None)==(not args.oracle_stdin):raise ValueError("bundle and exactly one oracle source required")
        if not args.bundle.is_absolute() or (args.oracle is not None and not args.oracle.is_absolute()):raise ValueError("absolute bundle and oracle required")
        if root.resolve()==args.bundle.resolve() or root.resolve().is_relative_to(args.bundle.resolve()) or args.bundle.resolve().is_relative_to(root.resolve()):
            raise ValueError("bundle and deployment root must not overlap")
    elif args.bundle is not None or args.oracle is not None or args.oracle_stdin:raise ValueError("bundle/oracle only for install")
    # Remove inherited secret-bearing environment variables in this dedicated
    # supervisor, including for generated adapter subprocesses.
    env=environment();os.environ.clear();os.environ.update(env)
    with locked(root) as releases:
        if args.action=="install":emit(install(root,releases,args.bundle,load(sys.stdin.buffer.read(LIMIT+1) if args.oracle_stdin else regular(args.oracle,LIMIT))))
        elif args.action=="rollback":emit(rollback(root,releases))
        elif args.action=="status":emit(pointer(root))
        else:serve(root,releases)
if __name__=="__main__":main_deployment()
