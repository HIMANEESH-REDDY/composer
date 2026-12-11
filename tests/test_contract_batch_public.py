"""Strict atomic two-capability integration against a pinned public target.
The wrong lexical candidate has an incompatible return type. Only compiler and
behavioral checks allow fallback to a reviewed function with a different name.
Missing transitive pin in stage two must roll back the entire batch.
"""
from __future__ import annotations
import json
import shutil
import tempfile
from pathlib import Path
from test_pinned_public_multifile import CACHE, TARGET_REPOS, cli, clone_exact, run
from test_contract_driven_public import candidate, REVIEWED_PINS
from test_contract_driven_multicapability_public import snapshot

INVENTORY=[
    candidate("strsim","0.11.1","levenshtein","https://github.com/rapidfuzz/strsim-rs","76c5a900e6e12cfc605eee5ab6e36300384c8682"),
    candidate("strsim","0.11.1","jaro","https://github.com/rapidfuzz/strsim-rs","76c5a900e6e12cfc605eee5ab6e36300384c8682"),
    candidate("itertools","0.15.0","equal","https://github.com/rust-itertools/itertools","37bd72aa6d58e594711d127b52418ca5e58b6091"),
]
PINS={
    "strsim@0.11.1":REVIEWED_PINS["strsim@0.11.1"],
    "itertools@0.15.0":REVIEWED_PINS["itertools@0.15.0"],
    "either@1.19.0":"0e9c71c2167ca323c882b99918929403426e2373ea17242ff5653e0d5e1058be",
    "rustc-std-workspace-core@1.0.1":"aa9c45b374136f52f2d6311062c7146bff20fec063c3f5d46a410bd937746955",
}
FIRST="tests/composer_jaro_contract.rs"
SECOND="tests/composer_equal_contract.rs"
SIMILARITY="""use cfg_if::ported_similarity;
#[test] fn similarity_oracle() {
    assert_eq!(ported_similarity("abc", "abc"), 1.0);
    assert_eq!(ported_similarity("abc", "xyz"), 0.0);
    assert!((ported_similarity("MARTHA", "MARHTA") - 17.0 / 18.0).abs() < 1e-12);
}
"""
GENERIC="""use cfg_if::ported_equal;
#[test] fn equality_oracle() {
    assert_eq!(ported_equal([2,5,8], [2,5,8]), true);
    assert_eq!(ported_equal([1,2], [1,3]), false);
    assert_eq!(ported_equal([1,2], [1]), false);
    assert_eq!(ported_equal(["a","b"], ["a","b"]), true);
}
"""
PLAN=[
    dict(query="levenshtein distance",target_alias="ported_similarity",target_signature="ported_similarity(&str,&str)->f64",contract_test=FIRST,api_kind="scalar",disable_default_features=True),
    dict(query="itertools equal",target_alias="ported_equal",target_signature=None,contract_test=SECOND,api_kind="generic",disable_default_features=True),
]
def main():
    run("docker","image","inspect","rust:1.99-slim")
    with tempfile.TemporaryDirectory(prefix="composer-atomic-real-") as temp:
        root=Path(temp); original=root/"original"
        url,sha=TARGET_REPOS["cfg-if"]
        clone_exact(url,sha,original)
        original_before=snapshot(original)
        target=root/"target"
        shutil.copytree(original,target,ignore=shutil.ignore_patterns(".git"))
        (target/FIRST).parent.mkdir(exist_ok=True)
        (target/FIRST).write_text(SIMILARITY,encoding="utf-8")
        (target/SECOND).write_text(GENERIC,encoding="utf-8")
        before=snapshot(target)
        fetch=root/"fetch"
        shutil.copytree(target,fetch)
        manifest=fetch/"Cargo.toml"
        content=manifest.read_text(encoding="utf-8")
        deps='strsim = "=0.11.1"\nitertools = { version = "=0.15.0", default-features = false }\n'
        manifest.write_text(content.replace("[dependencies]","[dependencies]\n"+deps,1) if "[dependencies]" in content else content+"\n[dependencies]\n"+deps,encoding="utf-8")
        run("cargo","fetch","--manifest-path",str(manifest),"--target","x86_64-unknown-linux-gnu",timeout=180)
        plan=root/"plan.json";plan.write_text(json.dumps(PLAN),encoding="utf-8")
        good=root/"inventory.json";bad=root/"missing-transitive.json"
        good.write_text(json.dumps(dict(schema_version=2,approved_sources=INVENTORY,archive_sha256=PINS)),encoding="utf-8")
        bad.write_text(json.dumps(dict(schema_version=2,approved_sources=INVENTORY,archive_sha256={k:v for k,v in PINS.items() if k!="either@1.19.0"})),encoding="utf-8")
        def cmd(inv,out):
            return ["compose-discovered-batch",str(target),"--plan",str(plan),"--inventory",str(inv),"--output",str(out),"--registry-cache",str(CACHE),"--license-reviewed","--exclude-owner","KUNDURUHIMANEESHREDDY"]
        rejected=root/"rejected"
        result=cli(*cmd(bad,rejected),require_success=False,timeout=720)
        assert result.returncode!=0 and not rejected.exists(),result.stdout
        assert "batch step 2 failed" in result.stderr and "unapproved resolved dependency either@1.19.0" in result.stderr,result.stderr[-4000:]
        assert not list(root.glob(".composer-contract-batch-*.tmp")) and snapshot(target)==before
        print("CONTROL late_transitive_pin_failure_rolled_back",flush=True)
        records=[]
        for n in range(1,4):
            out=root/f"verified-{n}"
            result=json.loads(cli(*cmd(good,out),timeout=720).stdout)
            assert result["completed"] and result["integrations_verified"]==2
            first,second=result["steps"]
            a=first["report"]["integration"]["attempts"]
            assert a[0]["public_symbol"]=="levenshtein" and "compilation_failure_reported" in a[0]["explanation"],a
            assert first["report"]["integration"]["selected_symbol"]=="jaro"
            assert second["report"]["integration"]["selected_symbol"]=="equal"
            proof=second["verification"]
            closure=proof["strict_registry_closure"]
            assert any(p["package"]=="either" and p["sha256"]==PINS["either@1.19.0"] for p in closure["registry_packages"])
            assert "similarity_oracle ... ok" in proof["log_tail"] and "equality_oracle ... ok" in proof["log_tail"],proof["log_tail"]
            assert all((out/k).read_bytes()==before[k] for k in (FIRST,SECOND))
            assert snapshot(target)==before and snapshot(original)==original_before
            assert not list(root.glob(".composer-contract-batch-*.tmp"))
            row={"trial":n,"target":url,"target_sha":sha,"compiler_rejection":a[0],"selected":["jaro","equal"],"closure":closure,"all_contracts_passed":True,"original_preserved":True}
            print("TRIAL_EVIDENCE "+json.dumps(row),flush=True);records.append(row)
        print("EVIDENCE_JSON "+json.dumps({"trials":records,"passed":3,"rollback_control":True,"scope":"Reviewed exact registry lock closure, including inactive optional packages. Two staged contracts; one final publication. No publisher-authentication or hostile-code sandbox claim."}),flush=True)
if __name__=="__main__":
    main()
