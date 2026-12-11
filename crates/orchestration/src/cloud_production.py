"""Explicitly targeted private Kubernetes release provisioning.
No cluster creation, secret creation, public ingress or migration."""
MANAGED="app.kubernetes.io/managed-by"
APP="composer.dev/application"
VERSION="composer.dev/version"
RELEASE="composer.dev/release"
PREVIOUS="composer.dev/previous"
COUNT="composer.dev/service-count"
IMAGE_PIN="composer.dev/image"
def app_name(value):
    if not re.fullmatch(r"[a-z][a-z0-9-]{0,22}[a-z0-9]",value):raise ValueError("application name must be 2-24 DNS characters")
    return value
def release_version(app,release,image):
    return app+"-"+sha(canonical([safe_id(release),image_ref(image)]))[:16]
def production_plan(proof,image,namespace,app,token_secret,storage_class,storage_gib):
    app_name(app);resource_name(namespace);resource_name(token_secret);resource_name(storage_class)
    if type(storage_gib) is not int or not 1<=storage_gib<=20:raise ValueError("storage must be 1-20 GiB")
    release=safe_id(proof["release"]);image_ref(image)
    version=release_version(app,release,image)
    labels={MANAGED:"composer",APP:app,VERSION:version}
    annotations={RELEASE:release,COUNT:str(proof["service_count"]),IMAGE_PIN:image}
    def meta(name):return {"name":name,"namespace":namespace,"labels":labels.copy(),"annotations":annotations.copy()}
    selector={APP:app,VERSION:version}
    security={"allowPrivilegeEscalation":False,"readOnlyRootFilesystem":True,"capabilities":{"drop":["ALL"]}}
    probe={"httpGet":{"path":"/health","port":8080},"timeoutSeconds":10,"periodSeconds":5}
    pvc={"apiVersion":"v1","kind":"PersistentVolumeClaim","metadata":meta(version),
         "spec":{"accessModes":["ReadWriteOnce"],"storageClassName":storage_class,
                 "resources":{"requests":{"storage":f"{storage_gib}Gi"}}}}
    policy={"apiVersion":"networking.k8s.io/v1","kind":"NetworkPolicy","metadata":meta(version),
        "spec":{"podSelector":{"matchLabels":selector},"policyTypes":["Ingress","Egress"],
            "ingress":[{"from":[{"podSelector":{"matchLabels":{"composer.dev/client":app}}}],
                        "ports":[{"protocol":"TCP","port":8080}]}],"egress":[]}}
    deployment={"apiVersion":"apps/v1","kind":"Deployment","metadata":meta(version),
        "spec":{"replicas":1,"strategy":{"type":"Recreate"},"selector":{"matchLabels":selector},
        "progressDeadlineSeconds":600,"template":{"metadata":{"labels":labels.copy(),"annotations":annotations.copy()},
        "spec":{"automountServiceAccountToken":False,"enableServiceLinks":False,"terminationGracePeriodSeconds":30,
          "securityContext":{"runAsNonRoot":True,"runAsUser":10001,"runAsGroup":10001,"fsGroup":10001,
              "fsGroupChangePolicy":"OnRootMismatch","seccompProfile":{"type":"RuntimeDefault"}},
          "containers":[{"name":"gateway","image":image,"imagePullPolicy":"IfNotPresent",
            "args":["gateway","--release",release],"ports":[{"name":"http","containerPort":8080}],
            "securityContext":security,"resources":{"requests":{"cpu":"100m","memory":"128Mi"},
                "limits":{"cpu":"2","memory":"512Mi"}},
            "startupProbe":{**probe,"failureThreshold":60},
            "readinessProbe":{**probe,"failureThreshold":3},
            "volumeMounts":[{"name":"data","mountPath":"/data"},{"name":"scratch","mountPath":"/tmp"},
                            {"name":"auth","mountPath":"/config","readOnly":True}]}],
          "volumes":[{"name":"data","persistentVolumeClaim":{"claimName":version}},
            {"name":"scratch","emptyDir":{"sizeLimit":"64Mi"}},
            {"name":"auth","secret":{"secretName":token_secret,"defaultMode":288,
                                     "items":[{"key":"token","path":"token"}]}}]}}}}
    service={"apiVersion":"v1","kind":"Service",
        "metadata":{"name":app,"namespace":namespace,"labels":{MANAGED:"composer",APP:app},
            "annotations":{PREVIOUS:""}},
        "spec":{"type":"ClusterIP","selector":selector,"ports":[{"name":"http","port":8080,"targetPort":8080,"protocol":"TCP"}]}}
    return {"release":release,"version":version,"resources":[pvc,policy,deployment],"service":service,
        "cloud_verified":False,"data_migration":False}

