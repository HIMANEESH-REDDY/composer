"""Live, reviewed generic and exported macro reuse on a pinned no_std target.

The compiler and independent target tests are mandatory. No source execution
on the host; Cargo fetch only populates the registry. The test is a host-target
no_std declaration/default-feature check, not a bare-metal compatibility claim.
"""
from __future__ import annotations
import json
import shutil
import tempfile
from pathlib import Path
from test_pinned_public_multifile import CACHE, TARGET_REPOS, cli, clone_exact, run

CASES = [
    ("generic", "itertools", "equal", "itertools", "0.15.0", "equal",
     "https://github.com/rust-itertools/itertools",
     "37bd72aa6d58e594711d127b52418ca5e58b6091", "ported_equal",
     'use cfg_if::ported_equal;\n#[test] fn oracle() { assert_eq!(ported_equal([2,5,8], [2,5,8]), true); assert_eq!(ported_equal([1,2], [1,3]), false); assert_eq!(ported_equal([1,2], [1]), false); assert_eq!(ported_equal(["a","b"], ["a","b"]), true); }\n'),
    ("macro", "hex-literal", None, "hex-literal", "1.1.0", "hex",
     "https://github.com/RustCrypto/utils",
     "5c88fe4aa935251bb8285b9e8f8c7433c464e833", "ported_hex",
     'use cfg_if::ported_hex;\n#[test] fn oracle() { assert_eq!(ported_hex!("01 aF 80"), [1u8,175,128]); assert_eq!(ported_hex!("00" "ff"), [0u8,255]); }\n'),
]

def main():
    run("docker", "image", "inspect", "rust:1.99-slim")
    with tempfile.TemporaryDirectory(prefix="composer-extended-public-") as tmp:
        root=Path(tmp)
        original=root/"original"
        url, sha=TARGET_REPOS["cfg-if"]
        clone_exact(url, sha, original)
        assert "#![no_std]" in (original/"src/lib.rs").read_text(encoding="utf-8")
        records=[]
        for kind, query, function, pkg, version, symbol, repo, release_sha, alias, contract in CASES:
            path=root/f"{kind}-candidates.json"
            args=["discover-external-rust",query,"--api-kind",kind,"--registry-cache",str(CACHE),
                  "--limit","3","--exclude-owner","KUNDURUHIMANEESHREDDY","--output",str(path)]
            if function: args+=["--function",function]
            report=json.loads(cli(*args).stdout)
            assert report["api_kind"]==kind
            print("DISCOVERY "+json.dumps({"kind":kind,"candidates":report["candidates"]}),flush=True)
            # Discovery is live. This benchmark executes only the reviewed pinned
            # registry release, not arbitrary novel suggested candidates.
            chosen=[x for x in report["candidates"] if x["package"]==pkg and x["version_requirement"]==version
                    and x["public_symbol"]==symbol and x["upstream_repository"]==repo]
            assert len(chosen)==1,report
            target=root/f"{kind}-target"
            shutil.copytree(original,target,ignore=shutil.ignore_patterns(".git"))
            test=Path("tests/composer_extended_contract.rs")
            (target/test).parent.mkdir(exist_ok=True)
            (target/test).write_text(contract,encoding="utf-8")
            baseline={str(x):(target/x).read_bytes() for x in [Path("Cargo.toml"),Path("src/lib.rs"),test]}
            fetch=root/f"{kind}-fetch"
            shutil.copytree(target,fetch)
            manifest=fetch/"Cargo.toml"
            text=manifest.read_text(encoding="utf-8")
            dep=f'{pkg} = {{ version = "={version}", default-features = false }}'
            if "[dependencies]" in text: text=text.replace("[dependencies]", "[dependencies]\n"+dep,1)
            else: text+="\n[dependencies]\n"+dep+"\n"
            manifest.write_text(text,encoding="utf-8")
            run("cargo","fetch","--manifest-path",str(manifest),"--target","x86_64-unknown-linux-gnu",timeout=180)
            output=root/f"{kind}-verified"
            command=["verify-external-rust-crate",str(target),"--output",str(output),
                     "--package",pkg,"--version",version,"--public-symbol",symbol,"--target-alias",alias,
                     "--contract-test",str(test),"--registry-cache",str(CACHE),
                     "--upstream-repository",repo,"--upstream-commit",release_sha,"--license-reviewed",
                     "--no-default-features"]
            if kind=="macro": command.append("--macro-contract")
            result=json.loads(cli(*command).stdout)
            evidence=json.loads((output/"composer-upstream-crate-evidence.json").read_text(encoding="utf-8"))
            graph=json.loads((output/"composer-cargo-lock-graph.json").read_text(encoding="utf-8"))
            assert result["offline_tests_passed"] and evidence["network_disabled"]
            assert evidence["default_features_disabled"] is True and evidence["macro_contract"]==(kind=="macro")
            assert "#![no_std]" in (output/"src/lib.rs").read_text(encoding="utf-8")
            assert "default-features = false" in (output/"Cargo.toml").read_text(encoding="utf-8")
            assert all((target/x).read_bytes()==raw for x,raw in baseline.items())
            assert any(x["name"]==pkg and x["version"]==version for x in graph["packages"])
            if kind=="generic": assert any(x["name"]=="either" for x in graph["packages"])
            assert evidence["provenance_commit_matched_to_registry_artifact"] is False
            # A false independent oracle must fail and must not publish.
            wrong=root/f"{kind}-wrong"
            shutil.copytree(target,wrong)
            (wrong/test).write_text(contract.replace("true);","false);",1) if kind=="generic" else contract.replace("175,128","174,128",1),encoding="utf-8")
            badout=root/f"{kind}-rejected"
            bad=command.copy()
            bad[1]=str(wrong)
            bad[bad.index("--output")+1]=str(badout)
            rejected=cli(*bad,require_success=False)
            assert rejected.returncode!=0 and not badout.exists()
            assert "test result: FAILED" in rejected.stderr or "assertion" in rejected.stderr, rejected.stderr[-3000:]
            row={"kind":kind,"package":pkg,"version":version,"symbol":symbol,
                 "target":url,"target_sha":sha,"source_release_sha_claimed":release_sha,
                 "offline_tests":True,"no_std_attribute_preserved":True,"default_features_disabled":True,
                 "negative_behavior_rejected":True,"lock_package_count":graph["package_count"],
                 "elapsed_seconds":result["elapsed_seconds"],"candidate_count":len(report["candidates"])}
            print("CASE_EVIDENCE "+json.dumps(row),flush=True)
            records.append(row)
        print("EVIDENCE_JSON "+json.dumps({"cases":records,"limits":"Host Linux test scope, not freestanding target verification; reviewed pinned sources only; no macro-generated function expansion discovery."}),flush=True)

if __name__=="__main__":
    main()
