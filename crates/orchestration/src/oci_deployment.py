"""Trusted OCI packager and explicitly scoped Docker/Kubernetes smoke driver."""
import time
IMAGE=r"[a-z0-9][a-z0-9./:_-]{0,180}@sha256:[0-9a-f]{64}"
NAME=r"[a-z0-9](?:[a-z0-9-]{0,49}[a-z0-9])?"
def image_ref(s):
    if not re.fullmatch(IMAGE,s) or ".." in s:raise ValueError("digest-pinned image required")
    return s
def resource_name(s):
    if not re.fullmatch(NAME,s):raise ValueError("invalid resource name")
    return s
def dockerfile(base):
    return f"""FROM {image_ref(base)}
WORKDIR /app
RUN mkdir -p /data && chown 10001:10001 /data
COPY --chown=0:0 bundle /app/bundle
COPY --chown=0:0 runtime.py /app/runtime.py
ENV PYTHONDONTWRITEBYTECODE=1 PYTHONUNBUFFERED=1
USER 10001:10001
ENTRYPOINT ["python","-I","-B","/app/runtime.py"]
CMD ["smoke"]
"""
def runtime_for(inline):
    if type(inline) is not bool:raise ValueError("invalid optimization selection")
    return CONTAINER_RUNTIME.replace("\nOPTIMIZED_ADAPTERS=False\n","\nOPTIMIZED_ADAPTERS=True\n",1).encode("utf-8") if inline else CONTAINER_RUNTIME.encode("utf-8")

def package(source,oracle,dest,base,optimize=False,pairs=3):
    if not all(p.is_absolute() for p in [source,dest]):raise ValueError("absolute source and destination required")
    directory(dest.parent)
    if dest.exists() or dest.resolve().is_relative_to(source.resolve()) or source.resolve().is_relative_to(dest.resolve()):
        raise ValueError("fresh nonoverlapping package destination required")
    rid,manifest,files=verify_bundle(source,oracle)
    report=profile_bundle(source,oracle,pairs) if optimize else None
    inline=report is not None and report["gate"]["admitted"]
    if report is not None and report["release"]!=rid:raise ValueError("profile release changed")
    runtime=runtime_for(inline)
    content={"Dockerfile":dockerfile(base).encode(),"runtime.py":runtime,
        ".dockerignore":b"**\n!Dockerfile\n!runtime.py\n!bundle\n!bundle/**\n"}
    content.update({"bundle/"+p:b for p,b in files.items()})
    proof={"version":1,"release":rid,"base":base,"oracle_sha256":sha(canonical(oracle)),
        "service_count":len(manifest["steps"]),"files":{p:sha(b) for p,b in sorted(content.items())},
        "image_verified":False,"cloud_verified":False,"optimized_adapters":inline,"performance":report}
    stage=dest.parent/(".oci-stage-"+uuid.uuid4().hex)
    stage.mkdir()
    try:
        for name,data in content.items():
            path=stage/name;path.parent.mkdir(parents=True,exist_ok=True);path.write_bytes(data)
        (stage/"package.json").write_bytes(canonical(proof))
        if dest.exists():raise ValueError("package destination appeared")
        stage.rename(dest)
    finally:
        if stage.exists():shutil.rmtree(stage)
    return proof
def check_package(root,oracle):
    directory(root);proof=load(regular(root/"package.json",LIMIT))
    safe_id(proof["release"]);image_ref(proof["base"])
    rid,manifest,files=verify_bundle(directory(root/"bundle"),oracle,proof["release"])
    report=proof.get("performance")
    inline=proof.get("optimized_adapters",False)
    if type(inline) is not bool:raise ValueError("invalid optimization selection")
    if report is not None:
        if report["release"]!=rid or report["oracle_sha256"]!=sha(canonical(oracle)) or not 3<=len(report["baseline"])==len(report["candidate"])<=7:
            raise ValueError("performance evidence identity mismatch")
        gate=performance_gate(report["baseline"],report["candidate"])
        if gate!=report["gate"] or gate["admitted"]!=inline:raise ValueError("performance gate mismatch")
    elif inline:raise ValueError("optimization requires profiling evidence")
    content={"Dockerfile":dockerfile(proof["base"]).encode(),"runtime.py":runtime_for(inline),
        ".dockerignore":b"**\n!Dockerfile\n!runtime.py\n!bundle\n!bundle/**\n"}
    content.update({"bundle/"+p:b for p,b in files.items()})
    hashes={p:sha(b) for p,b in content.items()}
    if hashes!=proof["files"] or proof["oracle_sha256"]!=sha(canonical(oracle)) or proof["service_count"]!=len(manifest["steps"]):
        raise ValueError("package proof mismatch")
    actual=set()
    for parent,dirs,names in os.walk(root,followlinks=False):
        for d in dirs:directory(Path(parent)/d)
        for n in names:
            p=Path(parent)/n;rel=p.relative_to(root).as_posix()
            if rel!="package.json":
                if rel not in hashes or sha(regular(p))!=hashes[rel]:raise ValueError("unexpected or changed package file")
                actual.add(rel)
    if actual!=set(hashes):raise ValueError("missing package file")
    return proof
