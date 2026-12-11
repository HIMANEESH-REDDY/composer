"""Fresh first-party eight-node fulfillment graph; explicit composition, no discovery credit."""
import copy
import hashlib
import json
import pathlib
import subprocess
import tempfile
import time
import uuid

REPO = pathlib.Path(__file__).resolve().parents[1]
EXE = REPO / "target/debug/composer-polyglot.exe"
IMAGES = {
    "python": "sha256:168d3a5d10f2152f8e8d77b6843ac82c22a846cfefeef7afdf9aa630404e82a7",
    "java_script": "sha256:4e5e4d771c83a7427bf92fa7706b43a3bb0e0374ff2583319a4af2e46e05e694",
}


def save(p, value):
    p.write_text(json.dumps(value, indent=2) + "\n", encoding="utf-8")


def sha(p):
    return hashlib.sha256(p.read_bytes()).hexdigest()


def py(body):
    return "import json,sys\nx=json.load(sys.stdin)\n" + body + "\n"


def js(body):
    return 'const x=JSON.parse(require("fs").readFileSync(0,"utf8"));\n' + body + "\n"


SOURCES = [
    ("validate", "python", "main.py", py('''for k in ("demand","local_stock","remote_stock","price"):
    if type(x[k]) is not int or x[k]<0: raise ValueError("invalid quantity or price")
if x["demand"]<1 or type(x["priority"]) is not bool: raise ValueError("invalid order")
print(json.dumps({k:x[k] for k in ("demand","local_stock","remote_stock","price","priority")}))''')),
    ("local", "java_script", "main.js", js('''const local=Math.min(x.demand,x.local_stock);
console.log(JSON.stringify({local,remaining:x.demand-local}));''')),
    ("remote", "python", "main.py", py('''remote=min(x["remaining"],x["remote_stock"])
print(json.dumps({"remote":remote,"backorder":x["remaining"]-remote}))''')),
    ("packing", "java_script", "main.js", js('''console.log(JSON.stringify({fulfilled:x.local+x.remote,parcels:Math.ceil(x.local/3)+Math.ceil(x.remote/3)}));''')),
    ("shipping", "python", "main.py", py('''local,remote=x["local"],x["remote"]
shipping=(400+100*local if local else 0)+(700+150*remote if remote else 0)
if x["priority"] and local+remote: shipping+=300
print(json.dumps({"shipping":shipping}))''')),
    ("billing", "java_script", "main.js", js('''const gross=x.fulfilled*x.price;
const discount=x.fulfilled>=10?Math.floor(gross/20):0;
console.log(JSON.stringify({net:gross-discount,discount}));''')),
    ("tax", "python", "main.py", py('''print(json.dumps({"tax":(x["net"]*18+50)//100}))''')),
    ("finalize", "java_script", "main.js", js('''const status=x.backorder===0?"complete":x.fulfilled===0?"backorder":"partial";
console.log(JSON.stringify({total:x.net+x.tax+x.shipping,status,parcels:x.parcels,backorder:x.backorder}));''')),
]


def node(index, bindings):
    return dict(component=index, depends_on=sorted({i for i, _, _ in bindings}),
                fields=[dict(predecessor=i,field=f,target=t) for i,f,t in bindings])


GRAPH = [
    node(0, []),
    node(1, [(0,"demand","demand"),(0,"local_stock","local_stock")]),
    node(2, [(1,"remaining","remaining"),(0,"remote_stock","remote_stock")]),
    node(3, [(1,"local","local"),(2,"remote","remote")]),
    node(4, [(1,"local","local"),(2,"remote","remote"),(0,"priority","priority")]),
    node(5, [(3,"fulfilled","fulfilled"),(0,"price","price")]),
    node(6, [(5,"net","net")]),
    node(7, [(2,"backorder","backorder"),(3,"fulfilled","fulfilled"),(3,"parcels","parcels"),
             (4,"shipping","shipping"),(5,"net","net"),(6,"tax","tax")]),
]


def order(demand, local_stock, remote_stock, price, priority):
    return dict(demand=demand,local_stock=local_stock,remote_stock=remote_stock,price=price,priority=priority)


def case(i, o):
    return dict(input=i,expected_output=o)


# Literal hand-calculated oracles, independent of the component implementations.
def vector(o, local, remaining, remote, backorder, fulfilled, parcels, shipping, net, discount, tax, total, status):
    return case({"0":o}, {
        "0":o, "1":dict(local=local,remaining=remaining),
        "2":dict(remote=remote,backorder=backorder),
        "3":dict(fulfilled=fulfilled,parcels=parcels),
        "4":dict(shipping=shipping), "5":dict(net=net,discount=discount),
        "6":dict(tax=tax), "7":dict(total=total,status=status,parcels=parcels,backorder=backorder)
    })


VECTORS = [
    vector(order(5,8,10,1000,False),5,0,0,0,5,2,900,5000,0,900,6800,"complete"),
    vector(order(9,2,4,250,True),2,7,4,3,6,3,2200,1500,0,270,3970,"partial"),
    vector(order(10,0,20,999,False),0,10,10,0,10,4,2200,9491,499,1708,13399,"complete"),
    vector(order(4,0,0,500,True),0,4,0,4,0,0,0,0,0,0,0,"backorder"),
    vector(order(11,6,5,200,True),6,5,5,0,11,4,2750,2090,110,376,5216,"complete"),
    vector(order(1,0,1,101,False),0,1,1,0,1,1,850,101,0,18,969,"complete"),
]


