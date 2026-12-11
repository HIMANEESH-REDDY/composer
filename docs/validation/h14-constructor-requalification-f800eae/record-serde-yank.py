from pathlib import Path
import json,hashlib,subprocess,os,tempfile,time
root=Path.cwd()
cache=Path(os.environ.get("CARGO_HOME",str(Path.home()/".cargo")))/"registry"
pins=json.loads((root/"tests/fixtures/thiserror-workspace-registry-pins.json").read_bytes())
results=[]
for name in ("serde","serde_core","serde_derive"):
    version="1.0.229"; key=f"{name}@{version}"
    rel=f"{name[:2]}/{name[2:4]}/{name}"
    p=subprocess.run(["curl.exe","--disable","--silent","--show-error","--proto","=https","--connect-timeout","4","--max-time","12","--max-filesize","2097152","--","https://index.crates.io/"+rel],capture_output=True,timeout=15,check=True)
    rows=[json.loads(line) for line in p.stdout.splitlines() if line.strip()]
    r=next(x for x in rows if x["vers"]==version)
    assert r["cksum"]==pins[key] and r["yanked"] is True
    archives=list((cache/"cache").glob(f"*/{name}-{version}.crate"))
    indexes=list((cache/"index").glob(f"*/.cache/{rel}"))
    locals=[]
    for i in indexes:
        for item in i.read_bytes().split(b"\x00"):
            if item.startswith(b"{"):
                try: j=json.loads(item)
                except ValueError: continue
                if j.get("vers")==version:
                    locals.append({"version":version,"yanked":j["yanked"],"checksum_matches_review":j["cksum"]==pins[key]})
    results.append({"name":name,"version":version,"checksum":r["cksum"],"yanked":r["yanked"],"index_response_sha256":hashlib.sha256(p.stdout).hexdigest(),"archive_matches":len(archives)>0 and all(hashlib.sha256(a.read_bytes()).hexdigest()==pins[key] for a in archives),"local_index_rows":locals,"latest_non_yanked":[{"version":j["vers"],"checksum":j["cksum"]} for j in rows if not j["yanked"] and "-" not in j["vers"]][-3:],"serde_dependencies":[d for d in r["deps"] if d["name"].startswith("serde") and d["kind"]=="normal"]})
# Native resolver-only reproduction on a first-party minimal manifest.
# No external source checkout, build, lifecycle scripts or code execution.
with tempfile.TemporaryDirectory(prefix="composer-lock-only-") as tmp:
    d=Path(tmp);(d/"src").mkdir();(d/"src/lib.rs").write_text("",encoding="utf-8")
    (d/"Cargo.toml").write_text('[package]\nname="composer-lock-only-probe"\nversion="0.0.0"\nedition="2021"\n[dependencies]\nserde_core="=1.0.229"\n',encoding="utf-8")
    # Existing local cache is sufficient for a no-network metadata-only probe.
    r=subprocess.run(["cargo","generate-lockfile","--offline","--manifest-path",str(d/"Cargo.toml")],cwd=d,capture_output=True,text=True,encoding="utf-8",errors="replace",timeout=30)
    evidence={"command":"cargo generate-lockfile --offline (first-party minimal manifest, serde_core =1.0.229)","exit":r.returncode,"stderr":r.stderr.replace(str(d),"<temp>")[-2000:],"lock_created":(d/"Cargo.lock").exists(),"upstream_executed":False}
out=root/"serde-yank-evidence.json"
assert not out.exists()
out.write_bytes((json.dumps({"public_registry_rows":results,"resolver_only":evidence},indent=2)+"\n").encode())
print(json.dumps({"public_registry_rows":results,"resolver_only":evidence},indent=2),flush=True)
