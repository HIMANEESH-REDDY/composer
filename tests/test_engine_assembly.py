"""Replay live discovery into reviewed Rust assembly and execute in the engine.

The trusted host coordinator launches the existing offline child verifiers.
No Docker socket is mounted into the standalone engine or untrusted workload.
The review inventory is a permission set, not a component mapping.
"""
import hashlib
import json
import os
from pathlib import Path
import subprocess
import sys
import tarfile
import tempfile
import tomllib

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "scripts"))
from compile_reviewed_transport import compile_transport, encode_record
from run_reviewed_rust_batch import run_reviewed_rust
from test_engine_discovery import REQUIREMENT

PINS = {
    "strsim@0.11.1": "7da8b5736845d9f2fcb837ea5d9e2628564b3b043a70948a3f0b778838c5fb4f",
    "fuzzy-string-distance@1.0.0": "e34fa79f7483fc5200f747f725d66de991abab9d864f113f4eaa6e3b66bff2e7",
}
def candidate(package, version, symbol, repo, commit):
    return dict(package=package, version_requirement=version, public_symbol=symbol,
                upstream_repository=repo, upstream_commit=commit)

INVENTORY = {
    "schema_version": 2, "archive_sha256": PINS,
    "approved_sources": [
        candidate("strsim", "0.11.1", name, "https://github.com/rapidfuzz/strsim-rs",
                  "76c5a900e6e12cfc605eee5ab6e36300384c8682")
        for name in ("jaro_winkler", "jaro")
    ] + [
        candidate("fuzzy-string-distance", "1.0.0", "levenshtein_distance",
                  "https://github.com/Skeletonxf/fuzzy", "b7b5661732b5a70bd2e445d8824a726e160b29ad")
    ],
}

def run(*args, timeout=900, check=True):
    p = subprocess.run(list(map(str,args)), text=True, capture_output=True, timeout=timeout)
    if check and p.returncode:
        raise RuntimeError(f"{args[0]} exited {p.returncode}: {p.stderr[-8000:]} {p.stdout[-2000:]}")
    return p

def snapshot(root):
    return {str(p.relative_to(root)):hashlib.sha256(p.read_bytes()).hexdigest()
            for p in root.rglob("*") if p.is_file()}

