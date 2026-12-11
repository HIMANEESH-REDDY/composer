"""Read-only audit of actual retained publications; never invokes upstream code."""
import argparse
import hashlib
import json
from pathlib import Path
import shutil
import stat
import subprocess
import tempfile

TRIALS = (
    ("number-to-words","nw2","number-to-words-short-path-construction-20261206.json"),
    ("number-to-words","nw3","number-to-words-native-roots-trial-02-20261206.json"),
    ("roman-parity","rp2","roman-parity-trial-02-success-20261206.json"),
    ("entity-escape","ha-4d57bf","html-h10-application-acceptance-20261205.json"),
    ("entity-escape","hb-368927","html-h11-application-acceptance-20261205.json"),
    ("entity-escape","hc-e05cb3","html-h12-application-acceptance-20261205.json"),
)

def require(ok, message):
    if not ok:
        raise ValueError(message)

def sha(data):
    return hashlib.sha256(data).hexdigest()

def canonical(value):
    return json.dumps(value,sort_keys=True,ensure_ascii=True)

def regular(root, relative, directory=False):
    relative=Path(relative)
    require(not relative.is_absolute() and not relative.drive and ".." not in relative.parts,"unsafe relative path")
    path=root
    for part in relative.parts:
        path=path/part
        info=path.lstat()
        require(not stat.S_ISLNK(info.st_mode) and not getattr(info,"st_file_attributes",0)&0x400,"linked path refused")
    info=path.lstat()
    require(stat.S_ISDIR(info.st_mode) if directory else stat.S_ISREG(info.st_mode),"not regular")
    return path

def read(root,relative):
    p=regular(root,relative)
    require(p.stat().st_size<=16*1024*1024,"file exceeds audit budget")
    return p.read_bytes()

def unique(pairs):
    out={}
    for k,v in pairs:
        require(k not in out,"duplicate JSON key")
        out[k]=v
    return out

def load(root,relative):
    return json.loads(read(root,relative),object_pairs_hook=unique)

def audit(trial,case,summary,fixture,edges):
    raw=read(trial,case+".json")
    report=json.loads(raw,object_pairs_hook=unique)
    require(sha(raw)==summary.get("raw_report_sha256",summary.get("report_sha256")),"raw report digest mismatch")
    require(report["status"]=="passed" and report["independent_release_certified"] is False,"invalid development acceptance")
    require(report["authorization_scope"]=="owner-authorized-development","unexpected authorization scope")
    require(report["fixture_sha256"]==summary["fixture_sha256"]==sha(canonical(fixture).encode()),"fixture digest mismatch")
    _,_,_,_,fi,fo,si,so,samples=fixture
    contracts=[
        [{"input":{fi[0]:x},"expected_output":{fo[0]:y}} for x,y,z in samples[:3]],
        [{"input":{si[0]:y},"expected_output":{so[0]:z}} for x,y,z in samples[:3]]
    ]
    for group,extra in zip(contracts,edges.get(case,[[],[]])):
        group.extend(extra)
    require(report["component_contract_sha256"]==summary["component_contract_sha256"]==sha(canonical(contracts).encode()),"component fixture digest mismatch")
    bundle=regular(trial,report["retained_bundle"],True)
    published=load(bundle,"composer-construction-evidence.json")
    require(published["published"] is True and report["proof"]["result"]["published"] is True,"not published")
    if "published_evidence_sha256" in summary:
        require(sha(read(bundle,"composer-construction-evidence.json"))==summary["published_evidence_sha256"],"publication evidence digest mismatch")
    receipt=load(bundle,"development-authorization.json")
    require(receipt["authorization_sha256"]==report["owner_authorization_sha256"] and receipt["independent_release_certified"] is False,"authorization receipt mismatch")
    model=load(bundle,"polyglot-graph-model.json")
    require(canonical(model)==canonical(report["model"]),"publication model mismatch")
    discovery=model["upstream_discovery"]
    require(discovery["manual_component_catalog_supplied"] is False,"manual catalog")
    selected={(x["repository"].lower(),x["commit"]) for x in discovery["selected"]}
    approvals={(x["repository"].lower(),x["commit"]) for x in discovery["exact_source_approvals"] if x["license_reviewed"] is True}
    require(len(selected)==2 and selected<=approvals,"source admission mismatch")
    base=regular(bundle,"application/.composer/polyglot/components",True)
    ev=load(bundle,"application/.composer/polyglot/evidence.json")
    rt=report["proof"]["result"]["runtime"]
    require(rt["polyglot_verified"] is True and rt["graph_cases_passed"]==len(samples) and rt["runtime_family_count"]==2 and rt["all_graph_node_outputs_independently_verified"] is True,"native acceptance incomplete")
    require(canonical(ev)==canonical(rt["graph_evidence"]),"graph evidence mismatch")
    require(len(ev["components"])==2 and [x["contract_cases_passed"] for x in ev["components"]]==list(map(len,contracts)),"component counts mismatch")
    nodes=[]
    component_rows=[]
    capsules=[]
    for j, group in enumerate(contracts):
        comp=regular(base,f"discovered-process-{j}",True)
        def check(name,expected_input,expected_output):
            inp=load(comp,f".{name}-request/input.json")
            out=load(comp,f"{name}/output.json")
            require(canonical(inp)==canonical(expected_input),f"input mismatch {j}:{name}")
            require(canonical(out)==canonical(expected_output),f"output mismatch {j}:{name}")
            return {"component":j,"case":name,"input":inp,"output":out}
        for i,contract in enumerate(group,1):
            component_rows.append(check(f"contract-{i}",contract["input"],contract["expected_output"]))
        for i,(x,y,z) in enumerate(samples,1):
            inp,out=({fi[0]:x},{fo[0]:y}) if j==0 else ({si[0]:y},{so[0]:z})
            nodes.append(check(f"graph-{i}-node-{j}",inp,out))
        capsule=regular(comp,"capsule",True)
        manifest=load(capsule,"manifest.json")
        require((manifest["source_repository_url"].lower(),manifest["source_commit_sha"]) in selected,"capsule source identity mismatch")
        require(manifest["capsule_id"]==ev["components"][j]["capsule_id"],"capsule ID mismatch")
        paths=set()
        for item in manifest["files"]:
            path=item["capsule_path"]
            require(path not in paths,"duplicate capsule manifest path")
            paths.add(path)
            content=read(capsule,path)
            require(len(content)==item["size_bytes"] and sha(content)==item["sha256"],f"capsule bytes mismatch {j}:{path}")
        capsules.append({"component":j,"manifest_sha256":sha(read(capsule,"manifest.json")),"files_verified":len(paths),"repository":manifest["source_repository_url"],"commit":manifest["source_commit_sha"],"runtime_image_id":ev["components"][j]["runtime_image_id"]})
    return {"case":case,"trial":trial.name,"raw_report_sha256":sha(raw),"fixture_sha256":report["fixture_sha256"],"component_contract_sha256":report["component_contract_sha256"],"published_bundle":report["retained_bundle"],"graph_cases":len(samples),"node_outputs":nodes,"component_outputs":component_rows,"capsules":capsules}

