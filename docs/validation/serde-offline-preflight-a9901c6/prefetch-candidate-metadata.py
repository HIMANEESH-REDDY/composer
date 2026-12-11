from pathlib import Path
import hashlib,json,subprocess,os,tomllib,shutil
root=Path.cwd();prev=Path.home()/"composer-release-followup-bbaaad6/serde-review-inputs"
out=root/"candidate-registry-preflight"
out.mkdir(exist_ok=False)
workspace=out/"manifest-only-workspace"
shutil.copytree(prev/"target-manifests",workspace)
m=workspace/"Cargo.toml"
s=m.read_text(encoding="utf-8")
assert s.count("[dependencies]")==1
m.write_text(s.replace("[dependencies]","[dependencies]\nstrsim = \"=0.11.1\"\nhex-literal = \"=1.1.0\"",1),encoding="utf-8")
for rel in ("src/lib.rs","impl/src/lib.rs","tests/no-std/test.rs"):
    p=workspace/rel;p.parent.mkdir(parents=True,exist_ok=True);p.write_text("",encoding="utf-8")
lock=workspace/"Cargo.lock";shutil.copyfile(prev/"precise-candidate.Cargo.lock",lock)
sha=lambda p:hashlib.sha256(p.read_bytes()).hexdigest()
assert sha(lock)=="66365ab892aa0fd1d7ff92053d8ab7660b7cab9d7928860a4f7b107c6dcefb87"
pins=json.loads((prev/"workspace-resolver.json").read_bytes())["candidate_inventory"]
assert len(pins)==34
assert pins=={x["name"]+"@"+x["version"]:x["checksum"] for x in tomllib.loads(lock.read_text())["package"] if "source" in x}
env={k:v for k,v in os.environ.items() if not k.upper().startswith("CARGO_")}
env.update(CARGO_HOME=str(out/"cargo-home"),CARGO_REGISTRIES_CRATES_IO_PROTOCOL="sparse",CARGO_HTTP_TIMEOUT="15",CARGO_NET_RETRY="0")
cargo=["rustup","run","stable-x86_64-pc-windows-msvc","cargo"]
def run(args):
    p=subprocess.run(cargo+args,cwd=workspace,env=env,capture_output=True,timeout=100)
    print(args[0],"EXIT",p.returncode,p.stderr.decode("utf-8",errors="replace")[-1200:],flush=True)
    return p
fetch=run(["fetch","--locked"])
assert fetch.returncode==0 and sha(lock)=="66365ab892aa0fd1d7ff92053d8ab7660b7cab9d7928860a4f7b107c6dcefb87"
registry=out/"cargo-home/registry"
archives=[]
for key,digest in sorted(pins.items()):
    n,v=key.rsplit("@",1)
    candidates=list((registry/"cache").glob(f"*/{n}-{v}.crate"))
    assert len(candidates)==1 and sha(candidates[0])==digest,key
    archives.append({"package":key,"sha256":digest,"bytes":candidates[0].stat().st_size})
assert len(list((registry/"cache").glob("*/*.crate")))==34
meta=run(["metadata","--locked","--offline","--all-features","--format-version","1"])
assert meta.returncode==0 and sha(lock)=="66365ab892aa0fd1d7ff92053d8ab7660b7cab9d7928860a4f7b107c6dcefb87"
j=json.loads(meta.stdout)
resolved=sorted(x["name"]+"@"+x["version"] for x in j["packages"] if x["source"] is not None)
assert resolved==sorted(pins)
locals=sorted(x["name"] for x in j["packages"] if x["source"] is None)
assert locals==["thiserror","thiserror-impl","thiserror_no_std_test"]
report={"scope":"fresh isolated cache, exact candidate lock, placeholder workspace; fetch and offline metadata only, no code compiled or executed","lock_sha256":sha(lock),"fetch_exit":fetch.returncode,"offline_metadata_exit":meta.returncode,"registry_archive_count":len(archives),"archives":archives,"total_archive_bytes":sum(x["bytes"] for x in archives),"local_members":locals,"metadata_exact_match":True,"lock_unchanged":True,"candidate_only":True,"execution_authorized":False}
(out/"result.json").write_bytes((json.dumps(report,indent=2)+"\n").encode())
print("QUALIFIED_METADATA",len(archives),report["total_archive_bytes"],flush=True)
