"""Composer-generated local HTTP dependency-wave driver."""
import json,queue,re,subprocess,sys,tempfile,threading,urllib.request,urllib.error,http.client
from pathlib import Path
from contextlib import ExitStack
from concurrent.futures import ThreadPoolExecutor

LIMIT=1048576
class NoRedirect(urllib.request.HTTPRedirectHandler):
    def redirect_request(self,*args,**kwargs): return None
class TransientTransport(RuntimeError): pass
def unique(pairs):
    result={}
    for k,v in pairs:
        if k in result: raise ValueError("duplicate JSON key")
        result[k]=v
    return result
def load(data):
    if len(data)>LIMIT: raise ValueError("JSON exceeds bound")
    return json.loads(data,object_pairs_hook=unique)
def typed(value,fields):
    if type(value) is not dict or set(value)!={f["name"] for f in fields}:
        raise ValueError("HTTP object shape mismatch")
    for f in fields:
        v=value[f["name"]]; k=f["kind"]
        if not ((k=="integer" and type(v) is int and abs(v)<=9007199254740991)
                or (k=="boolean" and type(v) is bool) or (k=="text" and type(v) is str)):
            raise ValueError("HTTP scalar type mismatch")
    return value
def stop(p):
    try:
        if p.poll() is None:
            p.terminate()
            try: p.wait(timeout=5)
            except subprocess.TimeoutExpired: p.kill(); p.wait(timeout=5)
    finally:
        p.stdout.close()
def call(port,route,value):
    typed(value,route["request"])
    payload=json.dumps(value,allow_nan=False).encode()
    if len(payload)>65536: raise ValueError("HTTP request too large")
    req=urllib.request.Request(f"http://127.0.0.1:{port}"+route["path"],
        data=payload,headers={"Content-Type":"application/json"},method="POST")
    opener=urllib.request.build_opener(urllib.request.ProxyHandler({}),NoRedirect())
    try:
        with opener.open(req,timeout=5) as r:
            if r.status!=200: raise ValueError("HTTP request failed")
            return typed(load(r.read(LIMIT+1)),route["response"])
    except urllib.error.HTTPError as exc:
        exc.close()
        raise ValueError("HTTP status rejected") from exc
    except (urllib.error.URLError,TimeoutError,ConnectionError,http.client.HTTPException) as exc:
        raise TransientTransport("local HTTP transport interrupted") from exc
def validate_manifest(manifest):
    steps=manifest["steps"]
    if manifest["version"]!=2 or not 2<=len(steps)<=8: raise ValueError("invalid pipeline bounds")
    ids={}; waves=[]; used=set()
    for i,s in enumerate(steps):
        service=s["service"]; bundle=s["bundle"]; deps=s["dependencies"]; wave=s["wave"]
        if not re.fullmatch(r"inferred-[a-z0-9-]+",service) or service in ids or bundle not in ("scalar-application","relational-application"):
            raise ValueError("invalid local service")
        if type(deps) is not list or len(set(deps))!=len(deps) or any(d not in ids for d in deps):
            raise ValueError("invalid dependency ordering")
        if type(wave) is not int or wave!=(max((ids[d]["wave"] for d in deps),default=-1)+1):
            raise ValueError("invalid dependency wave")
        if wave>len(waves): raise ValueError("invalid wave gap")
        if wave==len(waves): waves.append([])
        if wave!=len(waves)-1: raise ValueError("unordered waves")
        route=s["route"]["path"]
        if not re.fullmatch(r"/api/[a-z][a-z0-9_]*(/[a-z][a-z0-9_]*)?",route):
            raise ValueError("invalid local route")
        if s["adapter"]!=(f"http-adapter-{i}.py" if deps else None): raise ValueError("invalid adapter path")
        if deps:
            origins=s["origins"]; mapping=s["mapping"]
            if {f["target"] for f in mapping}!={f["name"] for f in s["route"]["request"]}:
                raise ValueError("missing adapter target")
            if {origins[f["source"]][0] for f in mapping}!=set(deps): raise ValueError("missing predecessor")
            for f in mapping:
                d,field=origins[f["source"]]
                if d not in deps or not any(x["name"]==field and x["kind"]==f["kind"] for x in ids[d]["route"]["response"]):
                    raise ValueError("invalid mapping origin")
        elif s["mapping"] or s["origins"]: raise ValueError("unexpected root mapping")
        ids[service]=s; waves[wave].append(s); used.update(deps)
    return waves,[s["service"] for s in steps if not s["dependencies"]],[s["service"] for s in steps if s["service"] not in used]
def inline_projection(mapping,selected):
    # Mirror the deterministic scalar adapter's exact shape, type and size guards.
    if not 1<=len(mapping)<=32:raise ValueError("invalid projection size")
    fields=[{"name":f["source"],"kind":f["kind"]} for f in mapping]
    if len({f["source"] for f in mapping})!=len(mapping) or len({f["target"] for f in mapping})!=len(mapping):
        raise ValueError("duplicate projection field")
    typed(selected,fields)
    value={f["target"]:selected[f["source"]] for f in mapping}
    if len(json.dumps(value,ensure_ascii=True,allow_nan=False,separators=(",",":")))+1>LIMIT:
        raise ValueError("adapter output exceeds bound")
    return value

