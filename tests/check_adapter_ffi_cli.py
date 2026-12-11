"""Smoke test of the advisory FFI CLI; never compiles or runs fixture code."""
import argparse
import hashlib
import json
from pathlib import Path
import subprocess
import tempfile

def sha(data):
    return hashlib.sha256(data).hexdigest()

def run(exe, spec, work):
    path = work / "spec.json"
    path.write_text(json.dumps(spec), encoding="utf-8")
    proc = subprocess.run([str(exe), "--spec", str(path)], capture_output=True, text=True, timeout=45)
    if proc.returncode:
        raise RuntimeError(proc.stderr)
    return json.loads(proc.stdout)

def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--exe", required=True, type=Path)
    args = parser.parse_args()
    exe = args.exe.resolve(strict=True)
    with tempfile.TemporaryDirectory(prefix="composer-ffi-cli-") as d:
        root = Path(d)
        capsule = root / "capsule"
        entries = []
        for name, body, kind in [
            ("math.hpp", b"#include <cstdint>\nint64_t twice(int64_t);\n", "source"),
            ("math.cpp", b'#include "math.hpp"\nint64_t twice(int64_t x){return x*2;}\n', "source"),
            ("LICENSE", b"Locally authored test fixture; no upstream license claim.\n", "license_evidence"),
        ]:
            rel = ("source/" if kind == "source" else "licenses/") + name
            path = capsule / rel
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_bytes(body)
            entries.append(dict(source_path=name,capsule_path=rel,file_kind=kind,size_bytes=len(body),sha256=sha(body)))
        # Synthetic metadata is intentional; no source authenticity or review is asserted.
        manifest = dict(schema_version=1,capsule_id="ffi-cli-fixture",capability_id="ffi-fixture",
                        description="Locally authored smoke test",created_at_unix=0,
                        source_repository_url="https://github.com/example/fixture",source_commit_sha="a"*40,
                        source_tree_sha=None,dependency_closure_strategy="fixture",
                        files=entries,included_source_files=["math.hpp","math.cpp"],included_symbol_ids=[],
                        external_or_unresolved_imports=[],unfollowed_symbol_references=[],
                        license_evidence_files=["LICENSE"],license_review_required=True,boundary_warnings=[])
        mb = json.dumps(manifest).encode()
        (capsule/"manifest.json").write_bytes(mb)
        contracts = root/"contracts.json"
        cb = b'[{"input":{"args":[2]},"expected_output":{"result":4}}]'
        contracts.write_bytes(cb)
        signature = dict(header="math.hpp",function="twice",parameters=["i64"],result="i64")
        units = ["math.cpp"]
        draft = run(exe,dict(mode="fingerprint_ffi",signature=signature,translation_units=units),root)
        assert draft["status"] == "draft_fingerprint"
        assert not draft["execution_authorized"] and not draft["integration_verified"]
        spec = dict(mode="observe_ffi",capsule=str(capsule),contracts=str(contracts),
                    review=dict(source_review=dict(manifest_sha256=sha(mb),
                         repository_url=manifest["source_repository_url"],commit_sha="a"*40,
                         entrypoint="math.hpp",contracts_sha256=sha(cb),runtime_image_id="sha256:"+"0"*64,
                         source="cpp",target="python",license_reviewed=False,
                         dependency_closure_reviewed=False,interface_reviewed=False,
                         independent_contract_reviewed=False),
                         signature=signature,translation_units=units,abi_sha256=draft["abi_sha256"]))
        observed=run(exe,spec,root)
        assert observed["status"]=="blocked"
        assert observed["observation"]["review_matches_artifacts"]
        assert observed["observation"]["verified_files"]==3
        assert not observed["observation"]["runtime_present"]
        assert not observed["observation"]["upstream_authenticity_attested"]
        assert not observed["execution_authorized"] and not observed["integration_verified"]
        spec["review"]["signature"]["function"]="changed"
        stale=run(exe,spec,root)
        assert stale["status"]=="blocked"
        assert not stale["observation"]["review_matches_artifacts"]
        assert "ffi_interface_or_fingerprint_mismatch" in stale["observation"]["blockers"]
        print("PASS: FFI fingerprint, artifact observation, absent runtime/review, stale signature (no source execution)")

if __name__=="__main__":
    main()
