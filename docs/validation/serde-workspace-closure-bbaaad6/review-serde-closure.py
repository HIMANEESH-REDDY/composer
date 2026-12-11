from pathlib import Path
import hashlib,json,subprocess,tarfile,io,tomllib,os
root=Path.cwd()
oldpins=json.loads((root/"tests/fixtures/thiserror-workspace-registry-pins.json").read_bytes())
candidate=json.loads((root/"docs/validation/h14-constructor-requalification-f800eae/serde-candidate-lock-only.json").read_bytes())["candidate_releases"]
out=root/"serde-review-inputs"
out.mkdir(exist_ok=False)
def get(url,limit):
    p=subprocess.run(["curl.exe","--disable","--silent","--show-error","--fail","--proto","=https","--connect-timeout","5","--max-time","20","--max-filesize",str(limit),"--",url],capture_output=True,timeout=24,check=True)
    assert len(p.stdout)<=limit
    return p.stdout
def sha(b):return hashlib.sha256(b).hexdigest()
def unpack(blob,name,version):
    prefix=f"{name}-{version}/"
    entries={}
    with tarfile.open(fileobj=io.BytesIO(blob),mode="r:gz") as t:
        total=0
        for m in t:
            assert m.name.startswith(prefix) or m.name==prefix[:-1]
            if m.isdir():continue
            assert m.isfile() and 0<=m.size<=2_000_000
            rel=m.name[len(prefix):];assert rel and not rel.startswith("/") and ".." not in rel.split("/") and "\\" not in rel and rel not in entries
            total+=m.size;assert total<=16_000_000 and len(entries)<2000
            entries[rel]=t.extractfile(m).read()
    manifest=tomllib.loads(entries["Cargo.toml"].decode())
    assert manifest["package"]["name"]==name and manifest["package"]["version"]==version
    return entries,manifest
results=[]
for name in ("serde","serde_core","serde_derive"):
    v="1.0.230";prev="1.0.229"
    oldpath=list((Path.home()/".cargo/registry/cache").glob(f"*/{name}-{prev}.crate"))
    old=oldpath[0].read_bytes() if oldpath else get(f"https://static.crates.io/crates/{name}/{name}-{prev}.crate",4_000_000)
    assert sha(old)==oldpins[name+"@"+prev]
    new=get(f"https://static.crates.io/crates/{name}/{name}-{v}.crate",4_000_000)
    assert sha(new)==candidate[name]["checksum"]
    (out/f"{name}-{v}.crate").write_bytes(new)
    a,am=unpack(old,name,prev);b,bm=unpack(new,name,v)
    changes=[{"path":p,"before_sha256":sha(a[p]) if p in a else None,"after_sha256":sha(b[p]) if p in b else None} for p in sorted(a.keys()|b.keys()) if a.get(p)!=b.get(p)]
    scripts=[p for p in b if p=="build.rs" or p==bm["package"].get("build")]
    r={"name":name,"old_version":prev,"new_version":v,"old_archive_sha256":sha(old),"new_archive_sha256":sha(new),"old_files":len(a),"new_files":len(b),"changes":changes,"license":bm["package"].get("license"),"license_files":[{"path":p,"sha256":sha(b[p]),"unchanged":a.get(p)==b[p]} for p in b if p.upper().startswith(("LICENSE","COPYING","NOTICE"))],"repository":bm["package"].get("repository"),"vcs_info":json.loads(b.get(".cargo_vcs_info.json",b"{}")),"build_scripts":scripts,"build_script_changes":[p for p in scripts if a.get(p)!=b[p]],"proc_macro":bm.get("lib",{}).get("proc-macro",False),"dependencies":bm.get("dependencies",{}),"build_dependencies":bm.get("build-dependencies",{}),"rust_version":bm["package"].get("rust-version"),"source_changes":[x for x in changes if x["path"].endswith(".rs")]}
    results.append(r)
    print(name,"files",len(b),"changed",len(changes),"Rust changed",[x["path"] for x in r["source_changes"]],"license",r["license"],"build",scripts,flush=True)
# Read exact target manifests only, no checkout hooks or build scripts run.
commit="aa7e8161d55acd7792f4e3d1d9b1b3052134dfaf"
manifests={}
for rel in ("Cargo.toml","impl/Cargo.toml","tests/no-std/Cargo.toml"):
    raw=get(f"https://raw.githubusercontent.com/dtolnay/thiserror/{commit}/{rel}",128_000)
    parsed=tomllib.loads(raw.decode())
    manifests[rel]={"sha256":sha(raw),"manifest":parsed}
    p=out/"target-manifests"/rel;p.parent.mkdir(parents=True,exist_ok=True);p.write_bytes(raw)
    print("MANIFEST",rel,json.dumps(parsed),flush=True)
proof={"scope":"read-only archive integrity and static file comparison; no upstream code execution, no approval or release certification","base_commit":"bbaaad6ac80ef79ef3ae88e2d66d9e34326e3bbe","candidate_family":results,"target":{"repository":"https://github.com/dtolnay/thiserror.git","commit":commit,"manifests":manifests},"fixture_changed":False,"execution_authorized":False}
(out/"review.json").write_bytes((json.dumps(proof,indent=2)+"\n").encode())
print("REVIEW_INPUTS_READY",flush=True)
