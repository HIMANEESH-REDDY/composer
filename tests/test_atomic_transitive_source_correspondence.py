"""Bounded read-only comparison of two transitive registry releases with pinned Git bytes.
Registry index pins are independent of the cached bytes. No downloaded code runs.
Raw GitHub file retrieval is pinned to a known commit, not a publisher signature.
"""
from __future__ import annotations
import hashlib,json,tarfile,urllib.request,urllib.parse
from pathlib import PurePosixPath
from test_contract_batch_public import CACHE,PINS

SOURCES={
 "either@1.19.0":("rayon-rs/either","1e4326df5972eb4a0ced66cb3b67fa0c5aca8493",""),
 "rustc-std-workspace-core@1.0.1":("rust-lang/rust","82c24eccadc216cac4365ce83ac6a36ef72ff1a3","src/rustc-std-workspace/rustc-std-workspace-core"),
}
def main():
    rows=[]
    for key,(repo,commit,subdir) in SOURCES.items():
        name,version=key.split("@")
        archives=list((CACHE/"cache").glob(f"index.crates.io-*/{name}-{version}.crate"))
        assert len(archives)==1
        archive=archives[0]
        assert archive.stat().st_size<16*1024*1024
        assert hashlib.sha256(archive.read_bytes()).hexdigest()==PINS[key]
        matched=[]; generated=[]; failed=[]; seen=set();total=0
        with tarfile.open(archive,"r:gz") as tar:
            for entry in tar:
                if entry.isdir():continue
                assert entry.isfile() and 0<=entry.size<=4*1024*1024
                parts=PurePosixPath(entry.name).parts
                assert len(parts)>=2 and parts[0]==f"{name}-{version}" and ".." not in parts
                path="/".join(parts[1:])
                assert path not in seen;seen.add(path);total+=entry.size
                assert len(seen)<=256 and total<=32*1024*1024
                contents=tar.extractfile(entry).read()
                if path==".cargo_vcs_info.json":
                    meta=json.loads(contents);assert meta["git"]["sha1"]==commit and meta.get("path_in_vcs","")==subdir
                    generated.append(path);continue
                if path in {"Cargo.toml","Cargo.lock"}:
                    generated.append(path);continue
                git_path="Cargo.toml" if path=="Cargo.toml.orig" else path
                full=f"{subdir}/{git_path}" if subdir else git_path
                url=f"https://raw.githubusercontent.com/{repo}/{commit}/{urllib.parse.quote(full,safe='/')}"
                try:
                    with urllib.request.urlopen(urllib.request.Request(url,headers={"User-Agent":"Composer validation"}),timeout=15) as response:
                        blob=response.read(4*1024*1024+1)
                    if blob==contents:matched.append(path)
                    else:failed.append({"file":path,"reason":"different bytes"})
                except Exception as exc:failed.append({"file":path,"reason":str(exc)})
        row={"package":key,"commit":commit,"archive_sha256":PINS[key],"matching_files":matched,"generated_exclusions":generated,"unmatched":failed,"source_match":bool(matched) and not failed and "Cargo.toml.orig" in matched}
        rows.append(row);print("SOURCE_EVIDENCE "+json.dumps(row),flush=True)
    print("EVIDENCE_JSON "+json.dumps({"sources":rows}),flush=True)
    assert all(r["source_match"] for r in rows),"Incomplete transitive source correspondence"
if __name__=="__main__":
    main()
