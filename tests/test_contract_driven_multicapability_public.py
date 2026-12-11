"""Two reviewed capabilities on one freshly pinned public target.

Both steps use the actual autonomous command, with archive pins and a typed
scalar contract. The second run must retain and execute the first contract.
No claim of an atomic multi-capability CLI transaction.
"""
from __future__ import annotations
import json
import shutil
import tempfile
from pathlib import Path
from test_pinned_public_multifile import CACHE, TARGET_REPOS, cli, clone_exact, run
from test_contract_driven_public import INVENTORY, REVIEWED_PINS

FIRST="tests/composer_similarity_contract.rs"
SECOND="tests/composer_hex_contract.rs"
SIMILARITY="""use rustc_hash::ported_similarity;
#[test] fn similarity_oracle() {
    assert_eq!(ported_similarity("abc", "abc"), 1.0);
    assert_eq!(ported_similarity("abc", "xyz"), 0.0);
    assert!((ported_similarity("MARTHA", "MARHTA") - 17.0 / 18.0).abs() < 1e-12);
}
"""
MACRO="""use rustc_hash::ported_hex;
#[test] fn bytes_oracle() {
    assert_eq!(ported_hex!("01 aF 80"), [1u8,175,128]);
    assert_eq!(ported_hex!("00" "ff"), [0u8,255]);
}
"""
def snapshot(root):
    return {p.relative_to(root).as_posix():p.read_bytes()
            for p in root.rglob("*") if p.is_file() and ".git" not in p.relative_to(root).parts}

def main():
    run("docker","image","inspect","rust:1.99-slim")
    with tempfile.TemporaryDirectory(prefix="composer-multicapability-") as temp:
        root=Path(temp)
        original=root/"original"
        url,sha=TARGET_REPOS["rustc-hash"]
        clone_exact(url,sha,original)
        original_before=snapshot(original)
        target=root/"target"
        shutil.copytree(original,target,ignore=shutil.ignore_patterns(".git"))
        (target/FIRST).parent.mkdir(exist_ok=True)
        (target/FIRST).write_text(SIMILARITY,encoding="utf-8")
        inventory=root/"inventory.json"
        pins={k:REVIEWED_PINS[k] for k in {c["package"]+"@"+c["version_requirement"] for c in INVENTORY}}
        body={"schema_version":2,"approved_sources":INVENTORY,"archive_sha256":pins}
        inventory.write_text(json.dumps(body),encoding="utf-8")
        bad=root/"wrong-digest.json"
        bad.write_text(json.dumps({**body,"archive_sha256":{**pins,"strsim@0.11.1":"0"*64}}),encoding="utf-8")
        fetch=root/"fetch"
        shutil.copytree(target,fetch)
        manifest=fetch/"Cargo.toml"
        content=manifest.read_text(encoding="utf-8")
        deps='strsim = "=0.11.1"\nhex-literal = { version = "=1.1.0", default-features = false }\n'
        manifest.write_text(content.replace("[dependencies]","[dependencies]\n"+deps,1) if "[dependencies]" in content else content+"\n[dependencies]\n"+deps,encoding="utf-8")
        run("cargo","fetch","--manifest-path",str(manifest),"--target","x86_64-unknown-linux-gnu",timeout=180)

        def command(query, source, output, alias, contract, inv=inventory, kind="scalar", signature=None):
            args=["compose-discovered-rust",query,str(source),"--inventory",str(inv),
                  "--output",str(output),"--target-alias",alias,"--contract-test",contract,
                  "--registry-cache",str(CACHE),"--exclude-owner","KUNDURUHIMANEESHREDDY",
                  "--api-kind",kind,"--license-reviewed"]
            if signature: args+=["--target-signature",signature]
            if kind=="macro": args.append("--no-default-features")
            return args
        # Wrong review pin must reject every eligible candidate before compilation.
        rejected=root/"bad-digest-output"
        r=cli(*command("jaro similarity",target,rejected,"ported_similarity",FIRST,bad,
                       signature="ported_similarity(&str,&str)->f64"),require_success=False,timeout=720)
        assert r.returncode!=0 and not rejected.exists(),r.stdout
        report=json.loads(r.stdout)
        assert report["integration"]["attempts"] and all("registry provenance" in a["explanation"] for a in report["integration"]["attempts"]),report
        print("CONTROL digest_mismatch_rejected",flush=True)
        # Same behavioral tests with deliberately incompatible explicit result type.
        rejected=root/"bad-type-output"
        r=cli(*command("jaro similarity",target,rejected,"ported_similarity",FIRST,
                       signature="ported_similarity(&str,&str)->f32"),require_success=False,timeout=720)
        assert r.returncode!=0 and not rejected.exists()
        report=json.loads(r.stdout)
        assert any("compilation_failure_reported" in a["explanation"] for a in report["integration"]["attempts"]),report
        print("CONTROL compiler_type_mismatch_rejected",flush=True)

        out1=root/"step1"
        target_before=snapshot(target)
        one=json.loads(cli(*command("jaro similarity",target,out1,"ported_similarity",FIRST,
                                   signature="ported_similarity(&str,&str)->f64"),timeout=720).stdout)
        assert one["completed"] and one["integration"]["selected_symbol"]=="jaro"
        assert snapshot(target)==target_before
        p1=json.loads((out1/"composer-upstream-crate-evidence.json").read_text(encoding="utf-8"))
        assert p1["reviewed_archive_verified"] and p1["target_signature"]=="ported_similarity(&str,&str)->f64"
        print("STAGE1 "+json.dumps({"package":p1["package"],"files":p1["reviewed_archive_files_matched"],"seconds":p1["elapsed_seconds"]}),flush=True)

        # Add only a second independent oracle to the disposable stage.
        (out1/SECOND).write_text(MACRO,encoding="utf-8")
        staged_before=snapshot(out1)
        out2=root/"step2"
        two=json.loads(cli(*command("hex-literal",out1,out2,"ported_hex",SECOND,kind="macro"),timeout=720).stdout)
        assert two["completed"] and two["integration"]["selected_symbol"]=="hex"
        assert snapshot(out1)==staged_before and snapshot(original)==original_before
        assert (out2/FIRST).read_bytes()==(out1/FIRST).read_bytes()
        assert (out2/SECOND).read_bytes()==(out1/SECOND).read_bytes()
        p2=json.loads((out2/"composer-upstream-crate-evidence.json").read_text(encoding="utf-8"))
        assert p2["reviewed_archive_verified"]
        assert "similarity_oracle ... ok" in p2["log_tail"] and "bytes_oracle ... ok" in p2["log_tail"],p2["log_tail"][-2000:]
        graph=json.loads((out2/"composer-cargo-lock-graph.json").read_text(encoding="utf-8"))
        assert {"strsim","hex-literal"}.issubset({p["name"] for p in graph["packages"]})
        print("EVIDENCE_JSON "+json.dumps({"target":url,"target_sha":sha,"typed_api":p1["target_signature"],
                 "first_package":p1["package"],"second_package":p2["package"],"both_contracts_passed":True,
                 "digest_mismatch_rejected":True,"compiler_type_mismatch_rejected":True,
                 "both_archive_pins_verified":True,"original_preserved":True,"lock_packages":graph["package_count"],
                 "seconds":[p1["elapsed_seconds"],p2["elapsed_seconds"]],
                 "scope":"Two staged invocations, not a single atomic batch. Explicit types and reviewed inventory required."}),flush=True)
if __name__=="__main__":
    main()
