from pathlib import Path
import hashlib,json,sys,subprocess,time,os,tempfile
root=Path.cwd();home=Path.home()
sys.path.insert(0,str(root/"tests"))
from test_live_discovered_dependency_graph import field,case,slot
from run_cross_registry_remaining import split_stage_timing
sha=lambda p:hashlib.sha256(p.read_bytes()).hexdigest()
exe=root/"trial-bin/composer-discovered-graph.exe"
assert exe.is_file()
digest=sha(exe)
rows=json.loads((root/"tests/cross_registry_remaining_cases.json").read_bytes())
edges=json.loads((root/"tests/cross_registry_remaining_component_edges.json").read_bytes())
packets={
"entity-escape":root/"docs/validation/html-trial-h13-20261208/authorization-request.json",
"number-to-words":root/"docs/validation/number-to-words-trial-05-20261208/authorization-request.json",
"roman-parity":root/"docs/validation/roman-parity-trial-04-20261208/authorization-request.json"}
out=root/"discovery-only-h14"
out.mkdir(exist_ok=False)
results={"scope":"actual new constructor executable, discover mode only; reviewed source eligibility, no construction or behavior verification; reviewed descriptions rather than construction-inferred purposes","executable_sha256":digest,"fixture_sha256":sha(root/"tests/cross_registry_remaining_cases.json"),"cases":[]}
def save(): (out/"summary.json").write_bytes((json.dumps(results,indent=2)+"\n").encode())
for name in ("entity-escape","number-to-words","roman-parity"):
    t=time.monotonic()
    assert sha(exe)==digest
    model=json.loads(subprocess.check_output(["curl.exe","--disable","--silent","--show-error","--max-time","3","http://127.0.0.1:11434/api/tags"]))
    assert any(m["name"]=="qwen2.5:3b-instruct" and m["digest"]=="357c53fb659c5076de1d65ccb0b397446227b71a42be9d1603d46168015c9e4b" for m in model["models"])
    mem=int(subprocess.check_output(["powershell.exe","-NoProfile","-Command","(Get-CimInstance Win32_OperatingSystem).FreePhysicalMemory"]).strip())
    if mem<3300000:
        results["cases"].append({"case":name,"status":"blocked_memory","free_kib":mem})
        save();break
    p=json.loads(packets[name].read_bytes())
    _,lang,d1,d2,f1,f2,f3,f4,samples=next(row for row in rows if row[0]==name)
    lang2="Python" if lang=="JavaScript" else "JavaScript"
    def sl(d,fi,fo,pairs,language):
        s=slot(d,[field(*fi,d)],[field(*fo,"Result of: "+d)],[case({fi[0]:x},{fo[0]:y}) for x,y in pairs]);s["required_language"]=language;return s
    req={"requirement":f"Build a {lang} producer and a {lang2} consumer. Producer: {d1}. Consumer: {d2}. The consumer depends on the producer and uses its result as its input.","slots":[sl(d1,f1,f2,[(x,y) for x,y,z in samples[:3]],lang),sl(d2,f3,f4,[(y,z) for x,y,z in samples[:3]],lang2)],"graph_cases":[case({"0":{f1[0]:x}},{"0":{f2[0]:y},"1":{f4[0]:z}}) for x,y,z in samples],"allow_single_runtime":False}
    for comp,extra in zip(req["slots"],edges.get(name,[[],[]]),strict=True):comp["contract_cases"].extend(extra)
    # Exact historical pins are only an admission filter. No caches or
    # owner authorization supplied; do not invoke construct.
    req.update(p["runtime_images"],approved_sources=[dict(s,license_reviewed=True) for s in p["sources"]])
    with tempfile.TemporaryDirectory(prefix="composer-ro-") as tmp:
        base=Path(tmp);target=base/"target";target.mkdir();output=base/"output"
        (target/"README.md").write_text(req["requirement"],encoding="utf-8")
        req.update(target_root=str(target),output_root=str(output))
        path=base/"request.json";path.write_text(json.dumps(req),encoding="utf-8")
        print("START",name,"FREE_KIB",mem,flush=True)
        try:
            proc=subprocess.run([str(exe),"discover","qwen2.5:3b-instruct",str(path)],capture_output=True,timeout=300,env={**os.environ,"COMPOSER_STAGE_TIMING":"1"})
            assert not output.exists()
            timings,_=split_stage_timing(proc.stderr)
            if proc.returncode:
                rec={"case":name,"status":"provider_or_discovery_error","exit":proc.returncode,"stderr_sha256":hashlib.sha256(proc.stderr).hexdigest(),"stage_timing":timings}
            else:
                j=json.loads(proc.stdout);assert j["discovery_only"] and not j["execution_authorized"] and not j["behavior_verified"]
                matches=[]
                for s,expected in zip(j["slots"],p["sources"],strict=True):
                    candidates=s["candidates"]
                    found=[c for c in candidates if all(c[k].lower()==expected[k].lower() for k in ("repository","commit","entrypoint"))]
                    matches.append({"expected":expected,"found":bool(found),"candidate_count":len(candidates)})
                report=out/(name+".json");report.write_bytes(proc.stdout)
                rec={"case":name,"status":"exact_sources_retrieved" if all(x["found"] for x in matches) else "retrieval_miss","matches":matches,"report_sha256":sha(report),"stage_timing":timings}
        except subprocess.TimeoutExpired:
            rec={"case":name,"status":"timeout","timeout_seconds":300}
        assert not output.exists()
    rec["elapsed_seconds"]=round(time.monotonic()-t,3);rec["output_exists"]=False
    results["cases"].append(rec);save();print("RESULT",name,rec["status"],rec["elapsed_seconds"],flush=True)
print("SUMMARY",[(x["case"],x["status"]) for x in results["cases"]],flush=True)
