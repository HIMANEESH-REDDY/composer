from pathlib import Path
import hashlib,json,subprocess,tempfile,os,tomllib,shutil
root=Path.cwd();inputs=root/"serde-review-inputs"
before=json.loads((inputs/"workspace-resolver.json").read_bytes())
lock=inputs/"candidate-workspace.Cargo.lock"
assert hashlib.sha256(lock.read_bytes()).hexdigest()==before["lock_sha256"]
expected=before["candidate_inventory"]
# Keep the same target manifests and dependency additions as the first probe.
with tempfile.TemporaryDirectory(prefix="composer-workspace-pin-") as tmp:
    d=Path(tmp);target=d/"target";shutil.copytree(inputs/"target-manifests",target)
    manifest=target/"Cargo.toml"
    s=manifest.read_text(encoding="utf-8")
    assert s.count("[dependencies]")==1
    manifest.write_text(s.replace("[dependencies]","[dependencies]\nstrsim = \"=0.11.1\"\nhex-literal = \"=1.1.0\"",1),encoding="utf-8")
    for f in ("src/lib.rs","impl/src/lib.rs","tests/no-std/test.rs"):
        p=target/f;p.parent.mkdir(parents=True,exist_ok=True);p.write_text("",encoding="utf-8")
    shutil.copyfile(lock,target/"Cargo.lock")
    env={k:v for k,v in os.environ.items() if not k.upper().startswith("CARGO_")}
    env.update(CARGO_HOME=str(d/"isolated-cargo"),CARGO_REGISTRIES_CRATES_IO_PROTOCOL="sparse",CARGO_HTTP_TIMEOUT="12",CARGO_NET_RETRY="0")
    records=[]
    # Only adjust the three observed drifted packages, using previously
    # recorded benchmark pins. No source download/build/execute.
    for key in ("trybuild@1.0.125","serde_json@1.0.154","memchr@2.8.3"):
        assert key in expected
        name,version=key.rsplit("@",1)
        proc=subprocess.run(["rustup","run","stable-x86_64-pc-windows-msvc","cargo","update","--manifest-path",str(manifest),"-p",name,"--precise",version],cwd=target,env=env,capture_output=True,text=True,encoding="utf-8",errors="replace",timeout=60)
        records.append({"pin":key,"exit":proc.returncode,"stderr":proc.stderr.replace(str(d),"<temp>")[-2500:]})
        print(key,"exit",proc.returncode,proc.stderr[-1200:],flush=True)
        if proc.returncode:break
    final=target/"Cargo.lock"
    rows=tomllib.loads(final.read_text(encoding="utf-8"))["package"]
    resolved={p["name"]+"@"+p["version"]:p["checksum"] for p in rows if p.get("source")=="registry+https://github.com/rust-lang/crates.io-index"}
    assert len(resolved)==len([p for p in rows if "source" in p])
    proof={"scope":"candidate lockfile-only test, not actual Composer resolution or execution","updates":records,"exact_candidate_inventory_match":resolved==expected,"registry_package_count":len(resolved),"local_packages":sorted(p["name"] for p in rows if "source" not in p),"missing":sorted(expected.keys()-resolved.keys()),"extra":sorted(resolved.keys()-expected.keys()),"mismatches":[k for k in expected.keys()&resolved.keys() if expected[k]!=resolved[k]],"new_lock_sha256":hashlib.sha256(final.read_bytes()).hexdigest(),"new_pins_approved":False,"fixture_changed":False,"source_executed":False}
    (inputs/"precise-candidate.Cargo.lock").write_bytes(final.read_bytes())
(inputs/"precise-candidate-result.json").write_bytes((json.dumps(proof,indent=2)+"\n").encode())
print("RESULT",json.dumps(proof),flush=True)
