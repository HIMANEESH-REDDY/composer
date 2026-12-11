"""Read-only audit of the retained strip-bom review bundle. Never executes it."""
import argparse
import copy
import hashlib
import json
from pathlib import Path
from prepare_public_dispatch_review import BLOBS, REPOSITORY, REVISION, PYTHON, NODE

EXE="8bc767177694d35b498346d297a8bcb3b340f41ac2b0ef1116216f7291363994"
PACKET="c98494fe4c38dee0958b603467f32f00b1f690c9c31f0873de20a3f40d4e15cb"
PARENT="f62b2995e19bdb9a94b2ab22e4636364abd6e856e8502a1742f0a5f086b4e813"
DERIVED="a61b0ddd93839104a353e293127c2285d100a8bb9394c882db8b8076eac8eb53"
BRIDGE="901aab2af42a23b1a32f88e90bc2590304d3dbc84d25d333393d66b443ad7dc1"
REPORT="f76d44ff77f1dd588ac950a5783d3b6ede0af08addade669780d6b836e6a17a0"
CONTRACTS="a389fc74df9b27181067c44a463229450336e61f8b3fc8121410332a5f839b96"
BASE=["37c478b6ac6d64bf0d6e8a210952de203a29591a75dad68ca16e8cf0fdc75812",
      "b96e33aedc07285d52bece9fccf036789ca6b6ffcf39da25f37a4fc7da62333c"]
FLAGS=["license_reviewed","dependency_closure_reviewed","interface_reviewed","independent_contract_reviewed"]

def sha(data): return hashlib.sha256(data).hexdigest()
def encode(value): return json.dumps(value,ensure_ascii=False,separators=(",",":")).encode("utf-8")
def read(path,expected):
    assert path.is_file() and not path.is_symlink(),path
    b=path.read_bytes()
    assert sha(b)==expected,path
    return b

def capsule(root,expected):
    m=json.loads(read(root/"manifest.json",expected))
    files={}
    for f in m["files"]:
        p=root/f["capsule_path"]
        assert p.resolve().is_relative_to(root.resolve())
        b=read(p,f["sha256"])
        assert len(b)==f["size_bytes"]
        assert f["source_path"] not in files
        files[f["source_path"]]=b
    return m,files

def main():
    ap=argparse.ArgumentParser()
    ap.add_argument("bundle",type=Path)
    root=ap.parse_args().bundle.resolve(strict=True)
    read(root/"composer-discovered-graph.exe",EXE)
    original=json.loads(read(root/"UNAPPROVED-dispatch.json",PACKET))
    report=json.loads(read(root/"discovery-report.json",REPORT))
    contracts=json.loads(read(root/"contracts.json",CONTRACTS))
    parent,files=capsule(root/"prepared/capsule",PARENT)
    derived,df=capsule(root/"draft/capsule",DERIVED)
    for name,blob in BLOBS.items():
        b=files[name]
        assert hashlib.sha1(b"blob "+str(len(b)).encode()+b"\0"+b).hexdigest()==blob
        assert df[name]==b
    assert set(files)==set(BLOBS)
    assert set(df)==set(files)|{"composer_library_process.cjs"}
    assert sha(df["composer_library_process.cjs"])==BRIDGE
    for m in (parent,derived):
        assert m["source_repository_url"]==REPOSITORY and m["source_commit_sha"]==REVISION
        assert m["source_tree_sha"]=="8ada0b8a6269f98b82c5c584e435b956e5914ef6"
        assert m["license_review_required"] and not m["external_or_unresolved_imports"]
    pkg=json.loads(files["package.json"])
    assert pkg["type"]=="module" and pkg["license"]=="MIT" and not pkg.get("dependencies")
    assert pkg["exports"]=="./index.js"
    # Independent specification, including empty and repeated marker cases.
    inputs=["\ufeffhello","plain","","\ufeff","a\ufeffb","\ufeff\ufeffx","\ufeffcaf\u00e9"]
    expected=["hello","plain","","","a\ufeffb","\ufeffx","caf\u00e9"]
    assert [s.removeprefix("\ufeff") for s in inputs]==expected
    assert contracts==[{"input":{"value":x},"expected_output":{"result":y}} for x,y in zip(inputs,expected)]
    assert original["contracts"]==contracts
    assert original["options"]["pipeline_cases"]==[
        {"input":{"text":x},"expected_output":{"cleaned":y}} for x,y in zip(inputs,expected)]
    assert original["base_manifest_sha256"]==BASE
    for i,name in enumerate(("input-process","output-process")):
        _,f=capsule(root/name,BASE[i])
        c=original["options"]["components"][i]
        assert c["runtime_image_id"]==PYTHON
        assert Path(c["capsule_root"]).resolve()==(root/name).resolve()
        assert set(f)=={"main.py","LICENSE"}
        if i==0:
            assert f["main.py"]==b"import json,sys\nx=json.load(sys.stdin)\nprint(json.dumps({'value':x['text']}))\n"
            assert c["contract_cases"]==[{"input":{"text":x},"expected_output":{"value":x}} for x in inputs]
        else:
            assert f["main.py"]==b"import json,sys\nx=json.load(sys.stdin)\nprint(json.dumps({'cleaned':x['result']}))\n"
            assert c["contract_cases"]==[{"input":{"result":y},"expected_output":{"cleaned":y}} for y in dict.fromkeys(expected)]
    route=original["routes"][0]
    review=route["review"]
    binding=original["discovery_binding"]
    assert len(original["routes"])==1 and original["after_component"]==0
    assert review["manifest_sha256"]==DERIVED and review["contracts_sha256"]==CONTRACTS
    assert review["runtime_image_id"]==NODE and review["repository_url"]==REPOSITORY and review["commit_sha"]==REVISION
    assert review["entrypoint"]=="composer_library_process.cjs" and route["kind"]=="process_bridge"
    assert binding["report_sha256"]==REPORT and binding["derived"]["parent_manifest_sha256"]==PARENT
    assert binding["derived"]["symbol"]=="default" and binding["derived"]["source_entrypoint"]=="index.js"
    assert report["execution_authorized"] is False and report["behavior_verified"] is False
    assert not original["options"]["license_reviewed"] and all(review[k] is False for k in FLAGS)
    assert Path(original["options"]["target_root"]).resolve()==root/"target"
    assert Path(original["options"]["output_root"]).resolve()==root/"verified-application"
    assert (root/"target/README.md").read_bytes()==b"Public BOM normalization review fixture. Original target.\n"
    assert not (root/"verified-application").exists()
    # A hypothetical final digest, not an approved packet. Never save the
    # changed bytes or invoke dispatch. Only the owner can approve the trial.
    hypothetical=copy.deepcopy(original)
    hypothetical["options"]["license_reviewed"]=True
    for k in FLAGS: hypothetical["routes"][0]["review"][k]=True
    print(json.dumps({"static_audit_passed":True,"upstream_execution":False,
          "source_files":len(files),"derived_files":len(df),"base_files":4,
          "public_cases_statically_checked":len(contracts),"pipeline_cases_statically_checked":len(inputs),
          "unapproved_packet_sha256":PACKET,"hypothetical_packet_sha256":sha(encode(hypothetical)),
          "hypothetical_packet_saved":False,"approval_granted":False},indent=2))

if __name__=="__main__": main()
