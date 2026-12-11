"""Control-plane simulation plus real host gateway execution, no cluster access."""
import importlib.util,json,sys,threading,queue,urllib.request,urllib.error,tempfile
from pathlib import Path

runner,package,oracle_file=map(Path,sys.argv[1:])
spec=importlib.util.spec_from_file_location("oci",runner)
m=importlib.util.module_from_spec(spec);spec.loader.exec_module(m)
proof=m.check_package(package,json.loads(oracle_file.read_bytes()))
oracle=json.loads(oracle_file.read_bytes())
root=package/"bundle"
manifest=json.loads((root/"http-pipeline.json").read_bytes())
# Execute the actual embedded gateway library with generated services.
runtime=m.CONTAINER_RUNTIME.split('\nif __name__=="__main__":',1)[0]
ns={"__name__":"gateway_test"}
exec(compile(runtime,"gateway-runtime","exec"),ns)
# Fixed in-memory adapter must retain type/size guards. Gate must reject
# a regression even when all functional cases pass.
mapping=[{"source":"a","target":"b","kind":"integer"},{"source":"flag","target":"ok","kind":"boolean"},{"source":"text","target":"label","kind":"text"}]
assert ns["inline_projection"](mapping,{"a":9007199254740991,"flag":True,"text":"Unicode \u03b1"})=={"b":9007199254740991,"ok":True,"label":"Unicode \u03b1"}
for invalid in [{"a":True,"flag":True,"text":"x"},{"a":9007199254740992,"flag":False,"text":"x"},{"a":0,"flag":1,"text":"x"},{"a":0,"flag":False,"text":3},{"a":0,"flag":False,"text":"x","extra":1}]:
    try:ns["inline_projection"](mapping,invalid)
    except ValueError:pass
    else:raise AssertionError("invalid inline mapping accepted")
trial=lambda ns,launches:{"batch_ns":ns,"request_ns":[ns],"adapter_process_launches":launches,"verified":True}
assert not m.performance_gate([trial(100,1)]*3,[trial(110,0)]*3)["admitted"]
usage={"release":proof["release"],"current":{"cpu_request_m":100,"cpu_limit_m":1000,"memory_request_mib":128,"memory_limit_mib":512},
       "samples":[{"cpu_m":150,"memory_mib":300}]*3}