def prepare(root,s,values,request,roots,inline=False):
    if not s["dependencies"]:
        value=request if len(roots)==1 else request[s["service"]]
    else:
        selected={}
        for f in s["mapping"]:
            d,field=s["origins"][f["source"]]
            selected[f["source"]]=values[d][field]
        payload=json.dumps(selected,allow_nan=False).encode()
        if len(payload)>LIMIT: raise ValueError("adapter input too large")
        if inline:value=inline_projection(s["mapping"],selected)
        else:
            adapted=subprocess.run([sys.executable,"-I","-B",str(root/s["adapter"])],
                input=payload,capture_output=True,timeout=10,check=True)
            value=load(adapted.stdout)
    return typed(value,s["route"]["request"])
def start_services(root,manifest,tmp,stack,environment=None):
    ports={}
    processes={}
    for i,s in enumerate(manifest["steps"]):
        service=s["service"]
        p=subprocess.Popen([sys.executable,"-B",str(root/service/s["bundle"]/"server.py"),"--database",
            str(Path(tmp)/f"service-{i}.sqlite")],cwd=tmp,env=environment,stdout=subprocess.PIPE,stderr=subprocess.DEVNULL,text=True)
        stack.callback(stop,p)
        ready=queue.Queue(maxsize=1)
        threading.Thread(target=lambda proc=p,q=ready:q.put(proc.stdout.readline()),daemon=True).start()
        try: port=int(ready.get(timeout=15))
        except (queue.Empty,ValueError) as exc: raise TransientTransport("service startup failed") from exc
        if not 1<=port<=65535 or port in ports.values() or p.poll() is not None: raise TransientTransport("invalid service port")
        ports[service]=port
        processes[service]=p
    return ports,processes
def execute_requests(root,requests,waves,roots,sinks,ports,observe=None,inline=False,profile=None):
    def observed_call(s,value):
        if observe is None:return call(ports[s["service"]],s["route"],value)
        started=__import__("time").monotonic()
        outcome="ok"
        try:return call(ports[s["service"]],s["route"],value)
        except TransientTransport:
            outcome="transport_failure";raise
        except Exception:
            outcome="contract_or_http_failure";raise
        finally:observe(s["service"],outcome,__import__("time").monotonic()-started)
    responses=[]; calls=0
    with ThreadPoolExecutor(max_workers=min(8,max(map(len,waves)))) as pool:
        for request in requests:
            if len(roots)>1 and (type(request) is not dict or set(request)!=set(roots)): raise ValueError("multiple roots require named requests")
            values={}
            for wave in waves:
                # Prepare every request before sending any mutation in this wave.
                prepared=[]
                for s in wave:
                    started=__import__("time").perf_counter_ns()
                    v=prepare(root,s,values,request,roots,inline)
                    if profile is not None and s["dependencies"]:
                        profile(s["service"],__import__("time").perf_counter_ns()-started,not inline)
                    prepared.append((s,v))
                futures=[(s,pool.submit(observed_call,s,v)) for s,v in prepared]
                errors=[]
                for s,f in futures:
                    try: values[s["service"]]=f.result();calls+=1
                    except Exception as exc: errors.append(exc)
                # Wait for all dispatched siblings, then fail before any dependent wave.
                if errors:
                    raise next((e for e in errors if not isinstance(e,TransientTransport)),errors[0])
            responses.append(values[sinks[0]] if len(sinks)==1 else {s:values[s] for s in sinks})
    return {"responses":responses,"http_calls":calls}
def run_once(root,manifest,requests,waves,roots,sinks):
    with tempfile.TemporaryDirectory(prefix="composer-http-graph-") as tmp, ExitStack() as stack:
        ports,_=start_services(root,manifest,tmp,stack)
        return execute_requests(root,requests,waves,roots,sinks,ports)
def run(root,manifest,requests):
    waves,roots,sinks=validate_manifest(manifest)
    if not 1<=len(requests)<=32: raise ValueError("invalid request count")
    for attempt in range(2):
        try:
            result=run_once(root,manifest,requests,waves,roots,sinks)
            result.update(waves=[[s["service"] for s in w] for w in waves],
                max_wave_width=max(map(len,waves)),recovery_attempts=attempt)
            return result
        except TransientTransport:
            # run_once has waited for workers, stopped every owned process,
            # and discarded its private databases. Never replay into live state.
            if attempt: raise
if __name__=="__main__":
    root=Path(__file__).resolve().parent
    manifest=load((root/"http-pipeline.json").read_bytes())
    data=load(sys.stdin.buffer.read(LIMIT+1))
    if type(data) is not dict or set(data)!={"requests"} or type(data["requests"]) is not list: raise ValueError("invalid input")
    print(json.dumps(run(root,manifest,data["requests"]),allow_nan=False))
