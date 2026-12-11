"""Run all frozen cases, preserving failures and separating discovery/assembly/runtime."""
import hashlib
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import tarfile
import tomllib
import urllib.request

from engine_heldout_cases import CASES, INVENTORY
from test_engine_assembly import run, snapshot
from test_engine_discovery import MODEL, DIGEST
from compile_reviewed_transport import compile_transport, encode_record
from run_reviewed_rust_batch import run_reviewed_rust

def emit(kind, row):
    print(kind+" "+json.dumps(row,sort_keys=True),flush=True)

def discovery():
    opener=urllib.request.build_opener(urllib.request.ProxyHandler({}))
    with opener.open("http://127.0.0.1:11434/api/tags",timeout=10) as response:
        models=json.load(response)["models"]
    assert any(m["name"]==MODEL and m["digest"]==DIGEST for m in models)
    cache=Path(os.environ.get("CARGO_HOME",str(Path.home()/".cargo")))/"registry"
    cache.mkdir(parents=True,exist_ok=True)
    for case in CASES:
        row={"id":case["id"],"passed":False}
        try:
            with tempfile.TemporaryDirectory() as tmp:
                req=Path(tmp)/"requirements.txt"
                req.write_text(case["requirement"],encoding="utf-8")
                proc=run("composer-discover-requirements",MODEL,req,cache,"KUNDURUHIMANEESHREDDY",timeout=600,check=False)
                # CLI emits a partial report even when candidate discovery
                # fails. Preserve it instead of losing diagnostic evidence.
                if proc.stdout.strip():
                    row["report"]=json.loads(proc.stdout)
                if proc.returncode:
                    raise RuntimeError(proc.stderr[-3000:])
                report=row["report"]
                assert report["requirement_sha256"]==hashlib.sha256(case["requirement"].encode()).hexdigest()
                assert report["discovery_complete"] is True and report["execution_authorized"] is False
                assert {c["interface"]["name"]:c["signature"] for c in report["components"]}==case["signatures"]
                row["passed"]=True
        except Exception as e:
            row["error"]=str(e)[:3000]
        emit("HELDOUT_DISCOVERY",row)

def prefetch(cache,root):
    target=root/"prefetch"
    (target/"src").mkdir(parents=True)
    (target/"src/lib.rs").write_text("",encoding="utf-8")
    deps="".join(f'{p}="={v}"\n' for p,v in (k.split("@") for k in INVENTORY["archive_sha256"]))
    (target/"Cargo.toml").write_text('[package]\nname="review_prefetch"\nversion="0.1.0"\nedition="2024"\n[dependencies]\n'+deps,encoding="utf-8")
    run("cargo","fetch","--manifest-path",target/"Cargo.toml","--target","x86_64-unknown-linux-gnu",timeout=180)
    for key,digest in INVENTORY["archive_sha256"].items():
        p,v=key.split("@")
        matches=[a for a in (cache/"cache").glob(f"*/{p}-{v}.crate")
                 if a.is_file() and not a.is_symlink() and hashlib.sha256(a.read_bytes()).hexdigest()==digest]
        assert matches,f"reviewed archive absent: {key}"
        with tarfile.open(matches[0],"r:gz") as archive:
            manifest=tomllib.loads(archive.extractfile(f"{p}-{v}/Cargo.toml").read().decode())
            allowed={
                "adler2@2.0.1":{"0BSD OR MIT OR Apache-2.0"},
                "unicode-id-start@1.5.0":{"(MIT OR Apache-2.0) AND Unicode-3.0"},
            }
            ordinary={"MIT","MIT OR Apache-2.0","MIT/Apache-2.0","Apache-2.0 OR MIT","Apache-2.0","0BSD"}
            assert manifest["package"]["license"] in allowed.get(key,ordinary), key
            # The reviewed Adler archive has an inactive optional std-workspace
            # edge. Freeze its actual identity too, not an unbounded exception.
            expected_deps={"core":{"version":"1.0.0","optional":True,"package":"rustc-std-workspace-core"}} if key=="adler2@2.0.1" else {}
            assert manifest.get("dependencies",{})==expected_deps and not manifest.get("build-dependencies"),key
            assert not manifest["package"].get("build",False) and f"{p}-{v}/build.rs" not in archive.getnames(),key

