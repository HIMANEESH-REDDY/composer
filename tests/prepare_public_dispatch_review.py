"""Retain a non-authorizing review bundle for one public callable.

Only prepare/draft commands are permitted. No dispatch, imports of acquired
source, package installation, runtime invocation, or approval assertions.
"""
import argparse
import json
from pathlib import Path
import shutil
import subprocess
from check_discovery_dispatch_cli import capsule, case, encode, sha

REPOSITORY="https://github.com/sindresorhus/strip-bom.git"
REVISION="c691ec5724be8bb61e9df269a2577fcba41353f7"
BLOBS={"index.js":"5ef6812a9d528c6cdb80df811761c874f8144e1c",
       "package.json":"4b430d7cf2c3033a2abaf9f51a322ebb2a944984",
       "license":"fa7ceba3eb4a9657a9db7f3ffca4e4e97a9019de"}
PYTHON="sha256:168d3a5d10f2152f8e8d77b6843ac82c22a846cfefeef7afdf9aa630404e82a7"
NODE="sha256:4e5e4d771c83a7427bf92fa7706b43a3bb0e0374ff2583319a4af2e46e05e694"

def main():
    import hashlib
    ap=argparse.ArgumentParser()
    ap.add_argument("--exe",type=Path,required=True)
    ap.add_argument("--sha256",required=True)
    ap.add_argument("--output",type=Path,required=True)
    args=ap.parse_args()
    exe=args.exe.resolve(strict=True)
    assert sha(exe.read_bytes())==args.sha256
    root=args.output.resolve()
    root.mkdir()
    pinned=root/"composer-discovered-graph.exe"
    shutil.copyfile(exe,pinned)
    assert sha(pinned.read_bytes())==args.sha256

    def save(name,data):
        path=root/name
        path.write_bytes(encode(data))
        return path
    def run(mode,*paths):
        assert mode in ("prepare","draft")
        p=subprocess.run([str(pinned),mode,*map(str,paths)],cwd=root,
                         capture_output=True,encoding="utf-8",errors="replace",timeout=120)
        assert p.returncode==0,(mode,p.returncode,p.stderr)
        v=json.loads(p.stdout)
        assert not v["execution_authorized"] and not v["behavior_verified"] and not v["review_granted"]
        return v
    description="Remove one leading Unicode BOM from text"
    interface=dict(description=description,input=[dict(name="value",kind="text",description="Input text")],
                   output=[dict(name="result",kind="text",description="Text with one leading BOM removed")])
    candidate=dict(repository=REPOSITORY,commit=REVISION,language="JavaScript",
                   entrypoint="index.js",description=description,declared_license="MIT")
    report=save("discovery-report.json",dict(discovery_only=True,execution_authorized=False,
        behavior_verified=False,slots=[dict(slot=0,description=description,candidates=[candidate])]))
    prep=save("prepare-request.json",dict(report_sha256=sha(report.read_bytes()),slot=0,
        candidate_index=0,interface=interface,output_root=str(root/"prepared")))
    result=run("prepare",report,prep)
    assert result["source_commit_sha"]==REVISION
    parent=Path(result["capsule_root"])
    parent_hash=sha((parent/"manifest.json").read_bytes())
    assert parent_hash==result["capsule_manifest_sha256"]
    def verify(cap):
        m=json.loads((cap/"manifest.json").read_bytes())
        for f in m["files"]:
            data=(cap/f["capsule_path"]).read_bytes()
            assert sha(data)==f["sha256"] and len(data)==f["size_bytes"]
        return m
    manifest=verify(parent)
    found={}
    for f in manifest["files"]:
        name=f["source_path"]
        data=(parent/f["capsule_path"]).read_bytes()
        assert name in BLOBS,name
        blob=hashlib.sha1(b"blob "+str(len(data)).encode()+b"\0"+data).hexdigest()
        assert blob==BLOBS[name],name
        found[name]=blob
        if name=="package.json":
            package=json.loads(data)
            assert package.get("dependencies",{})=={} and package["license"]=="MIT"
    assert found==BLOBS
    assert not result["unresolved_imports"]
    draft_request=save("draft-request.json",dict(capsule_root=str(parent),capsule_manifest_sha256=parent_hash,
        entrypoint="index.js",interface=interface,symbol="default",output_root=str(root/"draft")))
    draft=run("draft",draft_request)
    derived=Path(draft["capsule_root"])
    derived_hash=sha((derived/"manifest.json").read_bytes())
    assert derived_hash==draft["derived_manifest_sha256"]
    dm=verify(derived)
    assert len(dm["files"])==len(manifest["files"])+1
    assert sha((derived/"source"/draft["generated_entrypoint"]).read_bytes())==draft["generated_sha256"]
    assert sha((parent/"manifest.json").read_bytes())==parent_hash
    # Independently specified expected values, never computed by the acquired code.
    pairs=[("\ufeffhello","hello"),("plain","plain"),("",""),("\ufeff",""),
           ("a\ufeffb","a\ufeffb"),("\ufeff\ufeffx","\ufeffx"),("\ufeffcaf\u00e9","caf\u00e9")]
    before,bh=capsule(root,"input-process","main.py",
        "import json,sys\nx=json.load(sys.stdin)\nprint(json.dumps({'value':x['text']}))\n")
    after,ah=capsule(root,"output-process","main.py",
        "import json,sys\nx=json.load(sys.stdin)\nprint(json.dumps({'cleaned':x['result']}))\n")
    target=root/"target"
    target.mkdir()
    (target/"README.md").write_bytes(b"Public BOM normalization review fixture. Original target.\n")
    contracts=[case({"value":x},{"result":y}) for x,y in pairs]
    cp=save("contracts.json",contracts)
    packet=dict(options=dict(components=[
        dict(capsule_root=before,language="python",entrypoint="main.py",runtime_image_id=PYTHON,
             contract_cases=[case({"text":x},{"value":x}) for x,y in pairs]),
        dict(capsule_root=after,language="python",entrypoint="main.py",runtime_image_id=PYTHON,
             contract_cases=[case({"result":y},{"cleaned":y}) for y in dict.fromkeys(y for x,y in pairs)])],
        pipeline_cases=[case({"text":x},{"cleaned":y}) for x,y in pairs],
        target_root=str(target),output_root=str(root/"verified-application"),license_reviewed=False),
        base_manifest_sha256=[bh,ah],after_component=0,contracts=contracts,
        routes=[dict(kind="process_bridge",capsule=str(derived),review=dict(
            manifest_sha256=derived_hash,repository_url=REPOSITORY,commit_sha=REVISION,
            entrypoint=draft["generated_entrypoint"],contracts_sha256=sha(cp.read_bytes()),
            runtime_image_id=NODE,source="javascript",target="python",license_reviewed=False,
            dependency_closure_reviewed=False,interface_reviewed=False,independent_contract_reviewed=False))],
        discovery_binding=dict(report_sha256=sha(report.read_bytes()),slot=0,
            derived=dict(parent_capsule=str(parent),parent_manifest_sha256=parent_hash,
                source_entrypoint="index.js",interface=interface,symbol="default")))
    packet_path=save("UNAPPROVED-dispatch.json",packet)
    for img in (PYTHON,NODE):
        p=subprocess.run(["docker","image","inspect","--format","{{.Id}}",img],
                         capture_output=True,text=True,timeout=30)
        assert p.returncode==0 and p.stdout.strip()==img
    assert not (root/"verified-application").exists()
    receipt=dict(preparation_only=True,execution_authorized=False,behavior_verified=False,
        review_granted=False,source_selection="manual pinned public metadata",
        exe_sha256=args.sha256,repository=REPOSITORY,commit=REVISION,tree=result["source_tree_sha"],
        source_git_blobs=found,parent_manifest_sha256=parent_hash,derived_manifest_sha256=derived_hash,
        generated_sha256=draft["generated_sha256"],contracts_sha256=sha(cp.read_bytes()),
        report_sha256=sha(report.read_bytes()),unapproved_packet_sha256=sha(packet_path.read_bytes()),
        base_manifest_sha256=[bh,ah],runtime_images=[PYTHON,NODE],
        public_component_cases=len(contracts),pipeline_cases=len(pairs),
        required_review=["source provenance","license","dependency closure","interface and generated code",
                         "independent contracts","exact executable and runtime images","final approved packet"],
        note="All review flags false. Do not execute. A separately reviewed final packet and authorization are required.")
    save("review-receipt.json",receipt)
    print(json.dumps(receipt,indent=2),flush=True)
    print("RETAINED",root,flush=True)

if __name__=="__main__":
    main()