def command(argv,timeout=120,payload=None):
    result=subprocess.run(argv,input=payload,stdout=subprocess.PIPE,stderr=subprocess.PIPE,timeout=timeout)
    if result.returncode:raise ValueError(f"{argv[0]} {argv[1]} failed: "+result.stderr.decode(errors="replace")[-700:])
    if len(result.stdout)>4*LIMIT:raise ValueError("tool output exceeds bound")
    return result.stdout
def verify_result(result,proof,oracle):
    req,_=requests_from(oracle);health=result["health"]
    if result["container_acceptance_verified"] is not True or result["release"]!=proof["release"] or result["oracle_sha256"]!=proof["oracle_sha256"] or health!={"healthy_services":proof["service_count"],"http_cases_passed":len(req),"http_calls":len(req)*proof["service_count"]}:
        raise ValueError("independent container result mismatch")
    return result
def docker_flags():
    return ["--network","none","--read-only","--tmpfs","/tmp:rw,noexec,nosuid,nodev,size=64m",
        "--user","10001:10001","--cap-drop","ALL","--security-opt","no-new-privileges",
        "--pids-limit","128","--memory","512m","--cpus","2","--init"]
def build_image(root,oracle):
    proof=check_package(root,oracle)
    context=command(["docker","context","show"]).decode().strip()
    if context not in ("default","desktop-linux"):raise ValueError("local Docker context required")
    endpoint=json.loads(command(["docker","context","inspect",context]))[0]["Endpoints"]["docker"]["Host"]
    if endpoint not in ("npipe:////./pipe/docker_engine","npipe:////./pipe/dockerDesktopLinuxEngine","unix:///var/run/docker.sock"):
        raise ValueError("local Docker socket required")
    if os.environ.get("DOCKER_HOST") or os.environ.get("DOCKER_CONTEXT"):
        raise ValueError("explicit Docker environment overrides unsupported")

    command(["docker","image","inspect",proof["base"]])
    tag="composer-verified:"+proof["release"][:24]+"-"+uuid.uuid4().hex[:8]
    command(["docker","build","--network","none","--pull=false","--tag",tag,str(root)],timeout=300)
    ident=command(["docker","image","inspect","--format","{{.Id}}",tag]).decode().strip()
    if not re.fullmatch("sha256:[0-9a-f]{64}",ident):raise ValueError("invalid built image ID")
    name="composer-smoke-"+uuid.uuid4().hex
    try:
        result=load(command(["docker","run","--pull=never","--rm","-i","--name",name,*docker_flags(),ident,"smoke"],
            timeout=600,payload=canonical(oracle)))
        verified=verify_result(result,proof,oracle)
    finally:
        # Only remove the random container owned by this invocation, if any.
        subprocess.run(["docker","rm","-f",name],stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL,timeout=30)
    check_package(root,oracle)
    return ident,verified
def deploy(root,oracle):
    ident,result=build_image(root,oracle)
    volume="composer-data-"+uuid.uuid4().hex
    command(["docker","volume","create","--label","composer.release="+result["release"],volume])
    name="composer-run-"+uuid.uuid4().hex
    emit({"image_id":ident,"volume":volume,"container":name,"smoke":result,"mode":"foreground private session"})
    # The new volume is deliberately retained after exit for recovery.
    # No existing volumes, containers or user applications are modified.
    try:
        status=subprocess.run(["docker","run","--pull=never","--rm","-i","--name",name,*docker_flags(),
            "--mount","type=volume,source="+volume+",target=/data",ident,"serve"]).returncode
        if status:raise ValueError("container session failed; volume retained")
    finally:
        subprocess.run(["docker","rm","-f",name],stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL,timeout=30)
def cloud_job(proof,image,namespace,name,secret):
    # A private, finite acceptance workload. It is not a public web service.
    image_ref(image);resource_name(namespace);resource_name(name);resource_name(secret)
    return {"apiVersion":"batch/v1","kind":"Job","metadata":{"name":name,"namespace":namespace,"labels":{"app.kubernetes.io/managed-by":"composer"}},
        "spec":{"backoffLimit":0,"activeDeadlineSeconds":600,"ttlSecondsAfterFinished":3600,"template":{"metadata":{"labels":{"app":"composer-smoke"}},
        "spec":{"restartPolicy":"Never","automountServiceAccountToken":False,"enableServiceLinks":False,
        "securityContext":{"runAsNonRoot":True,"runAsUser":10001,"runAsGroup":10001,"seccompProfile":{"type":"RuntimeDefault"}},
        "containers":[{"name":"acceptance","image":image,"imagePullPolicy":"IfNotPresent","args":["smoke","--oracle-file","/oracle/oracle.json"],
        "securityContext":{"allowPrivilegeEscalation":False,"readOnlyRootFilesystem":True,"capabilities":{"drop":["ALL"]}},
        "resources":{"requests":{"cpu":"100m","memory":"128Mi"},"limits":{"cpu":"2","memory":"512Mi"}},
        "volumeMounts":[{"name":"scratch","mountPath":"/tmp"},{"name":"oracle","mountPath":"/oracle","readOnly":True}]}],
        "volumes":[{"name":"scratch","emptyDir":{"sizeLimit":"64Mi"}},{"name":"oracle","secret":{"secretName":secret,"items":[{"key":"oracle.json","path":"oracle.json"}]}}]}}}}
