"""First-party sampling synchronization control; no unfamiliar-source credit."""
import argparse, copy, hashlib, json, pathlib, subprocess, time, uuid
from run_retained_publication_audit import regular, read, load
from run_fulfillment_graph_acceptance import IMAGES, save, sha

REPO=pathlib.Path(__file__).resolve().parents[1]
EXE_SHA="393f66009edb429ea4e03257b3377de4c375b28d8b40892de97a9df322c2ce39"
FIXTURE_SHA="382209465f9f8cb54f97a84cc7973aa057308c3115fef3d12094e4399a00d745"
SOURCES=[
    ("sampling-gcd","python","main.py",'''import json, sys
x=json.load(sys.stdin)
a,b=x["a"],x["b"]
if type(a) is not int or type(b) is not int or min(a,b)<1:
    raise ValueError("positive integer periods required")
while b:
    a,b=b,a%b
print(json.dumps({"tick":a}))
'''),
    ("binary-clock","java_script","main.js",'''const x=JSON.parse(require("fs").readFileSync(0,"utf8"));
let n=x.tick;
if(!Number.isSafeInteger(n)||n<1)throw Error("positive safe integer required");
while(n>1 && n%2===0)n/=2;
console.log(JSON.stringify({binary:n===1}));
''')
]

def main():
    parser=argparse.ArgumentParser()
    parser.add_argument("exe",type=pathlib.Path)
    parser.add_argument("output",type=pathlib.Path)
    a=parser.parse_args()
    assert sha(a.exe)==EXE_SHA,"control executor identity mismatch"
    fixture=REPO/"tests/sampling_sync_unfamiliar_cases.json"
    assert sha(fixture)==FIXTURE_SHA
    f=json.loads(fixture.read_bytes())
    for image in IMAGES.values():
        assert subprocess.check_output(["docker","image","inspect",image,"--format","{{.Id}}"],text=True,timeout=20).strip()==image
    root=a.output.resolve();root.mkdir(exist_ok=False)
    comps=[]
    for i,(name,lang,entry,source) in enumerate(SOURCES):
        cap=root/name
        (cap/"source").mkdir(parents=True)
        (cap/"licenses").mkdir()
        (cap/"source"/entry).write_bytes(source.encode("ascii"))
        (cap/"licenses"/"LICENSE-MIT").write_bytes((REPO/"LICENSE-MIT").read_bytes())
        files=[]
        for src,dst,kind in [(entry,"source/"+entry,"source"),("LICENSE-MIT","licenses/LICENSE-MIT","license_evidence")]:
            p=cap/dst
            files.append(dict(source_path=src,capsule_path=dst,file_kind=kind,size_bytes=p.stat().st_size,sha256=sha(p)))
        save(cap/"manifest.json",dict(schema_version=1,capsule_id=str(uuid.uuid4()),capability_id=name,description="First-party sampling synchronization control",created_at_unix=int(time.time()),source_repository_url=None,source_commit_sha=None,source_tree_sha=None,dependency_closure_strategy="conservative_file_dependency_closure",files=files,included_source_files=[entry],included_symbol_ids=[],external_or_unresolved_imports=[],unfollowed_symbol_references=[],license_evidence_files=["LICENSE-MIT"],license_review_required=True,boundary_warnings=["First-party control; no upstream discovery or provenance credit."]))
        comps.append(dict(capsule_root=str(cap),language=lang,entrypoint=entry,runtime_image_id=IMAGES[lang],contract_cases=f["slots"][i]["contract_cases"]))
    target=root/"target";target.mkdir();(target/"README.md").write_text(f["requirement"],encoding="ascii")
    graph=[dict(component=0,depends_on=[],fields=[]),dict(component=1,depends_on=[0],fields=[dict(predecessor=0,field="tick",target="tick")])]
    spec=dict(components=comps,pipeline_cases=f["graph_cases"],target_root=str(target),output_root=str(root/"published"),license_reviewed=True)
    save(root/"graph.json",graph);save(root/"spec.json",spec)
    def run(label,req):
        path=root/(label+".json");save(path,req);start=time.monotonic()
        p=subprocess.run([str(a.exe.resolve()),"--spec",str(path),"--graph",str(root/"graph.json")],capture_output=True,timeout=180)
        (root/(label+".stdout")).write_bytes(p.stdout);(root/(label+".stderr")).write_bytes(p.stderr)
        seconds=round(time.monotonic()-start,3)
        print(label,p.returncode,seconds,flush=True)
        if p.returncode:print(p.stderr.decode(errors="replace")[-1500:],flush=True)
        return p,seconds
    positive,elapsed=run("positive",spec)
    assert positive.returncode==0,"positive construction failed"
    base=regular(root,"published/.composer/polyglot/components",True)
    observed=[];contracts=[]
    for j,(name,_,_,_) in enumerate(SOURCES):
        for i,c in enumerate(f["slots"][j]["contract_cases"],1):
            component=regular(base,name,True)
            inp=load(component,f".contract-{i}-request/input.json");out=load(component,f"contract-{i}/output.json")
            assert inp==c["input"] and out==c["expected_output"]
            contracts.append(dict(component=j,case=i,input=inp,output=out))
    for i,c in enumerate(f["graph_cases"],1):
        out={str(j):load(regular(base,n[0],True),f"graph-{i}-node-{j}/output.json") for j,n in enumerate(SOURCES)}
        assert out==c["expected_output"],(i,out)
        observed.append(out)
    bad=copy.deepcopy(spec);bad["output_root"]=str(root/"refused");bad["pipeline_cases"]=copy.deepcopy(f["graph_cases"][:1]);bad["pipeline_cases"][0]["expected_output"]["1"]["binary"]=False
    negative,negtime=run("negative",bad)
    assert negative.returncode!=0 and not (root/"refused").exists()
    err=negative.stderr.decode(errors="replace").lower()
    assert "output mismatch" in err or "output did not match" in err or "outputmismatch" in err
    result=dict(scope="Actual first-party explicit graph control, not requirements-driven upstream discovery",status="passed",executor_sha256=EXE_SHA,fixture_sha256=FIXTURE_SHA,graph_sha256=sha(root/"graph.json"),spec_sha256=sha(root/"spec.json"),runtime_images=IMAGES,components=2,component_contracts_passed=len(contracts),graph_cases_passed=len(observed),graph_node_outputs_verified=len(observed)*2,component_outputs=contracts,graph_outputs=observed,positive_exit=positive.returncode,positive_seconds=elapsed,negative_exit=negative.returncode,negative_seconds=negtime,negative_publication_refused=True,evidence_sha256=sha(root/"published/.composer/polyglot/evidence.json"),source_sha256={n[0]:hashlib.sha256(n[3].encode("ascii")).hexdigest() for n in SOURCES},unfamiliar_upstream_credit=0,independent_release_certified=False)
    save(root/"summary.json",result);print("SUMMARY",json.dumps(result),flush=True)
if __name__=="__main__":main()
