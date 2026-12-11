"""Read-only registry source correspondence for the reviewed public benchmark.

No package build or extraction: compare regular archive entries with pinned Git
blobs. Cargo-generated metadata/normalized manifests and lockfiles are reported
separately. This is source byte correspondence, not publisher authentication.
"""
from __future__ import annotations
import hashlib
import json
import re
import subprocess
import tarfile
import tempfile
from pathlib import Path, PurePosixPath
from test_pinned_public_multifile import CACHE, clone_exact
from test_contract_driven_cross_repo_public import INVENTORY
from test_contract_driven_public import INVENTORY as BASE_INVENTORY, REVIEWED_PINS

def git_blob(root, commit, path):
    result=subprocess.run(["git","-C",str(root),"cat-file","blob",f"{commit}:{path}"],
                          capture_output=True,timeout=30)
    return result.stdout if result.returncode==0 else None

def compare_source(root, item):
    pkg,ver,sha=item["package"],item["version_requirement"],item["upstream_commit"]
    archives=sorted((CACHE/"cache").glob(f"index.crates.io-*/{pkg}-{ver}.crate"))
    assert len(archives)==1,archives
    archive=archives[0]
    assert archive.stat().st_size<=16*1024*1024
    vcs_path="hex-literal" if pkg=="hex-literal" else ""
    matched=[]
    generated=[]
    source_count=0
    seen=set()
    total=0
    with tarfile.open(archive,"r:gz") as tar:
        for entry in tar:
            if entry.isdir(): continue
            assert entry.isfile() and 0<=entry.size<=4*1024*1024,entry.name
            parts=PurePosixPath(entry.name).parts
            assert len(parts)>=2 and parts[0]==f"{pkg}-{ver}" and ".." not in parts
            path="/".join(parts[1:])
            assert path not in seen, path
            seen.add(path)
            total+=entry.size
            assert len(seen)<=2048 and total<=32*1024*1024
            contents=tar.extractfile(entry).read()
            if path==".cargo_vcs_info.json":
                metadata=json.loads(contents)
                assert metadata["git"]["sha1"]==sha,metadata
                assert metadata.get("path_in_vcs","")==vcs_path,metadata
                generated.append(path)
                continue
            if path=="Cargo.toml":
                generated.append(path)
                continue
            git_path="Cargo.toml" if path=="Cargo.toml.orig" else path
            blob=git_blob(root,sha,f"{vcs_path}/{git_path}" if vcs_path else git_path)
            if path=="Cargo.lock" and blob!=contents:
                generated.append(path)
                continue
            assert blob==contents, f"{pkg}: archive bytes differ from pinned Git blob: {path}"
            matched.append(path)
            if path.endswith(".rs"): source_count+=1
    assert source_count>0 and "Cargo.toml.orig" in matched
    assert hashlib.sha256(archive.read_bytes()).hexdigest()==REVIEWED_PINS[f"{pkg}@{ver}"]
    return {"package":pkg,"version":ver,"claimed_commit":sha,"archive_sha256":hashlib.sha256(archive.read_bytes()).hexdigest(),
            "byte_matching_files":len(matched),"rust_files_matching":source_count,"generated_or_normalized_files":generated,
            "source_match":True,"scope":"All regular archive entries except listed Cargo-generated files; not cryptographic publisher identity or complete Git tree equality."}

def main():
    with tempfile.TemporaryDirectory(prefix="composer-source-provenance-") as temp:
        root=Path(temp)
        rows=[]
        for item in INVENTORY + [c for c in BASE_INVENTORY if c['package']=='hex-literal']:
            checkout=root/item["package"]
            clone_exact(item["upstream_repository"]+".git",item["upstream_commit"],checkout)
            row=compare_source(checkout,item)
            print("SOURCE_EVIDENCE "+json.dumps(row),flush=True)
            rows.append(row)
        print("EVIDENCE_JSON "+json.dumps({"sources":rows}),flush=True)

if __name__=="__main__":
    main()
