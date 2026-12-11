"""Static public source preparation control; never runs acquired code."""
import argparse
import hashlib
import json
from pathlib import Path
import subprocess
import tempfile


def encode(v):
    return json.dumps(v,separators=(",",":")).encode()


def sha(data):
    return hashlib.sha256(data).hexdigest()


def main():
    ap=argparse.ArgumentParser()
    ap.add_argument("--exe",type=Path,required=True)
    args=ap.parse_args()
    exe=args.exe.resolve(strict=True)
    with tempfile.TemporaryDirectory(prefix="composer-prep-test-") as tmp:
        root=Path(tmp).resolve()
        # Independently obtained public GitHub metadata, not a claim of model discovery.
        c=dict(repository="https://github.com/sindresorhus/strip-bom.git",
            commit="c691ec5724be8bb61e9df269a2577fcba41353f7",
            language="JavaScript",entrypoint="index.js",
            description="Remove a leading Unicode BOM",declared_license="MIT")
        interface=dict(description=c["description"],
            input=[dict(name="text",kind="text",description="Input text")],
            output=[dict(name="text",kind="text",description="Text without leading BOM")])
        report=dict(discovery_only=True,execution_authorized=False,behavior_verified=False,
                    slots=[dict(slot=0,description=c["description"],candidates=[c])])
        report_bytes=encode(report)
        output=root/"prepared"
        req=dict(report_sha256=sha(report_bytes),slot=0,candidate_index=0,
                 interface=interface,output_root=str(output))
        rp,qp=root/"report.json",root/"request.json"
        rp.write_bytes(report_bytes)
        def run():
            qp.write_bytes(encode(req))
            return subprocess.run([str(exe),"prepare",str(rp),str(qp)],
                cwd=root,capture_output=True,encoding="utf-8",errors="replace",timeout=120)
        r=run()
        assert r.returncode==0,(r.returncode,r.stderr)
        v=json.loads(r.stdout)
        assert v["preparation_only"] and v["source_review_required"]
        assert not v["execution_authorized"] and not v["behavior_verified"] and not v["review_granted"]
        assert v["source_commit_sha"]==c["commit"]
        assert v["candidate"]==c
        assert json.loads((output/"preparation.json").read_bytes())==v
        capsule=Path(v["capsule_root"])
        mb=(capsule/"manifest.json").read_bytes()
        assert sha(mb)==v["capsule_manifest_sha256"]
        manifest=json.loads(mb)
        for f in manifest["files"]:
            data=(capsule/f["capsule_path"]).read_bytes()
            assert len(data)==f["size_bytes"] and sha(data)==f["sha256"]
            if f["source_path"]=="index.js":
                blob=hashlib.sha1(b"blob "+str(len(data)).encode()+b"\0"+data).hexdigest()
                assert blob=="5ef6812a9d528c6cdb80df811761c874f8144e1c",blob
                print("Independent Git blob match",blob,flush=True)
        assert manifest["license_evidence_files"]
        assert not list(root.glob(".composer-prep-*"))
        print(json.dumps({k:v[k] for k in ["source_commit_sha","source_tree_sha","capsule_manifest_sha256","verified_files","license_evidence_files","unresolved_imports","execution_authorized","behavior_verified"]}),flush=True)
        original=mb
        r=run()
        assert r.returncode!=0 and "new absolute output" in r.stderr
        assert (capsule/"manifest.json").read_bytes()==original
        req["output_root"]=str(root/"rejected")
        req["report_sha256"]="0"*64
        r=run()
        assert r.returncode!=0 and "digest mismatch" in r.stderr and not (root/"rejected").exists()
        print("PASS static preparation, all file hashes, exact upstream blob, output collision and report tamper rejection",flush=True)


if __name__=="__main__":
    main()