def main():
    for image in IMAGES.values():
        assert subprocess.check_output(["docker","image","inspect",image,"--format","{{.Id}}"],text=True,timeout=20).strip()==image
    root=pathlib.Path(tempfile.mkdtemp(prefix="fulfill-",dir=str(REPO.parent)))
    print("TEST_ROOT",root,flush=True)
    components=[]
    for index,(name,language,entry,source) in enumerate(SOURCES):
        cap=root/name
        (cap/"source").mkdir(parents=True)
        (cap/"licenses").mkdir()
        (cap/"source"/entry).write_bytes(source.encode())
        (cap/"licenses"/"LICENSE-MIT").write_bytes((REPO/"LICENSE-MIT").read_bytes())
        files=[]
        for src,dest,kind in [(entry,"source/"+entry,"source"),("LICENSE-MIT","licenses/LICENSE-MIT","license_evidence")]:
            path=cap/dest
            files.append(dict(source_path=src,capsule_path=dest,file_kind=kind,size_bytes=path.stat().st_size,sha256=sha(path)))
        save(cap/"manifest.json",dict(schema_version=1,capsule_id=str(uuid.uuid4()),capability_id=name,description="First-party fulfillment fixture: "+name,created_at_unix=int(time.time()),source_repository_url=None,source_commit_sha=None,source_tree_sha=None,dependency_closure_strategy="conservative_file_dependency_closure",files=files,included_source_files=[entry],included_symbol_ids=[],external_or_unresolved_imports=[],unfollowed_symbol_references=[],license_evidence_files=["LICENSE-MIT"],license_review_required=True,boundary_warnings=["Authored fixture; no external source provenance claimed."]))
        contracts=[]
        for v in VECTORS[:2]:
            expected=v["expected_output"]
            bindings=GRAPH[index]["fields"]
            inp={b["target"]:expected[str(b["predecessor"])][b["field"]] for b in bindings} if bindings else v["input"]["0"]
            contracts.append(case(inp,expected[str(index)]))
        components.append(dict(capsule_root=str(cap),language=language,entrypoint=entry,runtime_image_id=IMAGES[language],contract_cases=contracts))
    target=root/"target"
    target.mkdir()
    (target/"README.md").write_text("Fulfillment graph fixture; currency in integer minor units.",encoding="utf-8")
    spec=dict(components=components,pipeline_cases=VECTORS,target_root=str(target),output_root=str(root/"published"),license_reviewed=True)
    save(root/"graph.json",GRAPH)
    save(root/"spec.json",spec)

    def run(label, request):
        path=root/(label+".json")
        save(path,request)
        start=time.monotonic()
        process=subprocess.run([str(EXE),"--spec",str(path),"--graph",str(root/"graph.json")],capture_output=True,text=True,encoding="utf-8",errors="replace",timeout=240)
        seconds=time.monotonic()-start
        (root/(label+".stdout")).write_text(process.stdout,encoding="utf-8")
        (root/(label+".stderr")).write_text(process.stderr,encoding="utf-8")
        print(label,"exit",process.returncode,"seconds",round(seconds,3),flush=True)
        if process.returncode: print(process.stderr[-1800:],flush=True)
        return process,seconds

    positive,seconds=run("positive",spec)
    if positive.returncode: raise SystemExit(positive.returncode)
    base=root/"published/.composer/polyglot"
    observed=[]
    for trial, v in enumerate(VECTORS,1):
        actual={str(i):json.loads((base/"components"/n[0]/f"graph-{trial}-node-{i}"/"output.json").read_text(encoding="utf-8")) for i,n in enumerate(SOURCES)}
        assert actual==v["expected_output"], (trial,actual)
        observed.append(actual)
    print("INDEPENDENT_NODE_OUTPUTS",len(observed)*len(SOURCES),flush=True)
    bad=copy.deepcopy(spec)
    bad["output_root"]=str(root/"refused")
    bad["pipeline_cases"]=copy.deepcopy(VECTORS[:1])
    bad["pipeline_cases"][0]["expected_output"]["7"]["total"]+=1
    negative,negative_seconds=run("negative",bad)
    assert negative.returncode!=0 and not (root/"refused").exists()
    assert "output mismatch" in negative.stderr.lower() or "output did not match" in negative.stderr.lower() or "OutputMismatch" in negative.stderr
    summary=dict(scope="New authored fulfillment graph; explicit components and graph, no autonomous discovery",components=8,graph_cases=6,component_contracts=16,node_outputs_verified=48,observed=observed,positive_exit=positive.returncode,positive_seconds=seconds,negative_exit=negative.returncode,negative_seconds=negative_seconds,negative_publication_refused=True,published=True,executor_sha256=sha(EXE),evidence_sha256=sha(base/"evidence.json"),spec_sha256=sha(root/"spec.json"),graph_sha256=sha(root/"graph.json"),source_sha256={n[0]:hashlib.sha256(n[3].encode()).hexdigest() for n in SOURCES},unfamiliar_upstream_credit=0,independent_release_certified=False)
    save(root/"summary.json",summary)
    print("SUMMARY",json.dumps(summary),flush=True)


if __name__=="__main__":
    main()
