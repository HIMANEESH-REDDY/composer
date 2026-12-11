from pathlib import Path
import json,subprocess,tempfile,os
root=Path.cwd()
old=root/"serde-yank-evidence.json"
assert old.exists()
results=json.loads(old.read_bytes())
records=[]
for mode in ("cached_offline","fresh_public_index"):
    with tempfile.TemporaryDirectory(prefix="composer-lock-only-") as tmp:
        d=Path(tmp);(d/"src").mkdir();(d/"src/lib.rs").write_text("",encoding="utf-8")
        (d/"Cargo.toml").write_text('[package]\nname="composer-lock-only-probe"\nversion="0.0.0"\nedition="2021"\n[dependencies]\nserde_core="=1.0.229"\n',encoding="utf-8")
        env=os.environ.copy()
        args=["rustup","run","stable-x86_64-pc-windows-msvc","cargo","generate-lockfile","--manifest-path",str(d/"Cargo.toml")]
        if mode=="cached_offline":
            args.append("--offline")
        else:
            # Fresh isolated Cargo home with no private configs, credentials, archives
            # or index. Lock generation contacts the public registry only.
            env={k:v for k,v in env.items() if not k.upper().startswith("CARGO_")}
            env.update(CARGO_HOME=str(d/"isolated-cargo"),CARGO_REGISTRIES_CRATES_IO_PROTOCOL="sparse",CARGO_HTTP_TIMEOUT="12",CARGO_NET_RETRY="0")
        p=subprocess.run(args,cwd=d,env=env,capture_output=True,text=True,encoding="utf-8",errors="replace",timeout=40)
        lock=d/"Cargo.lock"
        rec={"mode":mode,"exit":p.returncode,"stderr":p.stderr.replace(str(d),"<temp>")[-2500:],"lock_created":lock.exists(),"upstream_executed":False}
        records.append(rec)
        print(json.dumps(rec),flush=True)
results["resolver_comparison"]=records
out=root/"serde-yank-resolver-comparison.json"
assert not out.exists()
out.write_bytes((json.dumps(results,indent=2)+"\n").encode())