plan=m.resource_plan(proof,usage)
assert plan["replicas"]==1 and plan["applied"] is False and plan["proposed"]["cpu_request_m"]==200
assert plan["proposed"]["memory_request_mib"]==384
usage["samples"]=[{"cpu_m":5,"memory_mib":10}]*3
assert m.resource_plan(proof,usage)["action"]=="hold"
usage["release"]="wrong"
try:m.resource_plan(proof,usage)
except ValueError:pass
else:raise AssertionError("foreign release usage accepted")
assert m.performance_gate([trial(100,1)]*3,[trial(60,0)]*3)["admitted"]
assert not m.performance_gate([trial(100,1)]*3,[{**trial(60,0),"verified":False}]*3)["admitted"]
with tempfile.TemporaryDirectory() as tmp:
    data=Path(tmp)/"data";data.mkdir()
    token=Path(tmp)/"token";token.write_text("t"*48)
    original_start=ns["start_services"]
    owned={}
    def capture_start(*args,**kwargs):
        ports,processes=original_start(*args,**kwargs)
        owned.clear();owned.update(processes)
        return ports,processes
    ns["start_services"]=capture_start
    def session(amount,expected,mode="normal"):
        stop=threading.Event();ready=queue.Queue()
        errors=[]
        def run():
            try:ns["gateway"](root,manifest,data,proof["release"],token,0,"127.0.0.1",stop,ready.put,0.2,inline=proof["optimized_adapters"])
            except BaseException as e:errors.append(e);ready.put(None)
        t=threading.Thread(target=run);t.start()
        try:
            port=ready.get(timeout=45)
            assert port and not errors,errors
            base=f"http://127.0.0.1:{port}"
            opener=urllib.request.build_opener(urllib.request.ProxyHandler({}))
            def call(path,body=None,auth=None):
                headers={}
                if body is not None:headers["Content-Type"]="application/json"
                if auth is not None:headers["Authorization"]="Bearer "+auth
                req=urllib.request.Request(base+path,data=json.dumps(body).encode() if body is not None else None,headers=headers)
                try:
                    with opener.open(req,timeout=30) as r:return r.status,json.loads(r.read())
                except urllib.error.HTTPError as e:return e.code,json.loads(e.read())
            if mode=="fenced":
                assert call("/health")[0]==503
                assert call("/execute",{"amount":1},"t"*48)[0]==503
                assert call("/metrics",auth="t"*48)[1]["mutation_fenced"] is True
                return
            assert call("/health")== (200,{"status":"ok","release":proof["release"],"healthy_services":2})
            assert call("/metrics")[0]==401
            assert call("/execute",{"amount":999})[0]==401
            assert call("/execute",{"amount":999},"wrong")[0]==401
            if mode=="ambiguous":
                original_call=ns["call"]
                def lose_response(port,route,value):
                    output=original_call(port,route,value)
                    raise ns["TransientTransport"]("fixture lost response after actual HTTP commit")
                ns["call"]=lose_response
                try:assert call("/execute",{"amount":amount},"t"*48)[0]==503
                finally:ns["call"]=original_call
                snapshot=call("/metrics",auth="t"*48)[1]
                assert snapshot["mutation_fenced"] is True and snapshot["errors"]==1
                assert any(e["outcome"]=="transport_failure" for e in snapshot["events"] if e["event"]=="service_span")
                assert call("/execute",{"amount":1},"t"*48)[0]==503
                return
            assert call("/execute",{"amount":amount},"t"*48)==(200,{"units":expected,"result":expected})
            snapshot=call("/metrics",auth="t"*48)[1]
            assert snapshot["requests"]==1 and snapshot["errors"]==0 and snapshot["denied"]==3
            spans=[e for e in snapshot["events"] if e["event"]=="service_span"]
            assert len(spans)==2 and len({e["trace"] for e in spans})==1
            assert all(e["outcome"]=="ok" and e["latency_ms"]>=0 for e in spans)
            assert "t"*48 not in json.dumps(snapshot)
            if mode=="crash":
                victim=owned["inferred-producer"]
                victim.terminate();victim.wait(timeout=5)
                # Idle checks must recover without requiring a request.
                import time
                deadline=time.monotonic()+20
                while time.monotonic()<deadline:
                    if owned.get("inferred-producer") is not victim and owned.get("inferred-producer") and owned["inferred-producer"].poll() is None:break
                    time.sleep(.1)
                assert owned["inferred-producer"] is not victim
                assert call("/health")[0]==200
                snapshot=call("/metrics",auth="t"*48)[1]
                assert snapshot["restart_attempts"]==1
                assert any(e["event"]=="recovery_complete" for e in snapshot["events"])
                assert snapshot["requests"]==1
        finally:
            stop.set();t.join(45)
            assert not t.is_alive() and not errors,errors
    session(3,15,"crash");session(2,22);session(1,None,"ambiguous");session(1,None,"fenced")
    assert (data/"composer-pending-execution.json").is_file()
    # Secret validation precedes starting any child service.
    token.write_text("short")
    try:ns["gateway"](root,manifest,data,proof["release"],token,0,"127.0.0.1")
    except ValueError as e:assert "token" in str(e)
    else:raise AssertionError("invalid token accepted")
# Deterministic threshold controls; fixture timings are not measured latency.
telemetry=ns["RuntimeTelemetry"](proof["release"],["inferred-producer"])
telemetry.health_state="healthy"
for i in range(5):telemetry.request(str(i),i!=0,2.1 if i==0 else .01)
assert set(telemetry.snapshot()["anomalies"])=={"elevated_error_rate","elevated_latency"}
# Fake Kubernetes API: real generated requests/patches, no subprocess calls.
resources={};svc=None;serial=0;fail_endpoint=None;fail_health=None;fail_ack=None;events=[]
prefix=["kubectl","--context","test-context","--namespace","test-ns"]
app="counter";namespace="test-ns"
def image(n):return "registry.example.test/app@sha256:"+n*64
def plan(n):
    return m.production_plan(proof,image(n),namespace,app,"token-secret","storage-class",1)
