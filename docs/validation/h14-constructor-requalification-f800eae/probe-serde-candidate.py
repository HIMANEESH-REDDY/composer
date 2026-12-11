from pathlib import Path
import json,subprocess,tempfile,os,tomllib,hashlib
root=Path.cwd()
audit=json.loads((root/"workspace-pin-audit.json").read_bytes())
pins=json.loads((root/"tests/fixtures/thiserror-workspace-registry-pins.json").read_bytes())
candidates={}
for row in audit["rows"]:
    if row["status"]=="yanked":
        name=row["package"].split("@")[0]
        candidate=next(x for x in row["non_yanked_candidates"] if x["version"]=="1.0.230")
        candidates[name]=candidate
assert set(candidates)=={"serde","serde_core","serde_derive"}
# This is an unapproved metadata candidate, not the workspace's real lockfile.
# Constrain the Serde family plus existing reviewed macro dependencies.
names=["proc-macro2","quote","syn","unicode-ident"]
macro_pins={k.split("@")[0]:k.split("@")[1] for k in pins if k.split("@")[0] in names}
assert len(macro_pins)==4
deps=['serde = { version = "=1.0.230", features = ["derive"] }','serde_core = "=1.0.230"','serde_derive = "=1.0.230"']+[f'{name} = "={v}"' for name,v in sorted(macro_pins.items())]
manifest='[package]\nname="composer-serde-family-lock-probe"\nversion="0.0.0"\nedition="2021"\n[dependencies]\n'+"\n".join(deps)+"\n"
with tempfile.TemporaryDirectory(prefix="composer-candidate-lock-") as tmp:
    d=Path(tmp);(d/"src").mkdir();(d/"src/lib.rs").write_text("",encoding="utf-8")
    (d/"Cargo.toml").write_text(manifest,encoding="utf-8")
    env={k:v for k,v in os.environ.items() if not k.upper().startswith("CARGO_")}
    env.update(CARGO_HOME=str(d/"isolated-cargo"),CARGO_REGISTRIES_CRATES_IO_PROTOCOL="sparse",CARGO_HTTP_TIMEOUT="15",CARGO_NET_RETRY="0")
    proc=subprocess.run(["rustup","run","stable-x86_64-pc-windows-msvc","cargo","generate-lockfile","--manifest-path",str(d/"Cargo.toml")],cwd=d,env=env,capture_output=True,text=True,encoding="utf-8",errors="replace",timeout=60)
    lock=d/"Cargo.lock"
    rows=[]
    if lock.is_file() and proc.returncode==0:
        for p in tomllib.loads(lock.read_text(encoding="utf-8"))["package"]:
            if "source" not in p:continue
            name,ver,digest=p["name"],p["version"],p["checksum"]
            expected=candidates[name]["checksum"] if name in candidates and ver=="1.0.230" else pins.get(f"{name}@{ver}")
            rows.append({"name":name,"version":ver,"checksum":digest,"matches_known_pin_or_candidate":expected==digest,"requires_new_review":name in candidates or expected is None})
    proof={"scope":"isolated first-party Serde family resolver-only probe, not full thiserror workspace acceptance","manifest":manifest,"candidate_releases":candidates,"exit":proc.returncode,"stderr":proc.stderr.replace(str(d),"<temp>")[-2500:],"lock_created":lock.is_file(),"resolved_registry_packages":rows,"all_resolved_checksums_match_candidate_or_pin":bool(rows) and all(x["matches_known_pin_or_candidate"] for x in rows),"upstream_compiled_or_executed":False,"reviewed_fixture_changed":False,"replacement_approved":False}
    out=root/"serde-candidate-lock-only.json";assert not out.exists()
    out.write_bytes((json.dumps(proof,indent=2)+"\n").encode())
    print(json.dumps({k:v for k,v in proof.items() if k!="candidate_releases"},indent=2),flush=True)