def main():
    log, binary, engine = Path(sys.argv[1]), Path(sys.argv[2]).resolve(strict=True), sys.argv[3]
    rows = [line.removeprefix("DISCOVERY_REPORT ") for line in log.read_text(encoding="utf-8").splitlines()
            if line.startswith("DISCOVERY_REPORT ")]
    assert len(rows)==1, "expected exact current-run discovery report"
    report = json.loads(rows[0])
    assert report["requirement_sha256"] == hashlib.sha256(REQUIREMENT.encode()).hexdigest()
    assert report["discovery_complete"] is True and report["execution_authorized"] is False
    cache = Path(os.environ.get("CARGO_HOME", str(Path.home()/".cargo")))/"registry"
    with tempfile.TemporaryDirectory(prefix="composer-engine-assembly-") as tmp:
        root = Path(tmp)
        target = root/"target"
        (target/"src").mkdir(parents=True)
        (target/"tests").mkdir()
        manifest = '[package]\nname="title_match"\nversion="0.1.0"\nedition="2024"\n'
        (target/"Cargo.toml").write_text(manifest,encoding="utf-8")
        (target/"src/lib.rs").write_text("// Independent integration target.\n",encoding="utf-8")
        (target/"tests/jaro.rs").write_text('''use title_match::jaro_similarity;
#[test] fn independent_jaro() {
    assert_eq!(jaro_similarity("abc","abc"),1.0);
    assert_eq!(jaro_similarity("abc","xyz"),0.0);
    assert!((jaro_similarity("MARTHA","MARHTA")-17.0/18.0).abs()<1e-12);
}
''',encoding="utf-8")
        (target/"tests/edit.rs").write_text('''use title_match::edit_distance;
#[test] fn independent_edit_distance() {
    assert_eq!(edit_distance("kitten","sitting"),3);
    assert_eq!(edit_distance("a","A"),1);
    assert_eq!(edit_distance("","abc"),3);
    assert_eq!(edit_distance("café","cafe"),1);
}
''',encoding="utf-8")
        before = snapshot(target)
        # Download only existing pinned fixture packages; never compile on host.
        prefetch = root/"prefetch"
        (prefetch/"src").mkdir(parents=True)
        (prefetch/"src/lib.rs").write_text("",encoding="utf-8")
        (prefetch/"Cargo.toml").write_text(manifest+'\n[dependencies]\nstrsim="=0.11.1"\nfuzzy-string-distance="=1.0.0"\n',encoding="utf-8")
        run("cargo","fetch","--manifest-path",prefetch/"Cargo.toml","--target","x86_64-unknown-linux-gnu",timeout=180)
        # Confirm the frozen review digests and license metadata before admission.
        for key,digest in PINS.items():
            package,version = key.split("@")
            matches = [p for p in (cache/"cache").glob(f"*/{package}-{version}.crate")
                       if p.is_file() and not p.is_symlink() and hashlib.sha256(p.read_bytes()).hexdigest()==digest]
            assert matches, f"missing reviewed archive: {key}"
            with tarfile.open(matches[0],"r:gz") as archive:
                data = tomllib.loads(archive.extractfile(f"{package}-{version}/Cargo.toml").read().decode())
                assert data["package"]["license"] in ("MIT", "MIT OR Apache-2.0", "MIT/Apache-2.0", "Apache-2.0 OR MIT")
                assert not data.get("dependencies") and not data.get("build-dependencies")
                assert not data["package"].get("build",False)
                assert f"{package}-{version}/build.rs" not in archive.getnames()
        inv, discovery, req = (root/p for p in ("review.json","discovery.json","request.json"))
        inv.write_text(json.dumps(INVENTORY),encoding="utf-8")
        discovery.write_text(json.dumps(report),encoding="utf-8")
        out = root/"assembled"
        config = dict(requirement=REQUIREMENT,discovery_report=str(discovery),
                      contracts={"jaro_similarity":"tests/jaro.rs","edit_distance":"tests/edit.rs"},
                      target=str(target),output=str(out),inventory=str(inv),registry_cache=str(cache),
                      license_reviewed=False,excluded_owners=["KUNDURUHIMANEESHREDDY"])
        req.write_text(json.dumps(config),encoding="utf-8")
        rejected = run(binary,req,check=False,timeout=20)
        assert rejected.returncode != 0 and not out.exists()
        assert "review required" in rejected.stderr
        config["license_reviewed"]=True
        req.write_text(json.dumps(config),encoding="utf-8")
        result = json.loads(run(binary,req,timeout=900).stdout)
        proof = result["batch"]
        assert proof["completed"] is True and proof["integrations_verified"]==2
        assert proof==json.loads((out/"composer-contract-batch-evidence.json").read_text(encoding="utf-8"))
        assert snapshot(target)==before
        assert {s["verification"]["package"] for s in proof["steps"]}=={"strsim","fuzzy-string-distance"}
        assert {s["verification"]["public_symbol"] for s in proof["steps"]}=={"jaro","levenshtein_distance"}
        assert all(s["verification"]["reviewed_archive_verified"] and s["verification"]["strict_registry_closure"]
                   for s in proof["steps"])
        assert all((out/p).read_bytes()==(target/p).read_bytes() for p in ("tests/jaro.rs","tests/edit.rs"))
        print("PASS discovery report replay, reviewed closure, two independently verified upstream APIs",flush=True)
        print("ASSEMBLY_EVIDENCE "+json.dumps(result),flush=True)
        # Generate typed transport from verified compiler evidence only.
        bridge=compile_transport("title_match",proof,{"jaro_similarity":{"field":"similarity_milli","scale":1000},
                                                       "edit_distance":{"field":"distance"}})
        with (out/"src/main.rs").open("x",encoding="utf-8") as f:
            f.write(bridge)
        # The runtime itself executes inside the exact standalone engine image.
        image=run("docker","image","inspect","--format","{{.Id}}",engine).stdout.strip()
        examples=[("abc","abc",1000,0),("MARTHA","MARHTA",944,2),("abc","xyz",0,3)]
        requests=[]
        for a,b,_,_ in examples:
            requests.append(encode_record([value for _ in proof["steps"] for value in (a,b)]))
        observed=run_reviewed_rust(out,cache,INVENTORY,requests,image)
        assert observed==[{"similarity_milli":s,"distance":d} for _,_,s,d in examples],observed
        assert snapshot(target)==before
        print("PASS standalone engine offline execution: 2 upstream libraries, 3 independent combined records",flush=True)
        print("NOT verified: unrestricted application architecture or fully container-local orchestration")

if __name__=="__main__":
    main()
