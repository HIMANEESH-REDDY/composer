"""Strict registry-only atomic batch on a pinned real multi-package workspace.

The fixed checksums are benchmark pins, not a comprehensive human supply-chain
audit. Cargo fetch only downloads; all builds/tests are isolated.
"""
import json, tempfile, shutil, argparse, os, hashlib
from pathlib import Path
from test_pinned_public_multifile import CACHE, cli, clone_exact, run
from test_contract_driven_public import INVENTORY, REVIEWED_PINS
from test_contract_driven_multicapability_public import snapshot

REPO="https://github.com/dtolnay/thiserror.git"
SHA="aa7e8161d55acd7792f4e3d1d9b1b3052134dfaf"
FIRST="tests/composer_workspace_similarity.rs"
SECOND="tests/composer_workspace_hex.rs"
SIMILARITY="""use thiserror::ported_similarity;
#[test] fn similarity_oracle() {
    assert_eq!(ported_similarity("abc", "abc"), 1.0);
    assert_eq!(ported_similarity("abc", "xyz"), 0.0);
    assert!((ported_similarity("MARTHA", "MARHTA") - 17.0 / 18.0).abs() < 1e-12);
}
"""
MACRO="""use thiserror::ported_hex;
#[test] fn bytes_oracle() {
    assert_eq!(ported_hex!("01 aF 80"), [1u8,175,128]);
    assert_eq!(ported_hex!("00" "ff"), [0u8,255]);
}
"""
PLAN=[
    dict(query="jaro similarity",target_alias="ported_similarity",target_signature="ported_similarity(&str,&str)->f64",contract_test=FIRST,api_kind="scalar",disable_default_features=False),
    dict(query="hex-literal",target_alias="ported_hex",target_signature=None,contract_test=SECOND,api_kind="macro",disable_default_features=True),
]
def prefetch_reviewed_archives(pins):
    """Download only exact reviewed releases; no dependency builds on the host."""
    for key, digest in sorted(pins.items()):
        name, version = key.rsplit("@", 1)
        archive_name = f"{name}-{version}.crate"
        archives = list((CACHE / "cache").glob(f"*/{archive_name}"))
        if not archives:
            run("cargo", "info", key, timeout=180)
            archives = list((CACHE / "cache").glob(f"*/{archive_name}"))
        assert archives, f"missing reviewed archive: {key}"
        assert all(hashlib.sha256(a.read_bytes()).hexdigest() == digest for a in archives), f"reviewed archive checksum mismatch: {key}"


def main():
    parser=argparse.ArgumentParser()
    parser.add_argument("--trials",type=int,default=3,choices=[1,3])
    args=parser.parse_args()
    run("docker","image","inspect","rust:1.99-slim")
    pins=json.loads((Path(__file__).parent/"fixtures/thiserror-workspace-registry-pins.json").read_text())
    assert len(pins)==34
    with tempfile.TemporaryDirectory(prefix="composer-real-workspace-batch-") as temp:
        root=Path(temp); original=root/"original"
        clone_exact(REPO,SHA,original)
        original_before=snapshot(original)
        target=root/"target"
        shutil.copytree(original,target,ignore=shutil.ignore_patterns(".git"))
        (target/FIRST).write_text(SIMILARITY,encoding="utf-8")
        (target/SECOND).write_text(MACRO,encoding="utf-8")
        before=snapshot(target)
        fetch=root/"fetch";shutil.copytree(target,fetch)
        manifest=fetch/"Cargo.toml";content=manifest.read_text(encoding="utf-8")
        manifest.write_text(content.replace("[dependencies]","[dependencies]\nstrsim = \"=0.11.1\"\nhex-literal = \"=1.1.0\"",1),encoding="utf-8")
        run("cargo","fetch","--manifest-path",str(manifest),timeout=180)
        prefetch_reviewed_archives(pins)
        inventory=root/"inventory.json";inventory.write_text(json.dumps(dict(schema_version=2,approved_sources=INVENTORY,archive_sha256=pins)),encoding="utf-8")
        plan=root/"plan.json";plan.write_text(json.dumps(PLAN),encoding="utf-8")
        records=[]
        for i in range(1,args.trials+1):
            out=root/f"verified-{i}"
            cmd=["compose-discovered-batch",str(target),"--plan",str(plan),"--inventory",str(inventory),"--output",str(out),"--registry-cache",str(CACHE),"--license-reviewed","--exclude-owner","KUNDURUHIMANEESHREDDY"]
            result=json.loads(cli(*cmd,timeout=900).stdout)
            assert result["completed"] and result["workspace_all_targets"] and result["integrations_verified"]==2
            first,second=result["steps"]
            assert first["report"]["integration"]["selected_symbol"]=="jaro"
            assert second["report"]["integration"]["selected_symbol"]=="hex"
            proof=second["verification"]
            closure=proof["strict_registry_closure"]
            assert proof["workspace_all_targets"] and closure["local_roots"]==3
            assert set(closure["local_packages"])=={"thiserror","thiserror-impl","thiserror_no_std_test"}
            assert closure["lock_package_count"]==37 and len(closure["registry_packages"])==34
            assert all((out/k).read_bytes()==before[k] for k in (FIRST,SECOND,"impl/Cargo.toml","tests/no-std/Cargo.toml"))
            assert snapshot(target)==before and snapshot(original)==original_before
            assert not list(root.glob(".composer-contract-batch-*.tmp"))
            row={"trial":i,"target":REPO,"target_sha":SHA,"selected":["jaro","hex"],"workspace_all_targets":True,"local_packages":closure["local_packages"],"lock_packages":closure["lock_package_count"],"registry_packages":len(closure["registry_packages"]),"archive_files":sum(p["matched_files"] for p in closure["registry_packages"]),"seconds":[first["verification"]["elapsed_seconds"],proof["elapsed_seconds"]],"original_preserved":True,"both_contracts_preserved":True}
            print("TRIAL_EVIDENCE "+json.dumps(row),flush=True);records.append(row)
        print("EVIDENCE_JSON "+json.dumps({"trials":records,"passed":len(records)}),flush=True)
if __name__=="__main__":
    main()