def main_oci():
    parser=argparse.ArgumentParser(description="Package and verify private Composer containers")
    parser.add_argument("action",choices=["package","profile","resource-plan","verify","deploy","cloud-plan","cloud-verify","production-plan","production-deploy","production-rollback","production-monitor"])
    parser.add_argument("--package",required=True,type=Path);parser.add_argument("--oracle",required=True,type=Path)
    parser.add_argument("--bundle",type=Path);parser.add_argument("--base")
    parser.add_argument("--image");parser.add_argument("--namespace");parser.add_argument("--secret");parser.add_argument("--context")
    parser.add_argument("--app");parser.add_argument("--token-secret");parser.add_argument("--storage-class");parser.add_argument("--storage-gib",type=int,default=1)
    parser.add_argument("--samples",type=int,default=1);parser.add_argument("--interval",type=int,default=5)
    parser.add_argument("--optimize",action="store_true");parser.add_argument("--pairs",type=int,default=3)
    parser.add_argument("--usage",type=Path)
    a=parser.parse_args()
    if not a.package.is_absolute() or not a.oracle.is_absolute():raise ValueError("absolute package/oracle required")
    oracle=load(regular(a.oracle,LIMIT));requests_from(oracle)
    if a.optimize and a.action!="package":raise ValueError("--optimize is for package only")
    if a.action=="package":
        if a.bundle is None or a.base is None:raise ValueError("bundle and pinned base required")
        emit(package(a.bundle,oracle,a.package,a.base,a.optimize,a.pairs));return
    proof=check_package(a.package,oracle)
    if a.action=="profile":emit(profile_bundle(a.package/"bundle",oracle,a.pairs));return
    if a.action=="resource-plan":
        if a.usage is None or not a.usage.is_absolute():raise ValueError("absolute usage sample file required")
        emit(resource_plan(proof,load(regular(a.usage,LIMIT))));return
    if a.action=="verify":
        ident,verified=build_image(a.package,oracle);emit({"image_id":ident,"smoke":verified});return
    if a.action=="deploy":deploy(a.package,oracle);return
    if a.action.startswith("production-"):
        if not a.app or not a.namespace:raise ValueError("explicit application and namespace required")
        app_name(a.app);resource_name(a.namespace)
        if a.action not in ("production-rollback","production-monitor"):
            if not all([a.image,a.secret,a.token_secret,a.storage_class]):raise ValueError("pinned image, existing oracle/token Secrets and storage class required")
            resource_name(a.secret)
            if a.secret==a.token_secret:raise ValueError("separate acceptance and gateway Secrets required")
            plan=production_plan(proof,a.image,a.namespace,a.app,a.token_secret,a.storage_class,a.storage_gib)
            if a.action=="production-plan":emit(plan);return
        if not a.context or not re.fullmatch(r"[A-Za-z0-9_.:@/-]{1,160}",a.context) or a.context.startswith("-"):
            raise ValueError("explicit Kubernetes context required")
        prefix=["kubectl","--context",a.context,"--namespace",a.namespace]
        if a.action=="production-monitor":production_monitor(prefix,a.app,a.samples,a.interval);return
        if a.action=="production-rollback":emit(production_rollback(prefix,a.app));return
        emit(production_apply(prefix,proof,oracle,plan,a.app,a.namespace,a.image,a.secret));return
    if not all([a.image,a.namespace,a.secret]):raise ValueError("explicit image digest, namespace and existing oracle Secret required")
    name="composer-smoke-"+uuid.uuid4().hex[:16]
    job=cloud_job(proof,a.image,a.namespace,name,a.secret)
    if a.action=="cloud-plan":
        emit({"job":job,"expected_release":proof["release"],"expected_oracle_sha256":proof["oracle_sha256"],"cloud_verified":False});return
    if not a.context or not re.fullmatch(r"[A-Za-z0-9_.:@/-]{1,160}",a.context) or a.context.startswith("-"):
        raise ValueError("explicit Kubernetes context required")
    prefix=["kubectl","--context",a.context,"--namespace",a.namespace]
    # No namespace/cluster creation, registry push, service exposure or Secret
    # creation. Only an explicitly requested, uniquely named finite Job.
    command([*prefix,"create","-f","-"],payload=canonical(job))
    try:
        command([*prefix,"wait","--for=condition=complete","job/"+name,"--timeout=600s"],timeout=620)
        result=load(command([*prefix,"logs","job/"+name],timeout=30))
        emit({"job":name,"namespace":a.namespace,"image":a.image,"cloud_smoke_verified":True,"smoke":verify_result(result,proof,oracle)})
    finally:
        command([*prefix,"delete","job",name,"--ignore-not-found=true","--wait=false"],timeout=30)
if __name__=="__main__":main_oci()
