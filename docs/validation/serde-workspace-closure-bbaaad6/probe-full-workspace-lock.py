from pathlib import Path
import hashlib,json,subprocess,sys,tempfile,os,tomllib,shutil
root=Path.cwd();inputs=root/"serde-review-inputs"
review=json.loads((inputs/"review.json").read_bytes())
pins=json.loads((root/"tests/fixtures/thiserror-workspace-registry-pins.json").read_bytes())
expected=pins.copy()
for row in review["candidate_family"]:
    del expected[row["name"]+"@1.0.229"]
    expected[row["name"]+"@1.0.230"]=row["new_archive_sha256"]
sha=lambda b:hashlib.sha256(b).hexdigest()
with tempfile.TemporaryDirectory(prefix="composer-workspace-resolver-") as tmp:
    d=Path(tmp);target=d/"target";shutil.copytree(inputs/"target-manifests",target)
    for rel,record in review["target"]["manifests"].items():
        assert sha((target/rel).read_bytes())==record["sha256"]
    # Match the real acceptance fixture's dependency additions. Placeholder
    # libraries allow metadata resolution without downloading or compiling source.
    rootmanifest=target/"Cargo.toml"
    original=rootmanifest.read_text(encoding="utf-8")
    assert original.count("[dependencies]")==1
    rootmanifest.write_text(original.replace("[dependencies]","[dependencies]\nstrsim = \"=0.11.1\"\nhex-literal = \"=1.1.0\"",1),encoding="utf-8")
    for f in ("src/lib.rs","impl/src/lib.rs","tests/no-std/test.rs"):
        path=target/f;path.parent.mkdir(parents=True,exist_ok=True);path.write_text("",encoding="utf-8")
    env={k:v for k,v in os.environ.items() if not k.upper().startswith("CARGO_")}
    env.update(CARGO_HOME=str(d/"isolated-cargo"),CARGO_REGISTRIES_CRATES_IO_PROTOCOL="sparse",CARGO_HTTP_TIMEOUT="12",CARGO_NET_RETRY="0")
    args=["rustup","run","stable-x86_64-pc-windows-msvc","cargo","generate-lockfile","--manifest-path",str(rootmanifest)]
    try:
        proc=subprocess.run(args,cwd=target,env=env,capture_output=True,text=True,encoding="utf-8",errors="replace",timeout=65)
        lock=target/"Cargo.lock"
        resolved={};locals=[]
        if lock.exists() and proc.returncode==0:
            for package in tomllib.loads(lock.read_text(encoding="utf-8"))["package"]:
                if "source" in package:
                    assert package["source"]=="registry+https://github.com/rust-lang/crates.io-index"
                    resolved[package["name"]+"@"+package["version"]]=package["checksum"]
                else:locals.append(package["name"])
        result={"exit":proc.returncode,"stderr":proc.stderr.replace(str(d),"<temp>")[-3500:],"lock_created":lock.exists(),"local_packages":sorted(locals),"resolved_registry_packages":resolved,"candidate_inventory_exact_match":resolved==expected,"missing_from_resolved":sorted(expected.keys()-resolved.keys()),"additional_resolved":sorted(resolved.keys()-expected.keys()),"checksum_mismatches":[k for k in expected.keys()&resolved.keys() if expected[k]!=resolved[k]],"lock_sha256":sha(lock.read_bytes()) if lock.exists() else None}
        if lock.exists():(inputs/"candidate-workspace.Cargo.lock").write_bytes(lock.read_bytes())
    except subprocess.TimeoutExpired:
        result={"status":"timeout","candidate_inventory_exact_match":False}
result.update({"scope":"lockfile-only probe using exact three pinned workspace manifests and two expected additions; placeholder source files; no source compilation, execution or behavioral acceptance","candidate_inventory":expected,"new_pins_approved":False,"fixture_changed":False})
(inputs/"workspace-resolver.json").write_bytes((json.dumps(result,indent=2)+"\n").encode())
print(json.dumps({k:v for k,v in result.items() if k not in ("candidate_inventory","resolved_registry_packages")},indent=2),flush=True)