def kget(prefix,kind,name=None,extra=()):
    args=[*prefix,"get",kind]
    if name:args.append(name)
    raw=command([*args,*extra,"--ignore-not-found","-o","json"],timeout=30)
    return json.loads(raw) if raw.strip() else None
def validate_service(s,app):
    if s is None:return None
    meta=s["metadata"];spec=s["spec"]
    if meta["name"]!=app or meta.get("labels",{}).get(MANAGED)!="composer" or meta["labels"].get(APP)!=app:
        raise ValueError("refusing unowned stable service")
    if spec.get("type")!="ClusterIP" or spec.get("externalIPs") or spec.get("externalName") or spec.get("clusterIP") in (None,"None"):
        raise ValueError("stable service is not private ClusterIP")
    if len(spec["ports"])!=1 or spec["ports"][0]["port"]!=8080 or spec["ports"][0]["targetPort"]!=8080:
        raise ValueError("unexpected stable service port")
    sel=spec.get("selector",{})
    if set(sel)!={APP,VERSION} or sel[APP]!=app or not re.fullmatch(re.escape(app)+r"-[0-9a-f]{16}",sel[VERSION]):
        raise ValueError("unexpected stable service selector")
    prior=meta.get("annotations",{}).get(PREVIOUS,"")
    if prior and not re.fullmatch(re.escape(app)+r"-[0-9a-f]{16}",prior):raise ValueError("invalid previous release")
    if not meta.get("resourceVersion"):raise ValueError("missing service resourceVersion")
    return sel[VERSION]
def release_deployment(prefix,app,version):
    resource_name(version)
    d=kget(prefix,"deployment",version)
    if d is None:raise ValueError("release deployment missing")
    m=d["metadata"];spec=d["spec"];a=m.get("annotations",{})
    labels=m.get("labels",{})
    if labels.get(MANAGED)!="composer" or labels.get(APP)!=app or labels.get(VERSION)!=version:
        raise ValueError("unowned release deployment")
    release=safe_id(a[RELEASE]);image=image_ref(a[IMAGE_PIN]);count=int(a[COUNT])
    if not 2<=count<=8 or version!=release_version(app,release,image) or spec["replicas"]!=1:
        raise ValueError("invalid release metadata")
    pod=spec["template"]["spec"]
    if len(pod["containers"])!=1 or pod["containers"][0]["image"]!=image or pod["containers"][0]["args"]!=["gateway","--release",release]:
        raise ValueError("release deployment drift")
    if spec["selector"]["matchLabels"]!={APP:app,VERSION:version}:
        raise ValueError("release selector drift")
    return release,count
def ready_release(prefix,app,version):
    release,count=release_deployment(prefix,app,version)
    command([*prefix,"rollout","status","deployment/"+version,"--timeout=600s"],timeout=620)
    # Probe the selected release directly, not merely the deployment status.
    code='import urllib.request;print(urllib.request.build_opener(urllib.request.ProxyHandler({})).open("http://127.0.0.1:8080/health",timeout=10).read(4096).decode())'
    result=load(command([*prefix,"exec","deployment/"+version,"-c","gateway","--","python","-I","-B","-c",code],timeout=30))
    if result!={"status":"ok","release":release,"healthy_services":count}:
        raise ValueError("independent gateway health mismatch")
    return result