def response(obj):return m.canonical(obj)
def api(argv,timeout=120,payload=None):
    global svc,serial,fail_ack
    assert argv[:len(prefix)]==prefix,argv
    args=argv[len(prefix):];op=args[0]
    events.append(args[:3])
    if op=="get":
        kind=args[1]
        if kind=="service":return response(svc) if svc else b""
        if kind=="deployment":return response(resources[("Deployment",args[2])])
        if kind=="pods":
            version=args[args.index("-l")+1].split(m.VERSION+"=")[1]
            return response({"items":[{"metadata":{"uid":version},"status":{"conditions":[{"type":"Ready","status":"True"}]}}]})
        if kind=="endpointslices":
            version=svc["spec"]["selector"][m.VERSION]
            return response({"items":[{"endpoints":[{"targetRef":{"uid":"wrong" if version==fail_endpoint else version},"conditions":{"ready":True}}]}]})
    if op=="create":
        obj=json.loads(payload);kind=obj["kind"];name=obj["metadata"]["name"]
        if kind=="Service":
            assert svc is None
            serial+=1;svc=obj;svc["metadata"]["resourceVersion"]=str(serial);svc["spec"]["clusterIP"]="10.0.0.1"
        else:
            assert (kind,name) not in resources
            resources[kind,name]=obj
        return b""
    if op=="patch":
        assert args[1:3]==["service",app]
        patch=json.loads(args[args.index("-p")+1])
        assert patch[0]["value"]==svc["metadata"]["resourceVersion"]
        assert patch[1]["value"]==svc["spec"]["selector"]
        svc["spec"]["selector"]=patch[2]["value"]
        svc["metadata"]["annotations"]=patch[3]["value"]
        serial+=1;svc["metadata"]["resourceVersion"]=str(serial)
        if svc["spec"]["selector"][m.VERSION]==fail_ack:
            fail_ack=None
            raise TimeoutError("simulated lost patch acknowledgement")
        return b""
    if op=="wait" or op=="rollout":return b""
    if op=="logs":
        return response({"container_acceptance_verified":True,"release":proof["release"],"oracle_sha256":proof["oracle_sha256"],
            "health":{"healthy_services":2,"http_cases_passed":2,"http_calls":4}})
    if op=="delete":
        assert args[1]=="job"
        resources.pop(("Job",args[2]));return b""
    if op=="exec":
        version=args[1].split("/",1)[1]
        if "/metrics" in args[-1]:
            return response({"release":proof["release"],"services":{"inferred-producer":{"calls":1,"errors":0,"latency_ms_sum":3},"inferred-consumer":{"calls":1,"errors":0,"latency_ms_sum":4}},
                "mutation_fenced":False,"health":"healthy","anomalies":[],"diagnosis":"none","requests":1,"errors":0,"restart_attempts":1})
        return response({"status":"unhealthy"} if version==fail_health else
            {"status":"ok","release":proof["release"],"healthy_services":2})
    raise AssertionError(args)
m.command=api;m.time.sleep=lambda _:None
def apply(n):return m.production_apply(prefix,proof,oracle,plan(n),app,namespace,image(n),"oracle-secret")
one=plan("1");two=plan("2");three=plan("3");four=plan("4")
assert apply("1")["active"]==one["version"]
assert svc["spec"]["selector"][m.VERSION]==one["version"]
before=len(events)
sample=m.production_sample(prefix,app)
assert sample["status"]=="healthy" and sample["restart_attempts"]==1
assert all(e[0] in ("get","exec") for e in events[before:])
fail_endpoint=two["version"]
try:apply("2")
except ValueError as e:assert "prior release restored" in str(e),e
else:raise AssertionError("bad endpoints passed")
assert svc["spec"]["selector"][m.VERSION]==one["version"]
fail_endpoint=None
assert apply("3")["previous"]==one["version"]
assert m.production_rollback(prefix,app)["active"]==one["version"]
fail_health=four["version"]
try:apply("4")
except ValueError as e:assert "health mismatch" in str(e),e
else:raise AssertionError("bad health passed")
assert svc["spec"]["selector"][m.VERSION]==one["version"]
assert ("PersistentVolumeClaim",two["version"]) in resources
assert not any(kind=="Job" for kind,_ in resources)
fail_ack=plan("6")["version"]
try:apply("6")
except ValueError as e:assert "prior release restored" in str(e),e
else:raise AssertionError("lost acknowledgement passed")
assert svc["spec"]["selector"][m.VERSION]==one["version"]
svc["metadata"]["labels"][m.MANAGED]="foreign"
try:apply("5")
except ValueError as e:assert "unowned" in str(e)
else:raise AssertionError("foreign service modified")
print(json.dumps({"host_gateway_http":True,"persistent_restart":True,"secret_rejection":True,
    "simulated_rollout":True,"simulated_endpoint_rollback":True,"simulated_health_rejection":True,"simulated_explicit_rollback":True,"foreign_service_refusal":True,"real_process_recovery":True,"durable_mutation_fence":True,"correlated_service_spans":True,"anomaly_thresholds":True,"simulated_monitor":True}))
