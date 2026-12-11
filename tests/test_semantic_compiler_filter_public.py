"""Pre-ranking compilation admission and independent behavior on a pinned target."""
import json, os, shutil, tempfile
from pathlib import Path
from test_pinned_public_multifile import CACHE, TARGET_REPOS, cli, clone_exact, run
from test_contract_driven_public import candidate, REVIEWED_PINS
from test_contract_driven_multicapability_public import snapshot

MODEL = Path(os.environ["COMPOSER_SEMANTIC_MODEL"]).resolve()
def main():
    run("docker","image","inspect","rust:1.99-slim")
    with tempfile.TemporaryDirectory(prefix="composer-compiler-admission-") as tmp:
        root=Path(tmp)
        original=root/"original"
        url,sha=TARGET_REPOS["cfg-if"]
        clone_exact(url,sha,original)
        target=root/"target"
        shutil.copytree(original,target,ignore=shutil.ignore_patterns(".git"))
        contract="tests/compiler_admission.rs"
        (target/contract).parent.mkdir(exist_ok=True)
        (target/contract).write_text('use cfg_if::ported;\n#[test] fn independent() { assert_eq!(ported([1,2,3],1..4),true); assert_eq!(ported([1,2,3],1..3),false); assert_eq!(ported(["a","b"],["a","c"]),false); }\n',encoding="utf-8")
        before=snapshot(target)
        original_before=snapshot(original)
        inventory=root/"inventory.json"
        pins={"itertools@0.15.0":REVIEWED_PINS["itertools@0.15.0"]}
        approved=[candidate("itertools","0.15.0",s,"https://github.com/rust-itertools/itertools","37bd72aa6d58e594711d127b52418ca5e58b6091") for s in ["assert_equal","equal"]]
        inventory.write_text(json.dumps(dict(schema_version=2,approved_sources=approved,archive_sha256=pins)),encoding="utf-8")
        output=root/"out"
        args=["compose-discovered-rust","Check whether two iterators yield matching elements without requiring identical collection types",str(target),"--api-kind","generic","--semantic-model",str(MODEL),"--semantic-source-context","--semantic-compiler-filter","--inventory",str(inventory),"--output",str(output),"--target-alias","ported","--contract-test",contract,"--registry-cache",str(CACHE),"--license-reviewed","--no-default-features"]
        proc=cli(*args,timeout=420,require_success=False)
        report=json.loads(proc.stdout) if proc.stdout.strip().startswith("{") else {}
        print("EVIDENCE_JSON "+json.dumps(dict(exit=proc.returncode,report=report,stderr=proc.stderr[-2500:],original_preserved=snapshot(target)==before and snapshot(original)==original_before)),flush=True)
        assert proc.returncode==0 and report["completed"]
        admission={r["symbol"]:r for r in report["compiler_admission"]}
        assert not admission["assert_equal"]["admitted"] and "E0308" in admission["assert_equal"]["explanation"]
        assert admission["equal"]["admitted"]
        assert [r["symbol"] for r in report["semantic_ranking"]]==["equal"]
        assert report["integration"]["selected_symbol"]=="equal" and report["integration"]["tests_passed"]
        assert len(report["integration"]["attempts"])==1
        assert snapshot(target)==before and snapshot(original)==original_before
        assert not list(root.glob(".composer-upstream-*.tmp"))
        # A compile-only passing candidate must still fail behavior when the
        # oracle is wrong. It may not publish a target or claim completion.
        wrong=root/"wrong"
        (target/contract).write_text('use cfg_if::ported;\n#[test] fn independent() { assert_eq!(ported([1],[2]),true); }\n',encoding="utf-8")
        wrong_before=snapshot(target)
        args[args.index(str(output))]=str(wrong)
        proc=cli(*args,timeout=420,require_success=False)
        report=json.loads(proc.stdout) if proc.stdout.strip().startswith("{") else {}
        print("NEGATIVE_EVIDENCE "+json.dumps(dict(exit=proc.returncode,report=report,output_absent=not wrong.exists(),original_preserved=snapshot(target)==wrong_before)),flush=True)
        assert not wrong.exists() and snapshot(target)==wrong_before
        assert not report.get("completed",False)
        assert any(r["admitted"] and r["symbol"]=="equal" for r in report.get("compiler_admission",[]))
        assert not list(root.glob(".composer-upstream-*.tmp"))
if __name__=="__main__":
    main()