def wait_endpoints(prefix,app,version):
    # Kubernetes reports the ready target pods. This checks routing selection,
    # not a client-to-Service TCP connection or cloud network policy enforcement.
    for attempt in range(20):
        pods=kget(prefix,"pods",extra=("-l",APP+"="+app+","+VERSION+"="+version))["items"]
        uids={p["metadata"]["uid"] for p in pods if p["metadata"].get("deletionTimestamp") is None and
              any(c["type"]=="Ready" and c["status"]=="True" for c in p["status"].get("conditions",[]))}
        slices=kget(prefix,"endpointslices",extra=("-l","kubernetes.io/service-name="+app))["items"]
        targets=[e.get("targetRef",{}).get("uid") for sl in slices for e in sl["endpoints"]
                 if e.get("conditions",{}).get("ready") is True]
        if len(uids)==1 and targets and set(targets)==uids:return
        time.sleep(1)
    raise ValueError("stable service endpoint verification failed")
def switch_service(prefix,app,old,version,previous):
    current=validate_service(old,app)
    patch=[{"op":"test","path":"/metadata/resourceVersion","value":old["metadata"]["resourceVersion"]},
           {"op":"test","path":"/spec/selector","value":{APP:app,VERSION:current}},
           {"op":"replace","path":"/spec/selector","value":{APP:app,VERSION:version}},
           {"op":"add","path":"/metadata/annotations","value":{**old["metadata"].get("annotations",{}),PREVIOUS:previous}}]
    command([*prefix,"patch","service",app,"--type=json","-p",canonical(patch).decode()],timeout=30)
def activate(prefix,app,old,version,service):
    disabled=app+"-"+"0"*16
    before=validate_service(old,app)
    previous=None if before==disabled else before
    if before==version:raise ValueError("release already active")
    try:
        if old is None:
            command([*prefix,"create","-f","-"],payload=canonical(service))
        else:switch_service(prefix,app,old,version,previous or "")
        wait_endpoints(prefix,app,version)
        return {"active":version,"previous":previous,"endpoint_selection_verified":True}
    except Exception as failure:
        # A timed-out write can have committed. Re-read the actual pointer
        # and only repair our candidate selection, with resourceVersion CAS.
        current=kget(prefix,"service",app)
        observed=validate_service(current,app)
        if observed==before:raise
        if observed!=version:raise ValueError("activation failed; routing changed concurrently") from failure
        if previous:
            ready_release(prefix,app,previous)
            switch_service(prefix,app,current,previous,version)
            wait_endpoints(prefix,app,previous)
            raise ValueError("activation failed; prior release restored") from failure
        switch_service(prefix,app,current,disabled,"")
        raise ValueError("activation failed; initial service disabled") from failure
def production_apply(prefix,proof,oracle,plan,app,namespace,image,oracle_secret):
    old=kget(prefix,"service",app)
    previous=validate_service(old,app)
    version=plan["version"]
    if previous==version:raise ValueError("release already active")
    if previous and previous!=app+"-"+"0"*16:ready_release(prefix,app,previous)
    # A finite acceptance job uses disposable state, not the persistent volume.
    name="composer-smoke-"+uuid.uuid4().hex[:16]
    job=cloud_job(proof,image,namespace,name,oracle_secret)
    command([*prefix,"create","-f","-"],payload=canonical(job))
    try:
        command([*prefix,"wait","--for=condition=complete","job/"+name,"--timeout=600s"],timeout=620)
        acceptance=verify_result(load(command([*prefix,"logs","job/"+name],timeout=30)),proof,oracle)
    finally:
        command([*prefix,"delete","job",name,"--ignore-not-found=true","--wait=false"],timeout=30)
    # Create-only names. Never adopt an existing PVC or modify an existing
    # deployment. On failure retain the candidate resources and its data.
    for obj in plan["resources"]:
        command([*prefix,"create","-f","-"],payload=canonical(obj))
    observed=ready_release(prefix,app,version)
    routing=activate(prefix,app,old,version,plan["service"])
    return {**routing,"cloud_release_verified":True,"smoke":acceptance,"gateway_health":observed,
        "retained_resources":True,"scope":"private ClusterIP release; no migration or TLS termination"}
def production_rollback(prefix,app):
    old=kget(prefix,"service",app)
    current=validate_service(old,app)
    if current is None:raise ValueError("no stable release")
    target=old["metadata"].get("annotations",{}).get(PREVIOUS,"")
    if not target or target==current or target==app+"-"+"0"*16:raise ValueError("no previous release")
    health_result=ready_release(prefix,app,target)
    result=activate(prefix,app,old,target,None)
    return {**result,"rollback_verified":True,"gateway_health":health_result}