def main():
    p=argparse.ArgumentParser()
    p.add_argument("artifact_root",type=Path);p.add_argument("report",type=Path)
    a=p.parse_args()
    require(not a.report.exists(),"refusing overwrite")
    repo=Path(__file__).resolve().parent.parent
    # For scratch execution, resolve fixture directory from the working repository.
    repo=Path.cwd() if not (repo/"tests/cross_registry_remaining_cases.json").exists() else repo
    fixture={r[0]:r for r in load(repo,"tests/cross_registry_remaining_cases.json")}
    edges=load(repo,"tests/cross_registry_remaining_component_edges.json")
    observations=[]
    failures=[]
    for case,name,summary_name in TRIALS:
        try:
            row=audit(a.artifact_root/name,case,load(repo,"docs/validation/"+summary_name),fixture[case],edges)
            observations.append(row)
            print(name,"passed",len(row["node_outputs"]),len(row["component_outputs"]),sum(c["files_verified"] for c in row["capsules"]),flush=True)
        except (ValueError,OSError,KeyError,TypeError) as e:
            failures.append({"case":case,"trial":name,"reason":str(e)})
            print(name,"failed",str(e),flush=True)
    # Mutate only an isolated copy of one existing publication. No upstream code runs.
    controls=[]
    case,name,summary_name=TRIALS[-1]
    summary=load(repo,"docs/validation/"+summary_name)
    if any(x["trial"]==name for x in observations):
        with tempfile.TemporaryDirectory(prefix="composer-artifact-negative-") as tmp:
            copy=Path(tmp)/name
            shutil.copytree(a.artifact_root/name,copy)
            bundle=copy/load(copy,case+".json")["retained_bundle"]
            comp=bundle/"application/.composer/polyglot/components/discovered-process-0"
            target_paths=[
                (comp/"graph-1-node-0/output.json",b'{"decoded":"incorrect"}',"output mismatch"),
                (comp/".graph-1-node-0-request/input.json",b'{"text":"incorrect"}',"input mismatch"),
                (comp/"capsule/source/composer_library_process.py",b"modified","capsule bytes mismatch"),
                (copy/(case+".json"),b"{}","raw report digest mismatch"),
            ]
            for target,replacement,expected in target_paths:
                original=target.read_bytes()
                target.write_bytes(replacement)
                try:
                    audit(copy,case,summary,fixture[case],edges)
                    controls.append({"mutation":expected,"rejected":False})
                except (ValueError,OSError,KeyError,TypeError) as e:
                    controls.append({"mutation":expected,"rejected":expected in str(e)})
                finally:
                    target.write_bytes(original)
    images=sorted({c["runtime_image_id"] for row in observations for c in row["capsules"]})
    runtime=[]
    for image in images:
        try:
            proc=subprocess.run(["docker","image","inspect",image,"--format","{{.Id}}"],capture_output=True,text=True,timeout=10)
            runtime.append({"id":image,"exact_local_image_present":proc.returncode==0 and proc.stdout.strip()==image})
        except (OSError,subprocess.TimeoutExpired):
            runtime.append({"id":image,"exact_local_image_present":None})
    result={"scope":"read-only artifact revalidation; no upstream execution or construction","observations":observations,"failures":failures,"tamper_controls":controls,"runtime_inventory":runtime,"summary":{"trials":len(TRIALS),"verified_trials":len(observations),"graph_cases":sum(x["graph_cases"] for x in observations),"graph_node_outputs":sum(len(x["node_outputs"]) for x in observations),"component_contracts":sum(len(x["component_outputs"]) for x in observations),"manifest_files":sum(c["files_verified"] for x in observations for c in x["capsules"]),"tamper_controls_rejected":sum(x["rejected"] for x in controls),"tamper_controls_total":len(controls)}}
    a.report.write_text(json.dumps(result,indent=2)+"\n",encoding="utf-8")
    print(result["summary"],runtime,flush=True)
    return int(bool(failures) or len(controls)!=4 or not all(x["rejected"] for x in controls))
if __name__=="__main__":
    raise SystemExit(main())
