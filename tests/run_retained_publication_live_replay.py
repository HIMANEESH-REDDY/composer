"""Fresh behavioral replay of already-published, owner-reviewed application capsules.
Does not invoke the constructor, discover sources, or grant new authorization.
"""
import argparse
import hashlib
import json
from pathlib import Path
import subprocess
import tempfile
import time
import uuid
from run_retained_publication_audit import audit, load, read, require, regular, canonical, TRIALS

CASES = {
 "number-to-words": [("0",0,"zero"),("23",23,"twenty-three"),("90",90,"ninety")],
 "roman-parity": [("XL",40,True),("XLIX",49,False),("MCMXCIV",1994,True)],
 "entity-escape": [
   ("X &#x3c;span&#x3e; &amp; Y","X <span> & Y","X &lt;span&gt; &amp; Y"),
   ("&#x41;&#66; &lt;&gt;","AB <>","AB &lt;&gt;"),
   ("plain text","plain text","plain text")
 ],
}

def run_component(runtime, component, inp):
    image=component["runtime_image_id"]
    lang=component["language"]
    entry=component["entrypoint"]
    expected={"python":"composer_library_process.py","java_script":"composer_library_process.cjs"}
    require(lang in expected and entry==expected[lang],"unsupported reviewed wrapper")
    name="composer-publication-replay-"+uuid.uuid4().hex
    cmd=["docker","run","--rm","--pull=never","--name",name,"--network=none","--ipc=none","--read-only","--cap-drop=ALL","--security-opt=no-new-privileges","--pids-limit=64","--memory=512m","--cpus=1","--ulimit=nofile=256:256","--user","65534:65534","--tmpfs=/tmp:rw,nosuid,nodev,noexec,mode=1777,size=32m","-i","--env","PYTHONDONTWRITEBYTECODE=1","--mount",f"type=bind,source={runtime},target=/input,readonly","--entrypoint","python3" if lang=="python" else "node",image,"/input/"+entry]
    start=time.perf_counter()
    try:
        proc=subprocess.run(cmd,input=canonical(inp).encode(),stdout=subprocess.PIPE,stderr=subprocess.PIPE,timeout=45)
    except subprocess.TimeoutExpired:
        subprocess.run(["docker","rm","-f",name],stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL,timeout=10)
        raise ValueError("replay timeout")
    result={"exit":proc.returncode,"seconds":round(time.perf_counter()-start,4),"stdout_sha256":hashlib.sha256(proc.stdout).hexdigest(),"stderr_sha256":hashlib.sha256(proc.stderr).hexdigest()}
    if proc.returncode==0 and len(proc.stdout)<=1048576:
        try:result["output"]=json.loads(proc.stdout)
        except (ValueError,UnicodeError):result["error"]="invalid JSON output"
    return result

def main():
    p=argparse.ArgumentParser()
    p.add_argument("artifact_root",type=Path);p.add_argument("report",type=Path)
    a=p.parse_args()
    require(not a.report.exists(),"refusing overwrite")
    repo=Path(__file__).resolve().parent.parent
    if not (repo/"tests/cross_registry_remaining_cases.json").exists():repo=Path.cwd()
    fixtures={r[0]:r for r in load(repo,"tests/cross_registry_remaining_cases.json")}
    edges=load(repo,"tests/cross_registry_remaining_component_edges.json")
    trials=[TRIALS[i] for i in (1,2,5)]
    result={"scope":"fresh live replay of three already-published applications, not new construction","observations":[]}
    with tempfile.TemporaryDirectory(prefix="composer-retained-replay-") as tmp:
        for case,trial,summary_name in trials:
            root=a.artifact_root/trial
            verified=audit(root,case,load(repo,"docs/validation/"+summary_name),fixtures[case],edges)
            bundle=regular(root,verified["published_bundle"],True)
            evidence=load(bundle,"application/.composer/polyglot/evidence.json")
            discovery=load(bundle,"polyglot-graph-model.json")["upstream_discovery"]
            base=regular(bundle,"application/.composer/polyglot/components",True)
            runtime=[]
            for j,component in enumerate(evidence["components"]):
                require(discovery["manifest_provisioning"][j]["runtime_image_id"]==component["runtime_image_id"],"runtime identity mismatch")
                inspect=subprocess.run(["docker","image","inspect",component["runtime_image_id"],"--format","{{.Id}}"],capture_output=True,text=True,timeout=10)
                require(inspect.returncode==0 and inspect.stdout.strip()==component["runtime_image_id"],"exact runtime unavailable")
                cap=regular(base,f"discovered-process-{j}/capsule",True)
                manifest=load(cap,"manifest.json")
                dest=Path(tmp)/case/str(j);dest.mkdir(parents=True)
                for f in manifest["files"]:
                    rel=f["capsule_path"]
                    if rel.startswith("source/"):name=rel[len("source/"):]
                    elif rel.startswith("context/manifests/"):name=rel[len("context/manifests/"):]
                    else:continue
                    data=read(cap,rel)
                    require(hashlib.sha256(data).hexdigest()==f["sha256"],"source changed before replay")
                    out=dest/name
                    require(not out.exists(),"duplicate staged runtime path")
                    out.parent.mkdir(parents=True,exist_ok=True)
                    out.write_bytes(data)
                runtime.append(dest)
            _,_,_,_,fi,fo,si,so,_=fixtures[case]
            for x,y,z in CASES[case]:
                row={"case":case,"trial":trial,"input":{fi[0]:x},"expected":[{fo[0]:y},{so[0]:z}],"nodes":[]}
                first=run_component(runtime[0],evidence["components"][0],row["input"])
                first["passed"]=first["exit"]==0 and canonical(first.get("output"))==canonical(row["expected"][0])
                row["nodes"].append(first)
                if first["passed"]:
                    second_input={si[0]:first["output"][fo[0]]}
                    second=run_component(runtime[1],evidence["components"][1],second_input)
                    second["input"]=second_input
                    second["passed"]=second["exit"]==0 and canonical(second.get("output"))==canonical(row["expected"][1])
                    row["nodes"].append(second)
                row["passed"]=len(row["nodes"])==2 and all(n["passed"] for n in row["nodes"])
                result["observations"].append(row)
                print(case,repr(x),row["passed"],[(n["exit"],n.get("output")) for n in row["nodes"]],flush=True)
                a.report.write_text(json.dumps(result,indent=2)+"\n",encoding="utf-8")
    rows=result["observations"]
    result["summary"]={"graph_cases":len(rows),"graph_cases_passed":sum(r["passed"] for r in rows),"node_executions":sum(len(r["nodes"]) for r in rows),"node_outputs_passed":sum(n["passed"] for r in rows for n in r["nodes"])}
    a.report.write_text(json.dumps(result,indent=2)+"\n",encoding="utf-8")
    print(result["summary"],flush=True)
    return int(not all(r["passed"] for r in rows))
if __name__=="__main__":raise SystemExit(main())
