from pathlib import Path
import argparse, hashlib, json, os, subprocess, time, urllib.request
p=argparse.ArgumentParser()
p.add_argument("--exe",type=Path,required=True)
p.add_argument("--output",type=Path,required=True)
p.add_argument("--budget",type=int,default=240)
p.add_argument("--case-timeout",type=int,default=40)
p.add_argument("--method",choices=("literal","context","identity","variants"),default="literal")
p.add_argument("--case",action="append",help="Optional frozen case ID; repeat to select a targeted subset")
args=p.parse_args()
case_test={"literal":"live_unfamiliar_operation_discovery_case","context":"live_unfamiliar_context_discovery_case","identity":"live_unfamiliar_identity_discovery_case","variants":"live_unfamiliar_variant_discovery_case"}[args.method]
fixture=Path(__file__).with_name("frozen-cases.json")
sha=lambda b:hashlib.sha256(b).hexdigest()
assert sha(fixture.read_bytes())=="942d3c804ea39a3704917a134fcc55e8f30fb3a7173a68a9a417c3758eec7c24"
cases=json.loads(fixture.read_bytes())
groups=[[c for c in cases if c["language"]==lang] for lang in ("python","javascript","rust","go","c")]
order=[g[i] for i in range(4) for g in groups]
if args.case:
    if len(set(args.case))!=len(args.case) or not set(args.case)<=set(c["id"] for c in order):
        p.error("duplicate or unknown frozen case id")
    order=[c for c in order if c["id"] in args.case]
assert args.exe.is_file() and not args.output.exists()
model_digest="68ceab7e468a31c988b44d5a4984a0e21f58c4f7158c6ce29c1804babac38df7"
def provider_ready():
    try:
        with urllib.request.urlopen("http://127.0.0.1:11434/api/tags",timeout=3) as response:
            models=json.load(response)["models"]
        return any(m.get("name")=="gemma3:4b" and m.get("digest")==model_digest for m in models)
    except (OSError,ValueError,KeyError,TypeError):
        return False
if not provider_ready():
    p.exit(2,"provider unavailable or model digest mismatch before benchmark\n")
args.output.mkdir(parents=True)
summary={"fixture_sha256":sha(fixture.read_bytes()),"executable_sha256":sha(args.exe.read_bytes()),"model":"gemma3:4b","model_digest":model_digest,"method":args.method,"round":1,"total":len(order),"case_timeout_seconds":args.case_timeout,"budget_seconds":args.budget,"cases":[],"upstream_execution_attempted":False}
start=time.monotonic()
def save():
    summary["elapsed_seconds"]=round(time.monotonic()-start,2)
    summary["completed"]=sum(c["status"] in ("passed","failed","native_advisory","timeout","provider_failure") for c in summary["cases"])
    summary["verified"]=sum(c["status"]=="passed" for c in summary["cases"])
    temp=args.output/"summary.tmp"
    temp.write_text(json.dumps(summary,indent=2)+"\n",encoding="utf-8")
    temp.replace(args.output/"summary.json")
provider_failed=False
for c in order:
    if provider_failed or not provider_ready():
        provider_failed=True
        summary['cases'].append({'id':c['id'],'language':c['language'],'expected':c['expected'],'status':'unexecuted_provider'})
        save();continue
    remain=args.budget-(time.monotonic()-start)
    if remain<5:
        summary["cases"].append({"id":c["id"],"language":c["language"],"expected":c["expected"],"status":"unexecuted_budget"})
        save();continue
    t=time.monotonic()
    env={**os.environ,"COMPOSER_DISCOVERY_CASE":c["id"]}
    try:
        r=subprocess.run([str(args.exe.resolve()),"--exact","registry_polyglot::recovery::tests::"+case_test,"--ignored","--nocapture"],capture_output=True,timeout=min(args.case_timeout,remain),env=env)
        output=r.stdout+b"\n"+r.stderr
        code=r.returncode
        status="failed"
    except subprocess.TimeoutExpired as e:
        output=(e.stdout or b"")+b"\n"+(e.stderr or b"")
        code=None
        status="timeout"
    events=[]
    for line in output.decode("utf-8",errors="replace").splitlines():
        if line.startswith("BENCH_"):
            key,raw=line.split(" ",1)
            try:events.append({"event":key,**json.loads(raw)})
            except ValueError:pass
    results=[x for x in events if x["event"]=="BENCH_RESULT"]
    if status!="timeout":
        if len(results)==1 and results[0]["id"]==c["id"] and results[0]["expected"]==c["expected"]:
            v=results[0]
            if code==0 and v["passed"] and v["selected"] and v["metadata_confirmed"]: status="passed"
            elif v.get("error")=="local provider transient transport failure":
                status="provider_failure"
                provider_failed=True
            elif c["language"]=="c" and v["native_advisory_only"] and v.get("error") is None:status="native_advisory"
    (args.output/(c["id"]+".log")).write_bytes(output)
    row={"id":c["id"],"language":c["language"],"expected":c["expected"],"status":status,"exit_code":code,"elapsed_seconds":round(time.monotonic()-t,2),"events":events,"log_sha256":sha(output)}
    summary["cases"].append(row);save()
    print("CASE",c["id"],status,row["elapsed_seconds"],json.dumps(results),flush=True)
save()
print("SUMMARY",summary["verified"],"/",summary["total"],"attempted",summary["completed"],"elapsed",summary["elapsed_seconds"],flush=True)
