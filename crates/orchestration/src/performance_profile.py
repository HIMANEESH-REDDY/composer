"""Measure reviewed workloads on fresh databases; admit only a fixed optimization."""
import statistics,math,platform
def measure_trial(root,manifest,oracle,inline):
    req,expected=requests_from(oracle)
    waves,roots,sinks=validate_manifest(manifest)
    adapters={};services={};launches=0
    def projection(service,ns,spawned):
        nonlocal launches
        adapters[service]=adapters.get(service,0)+ns
        launches+=int(spawned)
    def span(service,outcome,elapsed):
        if outcome!="ok":raise ValueError("profiling service failure")
        services[service]=services.get(service,0)+round(elapsed*1e9)
    with tempfile.TemporaryDirectory(prefix="composer-profile-") as tmp, ExitStack() as stack:
        start=time.perf_counter_ns()
        ports,processes=start_services(root,manifest,tmp,stack,environment())
        health(ports,processes)
        startup=time.perf_counter_ns()-start
        latencies=[]
        for request,expected_response in zip(req,expected):
            start=time.perf_counter_ns()
            actual=execute_requests(root,[request],waves,roots,sinks,ports,observe=span,inline=inline,profile=projection)
            latencies.append(time.perf_counter_ns()-start)
            if actual["responses"]!=[expected_response] or actual["http_calls"]!=len(ports):
                raise ValueError("independent performance acceptance failed")
        health(ports,processes)
    return {"request_ns":latencies,"batch_ns":sum(latencies),"startup_ns":startup,
        "adapter_ns":adapters,"service_ns":services,"adapter_process_launches":launches,
        "http_calls":len(req)*len(manifest["steps"]),"verified":True}

def percentile(values,p):
    return sorted(values)[max(0,math.ceil(len(values)*p)-1)]

def performance_gate(baseline,candidate):
    b=[r["batch_ns"] for r in baseline];c=[r["batch_ns"] for r in candidate]
    bmed=statistics.median(b);cmed=statistics.median(c)
    bp95=percentile([v for r in baseline for v in r["request_ns"]],.95)
    cp95=percentile([v for r in candidate for v in r["request_ns"]],.95)
    wins=sum(y<x for x,y in zip(b,c))
    launches=sum(r["adapter_process_launches"] for r in baseline)
    candidate_launches=sum(r["adapter_process_launches"] for r in candidate)
    verified=all(r["verified"] for r in baseline+candidate)
    admitted=bool(verified and launches>0 and candidate_launches==0 and bmed>0 and
        cmed<=bmed*.85 and cp95<=bp95*1.10 and wins>=math.ceil(len(b)*2/3))
    return {"admitted":admitted,"baseline_median_batch_ns":bmed,"candidate_median_batch_ns":cmed,
        "baseline_p95_request_ns":bp95,"candidate_p95_request_ns":cp95,
        "paired_wins":wins,"pairs":len(b),"baseline_adapter_process_launches":launches,
        "candidate_adapter_process_launches":candidate_launches,
        "median_reduction_pct":round(100*(1-cmed/bmed),2) if bmed else None}

def profile_bundle(root,oracle,pairs=3):
    if not 3<=pairs<=7:raise ValueError("profile pairs must be 3-7")
    release,manifest,files=verify_bundle(root,oracle)
    dependency_check()
    # Freeze exact verified inputs in a private copy. Original files are never
    # edited, and no live application database is touched.
    with tempfile.TemporaryDirectory(prefix="composer-profile-source-") as tmp:
        source=Path(tmp)
        for name,data in files.items():
            p=source/name;p.parent.mkdir(parents=True,exist_ok=True);p.write_bytes(data)
        baseline=[];candidate=[]
        # Warm both strategies on the original independent oracle.
        measure_trial(source,manifest,oracle,False);measure_trial(source,manifest,oracle,True)
        for i in range(pairs):
            if i%2==0:
                baseline.append(measure_trial(source,manifest,oracle,False))
                candidate.append(measure_trial(source,manifest,oracle,True))
            else:
                candidate.append(measure_trial(source,manifest,oracle,True))
                baseline.append(measure_trial(source,manifest,oracle,False))
    gate=performance_gate(baseline,candidate)
    buckets={}
    for row in baseline:
        for service,ns in row["adapter_ns"].items():buckets["adapter:"+service]=buckets.get("adapter:"+service,0)+ns
        for service,ns in row["service_ns"].items():buckets["http:"+service]=buckets.get("http:"+service,0)+ns
    return {"release":release,"oracle_sha256":sha(canonical(oracle)),
        "scope":"local HTTP graph, fresh SQLite per trial; excludes startup from request latency",
        "platform":platform.system(),"python":sys.version.split()[0],
        "worker_budget":max(map(len,validate_manifest(manifest)[0])),
        "bottlenecks":sorted(({"stage":s,"aggregate_ns":v} for s,v in buckets.items()),key=lambda x:-x["aggregate_ns"]),
        "baseline":baseline,"candidate":candidate,"gate":gate,
        "selected_strategy":"inline_typed_projection" if gate["admitted"] else "subprocess_adapter",
        "live_production_verified":False}