def production_sample(prefix,app):
    """Observe the currently selected release; no Kubernetes write operations."""
    try:
        service=kget(prefix,"service",app)
        version=validate_service(service,app)
        if version is None or version==app+"-"+"0"*16:
            return {"status":"unavailable","diagnosis":"no_active_release"}
        release,count=release_deployment(prefix,app,version)
    except Exception:
        return {"status":"unknown","diagnosis":"control_plane_or_release_validation_failed"}
    result={"version":version,"release":release}
    try:
        pods=kget(prefix,"pods",extra=("-l",APP+"="+app+","+VERSION+"="+version))["items"]
        ready=[p for p in pods if p["metadata"].get("deletionTimestamp") is None and
            any(c["type"]=="Ready" and c["status"]=="True" for c in p["status"].get("conditions",[]))]
        result["ready_pods"]=len(ready)
        result["pod_restarts"]=sum(max(0,int(c.get("restartCount",0))) for p in pods
            for c in p["status"].get("containerStatuses",[]) if c.get("name")=="gateway")
        # Read the existing mounted token only within the pod process, never
        # through the Kubernetes API or as a command-line credential.
        code=('from pathlib import Path;import urllib.request;'
              'token=Path("/config/token").read_text().strip();'
              'request=urllib.request.Request("http://127.0.0.1:8080/metrics",headers={"Authorization":"Bearer "+token});'
              'print(urllib.request.build_opener(urllib.request.ProxyHandler({})).open(request,timeout=10).read(1048577).decode())')
        snapshot=load(command([*prefix,"exec","deployment/"+version,"-c","gateway","--","python","-I","-B","-c",code],timeout=30))
        if snapshot["release"]!=release or len(snapshot["services"])!=count:
            raise ValueError("telemetry identity mismatch")
        if type(snapshot["mutation_fenced"]) is not bool or snapshot["health"] not in ("healthy","degraded","starting"):
            raise ValueError("invalid runtime telemetry")
        allowed={"elevated_error_rate","elevated_latency","service_health_degraded"}
        if not isinstance(snapshot["anomalies"],list) or any(a not in allowed for a in snapshot["anomalies"]):
            raise ValueError("unknown anomaly")
        def counter(value):
            if type(value) is not int or not 0<=value<=2**63-1:raise ValueError("invalid counter")
            return value
        services={}
        for name,metrics in snapshot["services"].items():
            if not re.fullmatch(r"inferred-[a-z0-9-]{1,128}",name):raise ValueError("invalid service identity")
            services[name]={k:counter(metrics[k]) for k in ("calls","errors","latency_ms_sum")}
        result.update(requests=counter(snapshot["requests"]),errors=counter(snapshot["errors"]),
            restart_attempts=counter(snapshot["restart_attempts"]),anomalies=snapshot["anomalies"],services=services)
        diagnoses={"none","child_process_exit","health_probe_failed","restart_failed","restart_budget_exhausted"}
        if snapshot["diagnosis"] not in diagnoses:raise ValueError("invalid diagnosis")
        if snapshot["mutation_fenced"]:
            result.update(status="unavailable",diagnosis="operator_reconciliation_required")
        elif snapshot["health"]!="healthy" or len(ready)!=1:
            result.update(status="degraded",diagnosis=snapshot["diagnosis"] if snapshot["diagnosis"]!="none" else "pod_not_ready")
        elif snapshot["anomalies"]:
            result.update(status="degraded",diagnosis="runtime_anomaly")
        else:result.update(status="healthy",diagnosis="none")
    except Exception:
        result.update(status="unknown",diagnosis="telemetry_unavailable")
    return result

def production_monitor(prefix,app,samples,interval):
    if not 1<=samples<=60 or not 1<=interval<=60:raise ValueError("monitor samples and interval must be 1-60")
    for i in range(samples):
        emit({"sample":i+1,"observed_at_unix_ms":int(time.time()*1000),**production_sample(prefix,app)})
        if i+1<samples:time.sleep(interval)