def assembly(log):
    rows=[json.loads(line.removeprefix("HELDOUT_DISCOVERY ")) for line in log.read_text(encoding="utf-8").splitlines() if line.startswith("HELDOUT_DISCOVERY ")]
    assert len(rows)==len(CASES) and {r["id"] for r in rows}=={c["id"] for c in CASES}
    reports={r["id"]:r for r in rows}
    cache=Path(os.environ["CARGO_HOME"])/"registry"
    image=run("docker","image","inspect","--format","{{.Id}}","composer-engine:acceptance").stdout.strip()
    results=[]
    prefetch_error=None
    try:
        with tempfile.TemporaryDirectory(prefix="heldout-prefetch-") as tmp:
            prefetch(cache,Path(tmp))
    except Exception as e:
        prefetch_error=str(e)[:3000]
    for case in CASES:
        row={"id":case["id"],"discovery":reports[case["id"]]["passed"],"assembly":False,"runtime":False,"records_passed":0}
        try:
            assert row["discovery"],reports[case["id"]].get("error","discovery failed")
            if prefetch_error is not None:
                raise RuntimeError("reviewed prefetch: "+prefetch_error)
            with tempfile.TemporaryDirectory(prefix="heldout-case-") as tmp:
                root=Path(tmp)
                target=root/"target"
                (target/"src").mkdir(parents=True)
                (target/"tests").mkdir()
                (target/"Cargo.toml").write_text('[package]\nname="heldout_app"\nversion="0.1.0"\nedition="2024"\n',encoding="utf-8")
                (target/"src/lib.rs").write_text("// Independent integration target.\n",encoding="utf-8")
                contracts={}
                for name,assertions in case["assertions"].items():
                    path=f"tests/{name}.rs"
                    contracts[name]=path
                    (target/path).write_text(f"use heldout_app::{name};\n#[test] fn independent_{name}() {{\n"+"\n".join(assertions)+"\n}\n",encoding="utf-8")
                before=snapshot(target)
                inv,report,req=(root/x for x in ("review.json","report.json","request.json"))
                inv.write_text(json.dumps(INVENTORY),encoding="utf-8")
                report.write_text(json.dumps(reports[case["id"]]["report"]),encoding="utf-8")
                out=root/"assembled"
                config=dict(requirement=case["requirement"],discovery_report=str(report),contracts=contracts,target=str(target),output=str(out),inventory=str(inv),registry_cache=str(cache),license_reviewed=True,excluded_owners=["KUNDURUHIMANEESHREDDY"])
                req.write_text(json.dumps(config),encoding="utf-8")
                proc=run("composer-assemble-discovery",req,timeout=900,check=False)
                if proc.returncode:
                    assert not out.exists()
                    raise RuntimeError(proc.stderr[-3000:])
                proof=json.loads(proc.stdout)["batch"]
                assert proof["completed"] and proof["integrations_verified"]==len(contracts)
                assert proof==json.loads((out/"composer-contract-batch-evidence.json").read_text(encoding="utf-8"))
                assert snapshot(target)==before
                assert all((target/p).read_bytes()==(out/p).read_bytes() for p in contracts.values())
                row["assembly"]=True
                row["sources"]=[{"package":s["verification"]["package"],"symbol":s["verification"]["public_symbol"]} for s in proof["steps"]]
                with (out/"src/main.rs").open("x",encoding="utf-8") as f:
                    f.write(compile_transport("heldout_app",proof,case["outputs"]))
                requests=[encode_record([v for step in proof["steps"] for v in record[step["alias"]]]) for record,_ in case["records"]]
                actual=run_reviewed_rust(out,cache,INVENTORY,requests,image)
                expected=[expected for _,expected in case["records"]]
                row["records_passed"]=sum(a==b for a,b in zip(actual,expected))
                assert actual==expected
                assert snapshot(target)==before
                row["runtime"]=True
        except Exception as e:
            row["error"]=str(e)[:3000]
        results.append(row)
        emit("HELDOUT_RESULT",row)
    summary={key:sum(bool(r[key]) for r in results) for key in ("discovery","assembly","runtime")}
    summary.update(total=len(CASES),records_passed=sum(r["records_passed"] for r in results),records_total=sum(len(c["records"]) for c in CASES))
    emit("HELDOUT_SUMMARY",summary)
    assert summary["runtime"]==len(CASES), "held-out application gate failed"

if __name__=="__main__":
    if sys.argv[1]=="discover": discovery()
    elif sys.argv[1]=="assemble": assembly(Path(sys.argv[2]))
    else: raise ValueError("unknown benchmark phase")
