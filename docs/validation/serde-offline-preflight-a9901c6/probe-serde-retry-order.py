from pathlib import Path
import hashlib,json,subprocess,tempfile,os,tomllib,shutil
root=Path.cwd();inputs=Path.home()/"composer-release-followup-bbaaad6/serde-review-inputs"
before=json.loads((inputs/"workspace-resolver.json").read_bytes())
expected=before["candidate_inventory"]
lock=inputs/"candidate-workspace.Cargo.lock"
assert hashlib.sha256(lock.read_bytes()).hexdigest()==before["lock_sha256"]
with tempfile.TemporaryDirectory(prefix="composer-retry-order-") as tmp:
    d=Path(tmp);target=d/"target";shutil.copytree(inputs/"target-manifests",target)
    manifest=target/"Cargo.toml";s=manifest.read_text(encoding="utf-8")
    manifest.write_text(s.replace("[dependencies]","[dependencies]\nstrsim = \"=0.11.1\"\nhex-literal = \"=1.1.0\"",1),encoding="utf-8")
    for f in ("src/lib.rs","impl/src/lib.rs","tests/no-std/test.rs"):
        p=target/f;p.parent.mkdir(parents=True,exist_ok=True);p.write_text("",encoding="utf-8")
    dest=target/"Cargo.lock";shutil.copyfile(lock,dest)
    env={k:v for k,v in os.environ.items() if not k.upper().startswith("CARGO_")}
    env.update(CARGO_HOME=str(d/"isolated-cargo"),CARGO_REGISTRIES_CRATES_IO_PROTOCOL="sparse",CARGO_HTTP_TIMEOUT="12",CARGO_NET_RETRY="0")
    # Reproduce current reviewed_resolution_retry's first-mismatch order and
    # budget using only Cargo metadata operations, not the production Rust path.
    records=[];attempted=set()
    def current():
        return {p["name"]+"@"+p["version"]:p["checksum"] for p in tomllib.loads(dest.read_text(encoding="utf-8"))["package"] if p.get("source")=="registry+https://github.com/rust-lang/crates.io-index"}
    while True:
        rows=current()
        mismatch=next((key for key in rows if key not in expected),None)
        if mismatch is None:break
        name=mismatch.rsplit("@",1)[0]
        alternatives=[k.rsplit("@",1)[1] for k in expected if k.startswith(name+"@")]
        if len(alternatives)!=1 or len(attempted)>=4 or (mismatch,alternatives[0]) in attempted:
            records.append({"pin":mismatch,"status":"would_reject"});break
        ver=alternatives[0];attempted.add((mismatch,ver))
        p=subprocess.run(["rustup","run","stable-x86_64-pc-windows-msvc","cargo","update","--manifest-path",str(manifest),"-p",mismatch,"--precise",ver],cwd=target,env=env,capture_output=True,text=True,encoding="utf-8",errors="replace",timeout=55)
        rec={"original":mismatch,"candidate":name+"@"+ver,"exit":p.returncode,"stderr":p.stderr.replace(str(d),"<temp>")[-1800:]}
        records.append(rec);print(json.dumps(rec),flush=True)
        if p.returncode:break
    rows=current()
    result={"scope":"metadata-only replay of current first-mismatch unique-reviewed-replacement ordering and four-retry budget, using hypothetical candidate inventory; not actual production verifier execution","attempts":records,"exact_candidate_match":rows==expected,"missing":sorted(expected.keys()-rows.keys()),"extra":sorted(rows.keys()-expected.keys()),"changed_hashes":[k for k in expected.keys()&rows.keys() if expected[k]!=rows[k]],"source_executed":False,"inventory_changed":False,"authorization_received":False}
out=root/"serde-retry-order.json";assert not out.exists()
out.write_bytes((json.dumps(result,indent=2)+"\n").encode())
print("RESULT",json.dumps(result),flush=True)
