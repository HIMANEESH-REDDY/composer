"""Read-only public source preparation and draft acceptance. No upstream execution."""
import argparse
import hashlib
import json
from pathlib import Path
import subprocess
import tempfile

def sha(data):
    return hashlib.sha256(data).hexdigest()

def encode(v):
    return json.dumps(v,separators=(",",":")).encode()

def main():
    parser=argparse.ArgumentParser()
    parser.add_argument("--exe",required=True,type=Path)
    parser.add_argument("--sha256",required=True)
    args=parser.parse_args()
    exe=args.exe.resolve(strict=True)
    assert sha(exe.read_bytes())==args.sha256
    with tempfile.TemporaryDirectory(prefix="composer-public-draft-") as temp:
        root=Path(temp).resolve()
        def run(mode,*paths):
            p=subprocess.run([str(exe),mode,*map(str,paths)],cwd=root,capture_output=True,
                encoding="utf-8",errors="replace",timeout=120)
            assert p.returncode==0,(mode,p.returncode,p.stderr)
            return json.loads(p.stdout)
        def prepare(label,repo,commit,lang,entry,description,input_kind,blob,license_id):
            folder=root/label
            folder.mkdir()
            c=dict(repository=repo,commit=commit,language=lang,entrypoint=entry,
                   description=description,declared_license=license_id)
            interface=dict(description=description,input=[dict(name="value",kind=input_kind,description="Input")],
                           output=[dict(name="result",kind="text",description="Result")])
            report=dict(discovery_only=True,execution_authorized=False,behavior_verified=False,
                        slots=[dict(slot=0,description=description,candidates=[c])])
            rp,qp=folder/"report.json",folder/"prepare.json"
            rp.write_bytes(encode(report))
            qp.write_bytes(encode(dict(report_sha256=sha(rp.read_bytes()),slot=0,candidate_index=0,
                interface=interface,output_root=str(folder/"prepared"))))
            v=run("prepare",rp,qp)
            assert v["preparation_only"] and not v["execution_authorized"] and not v["behavior_verified"] and not v["review_granted"]
            assert v["source_commit_sha"]==commit
            cap=Path(v["capsule_root"])
            mb=(cap/"manifest.json").read_bytes()
            assert sha(mb)==v["capsule_manifest_sha256"]
            m=json.loads(mb)
            found=False
            for f in m["files"]:
                data=(cap/f["capsule_path"]).read_bytes()
                assert sha(data)==f["sha256"] and len(data)==f["size_bytes"]
                if (f["source_path"] or "").replace("\\","/")==entry:
                    assert hashlib.sha1(b"blob "+str(len(data)).encode()+b"\0"+data).hexdigest()==blob
                    found=True
            assert found and m["license_evidence_files"]
            print(json.dumps({"stage":"prepare","language":lang,"source_commit":commit,"tree":v["source_tree_sha"],
                "verified_files":v["verified_files"],"manifest_sha256":sha(mb),"execution_authorized":False}),flush=True)
            return folder,cap,mb,interface
        folder,cap,mb,interface=prepare("js","https://github.com/sindresorhus/strip-bom.git",
            "c691ec5724be8bb61e9df269a2577fcba41353f7","JavaScript","index.js","Remove leading Unicode BOM","text",
            "5ef6812a9d528c6cdb80df811761c874f8144e1c","MIT")
        req=folder/"draft-request.json"
        req.write_bytes(encode(dict(capsule_root=str(cap),capsule_manifest_sha256=sha(mb),entrypoint="index.js",
            interface=interface,output_root=str(folder/"draft"))))
        v=run("draft",req)
        assert v["draft_only"] and not v["execution_authorized"] and not v["behavior_verified"] and not v["review_granted"]
        assert v["symbol"]=="default"
        derived=Path(v["capsule_root"])
        db=(derived/"manifest.json").read_bytes()
        assert sha(db)==v["derived_manifest_sha256"]
        for f in json.loads(db)["files"]:
            data=(derived/f["capsule_path"]).read_bytes()
            assert sha(data)==f["sha256"] and len(data)==f["size_bytes"]
        assert sha((derived/"source"/v["generated_entrypoint"]).read_bytes())==v["generated_sha256"]
        assert (cap/"manifest.json").read_bytes()==mb
        print(json.dumps({"stage":"draft","language":"JavaScript","symbol":v["symbol"],"derived_manifest_sha256":v["derived_manifest_sha256"],
            "generated_sha256":v["generated_sha256"],"verified_files":v["verified_files"],"execution_authorized":False}),flush=True)
        folder,cap,mb,interface=prepare("py","https://github.com/python-humanize/humanize.git","8faaddc54607624e0acf3bce59f85b400969db24",
            "Python","src/humanize/number.py","Format integer as readable text","integer","e5a2612d9fc5908323cd7b8449c6187d5e01c834","MIT")
        req=folder/"draft-request.json"
        draft=dict(capsule_root=str(cap),capsule_manifest_sha256=sha(mb),
                   entrypoint="src/humanize/number.py",interface=interface,
                   symbol="apnumber",output_root=str(folder/"draft"))
        req.write_bytes(encode(draft))
        rejected=subprocess.run([str(exe),"draft",str(req)],cwd=root,capture_output=True,encoding="utf-8",errors="replace",timeout=30)
        assert rejected.returncode!=0 and "compatible static inventory" in rejected.stderr
        assert not (folder/"draft").exists()
        print("PASS humanize unresolved type alias rejected before drafting",flush=True)
        folder,cap,mb,interface=prepare("py-html","https://github.com/PtechAmanja/codecrafter.git",
            "57b1c094aa77749e8daeaad918c88b6335e96dde","Python","codecrafter/modules/html_module.py",
            "Decode HTML entities","text","c38130e27d10440df376f5c93fb80c25654c38fd","MIT")
        req=folder/"draft-request.json"
        draft=dict(capsule_root=str(cap),capsule_manifest_sha256=sha(mb),
                   entrypoint="codecrafter/modules/html_module.py",interface=interface,
                   symbol="decode",output_root=str(folder/"draft"))
        req.write_bytes(encode(draft))
        v=run("draft",req)
        assert v["draft_only"] and not v["execution_authorized"] and not v["behavior_verified"] and not v["review_granted"]
        assert v["symbol"]=="decode"
        derived=Path(v["capsule_root"])
        db=(derived/"manifest.json").read_bytes()
        assert sha(db)==v["derived_manifest_sha256"]
        for f in json.loads(db)["files"]:
            data=(derived/f["capsule_path"]).read_bytes()
            assert sha(data)==f["sha256"] and len(data)==f["size_bytes"]
        assert sha((derived/"source"/v["generated_entrypoint"]).read_bytes())==v["generated_sha256"]
        assert (cap/"manifest.json").read_bytes()==mb
        print(json.dumps({"stage":"draft","language":"Python","symbol":v["symbol"],"derived_manifest_sha256":v["derived_manifest_sha256"],
            "generated_sha256":v["generated_sha256"],"verified_files":v["verified_files"],"execution_authorized":False}),flush=True)
        draft["symbol"]="not_a_real_callable"
        draft["output_root"]=str(folder/"rejected")
        req.write_bytes(encode(draft))
        r=subprocess.run([str(exe),"draft",str(req)],cwd=root,capture_output=True,encoding="utf-8",errors="replace",timeout=30)
        assert r.returncode!=0 and "compatible static inventory" in r.stderr
        assert not (folder/"rejected").exists()
        print("PASS public JS and Python preparation and draft; invalid callable rejected; no upstream execution",flush=True)

if __name__=="__main__":
    main()
