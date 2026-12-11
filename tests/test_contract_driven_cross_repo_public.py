"""Three independent trials per scenario of contract-driven public reuse.

The similarity request is deliberately more specific than its oracle: the
wrong high-ranking Jaro-Winkler implementation must be rejected in favor of
Jaro from a separate repository. This is a recovery stress test, not natural
language intent inference. All artifacts are reviewed, exact registry releases.
"""
from __future__ import annotations
import argparse
import json
import os
import shutil
import tempfile
from pathlib import Path
from test_pinned_public_multifile import CACHE, TARGET_REPOS, cli, clone_exact, run
from test_external_recovery_public import TARGET, JARO_CONTRACT
from test_contract_driven_public import candidate
from test_unseen_semantics_public import REVERSE_TOOLCHAIN, REVERSE_IMAGE

INVENTORY=[
    candidate("strsim","0.11.1","jaro_winkler","https://github.com/rapidfuzz/strsim-rs","76c5a900e6e12cfc605eee5ab6e36300384c8682"),
    candidate("textdistance","1.1.1","str::jaro","https://github.com/life4/textdistance.rs","0f92088dfc84a99a7652b3f6d7e268afd98dbaa6"),
    candidate("itertools","0.15.0","equal","https://github.com/rust-itertools/itertools","37bd72aa6d58e594711d127b52418ca5e58b6091"),
]
REVIEWED_PINS = {'strsim@0.11.1': '7da8b5736845d9f2fcb837ea5d9e2628564b3b043a70948a3f0b778838c5fb4f', 'textdistance@1.1.1': 'aa672c55ab69f787dbc9126cc387dbe57fdd595f585e4524cf89018fa44ab819', 'itertools@0.15.0': '8b4baf93f58d4425749ca49a51c50ebab072c5df6994d08fed93541c331481dc', 'hex-literal@1.1.0': 'e712f64ec3850b98572bffac52e2c6f282b29fe6c5fa6d42334b30be438d95c1'}
CONTRACT="tests/composer_cross_repo_contract.rs"
GENERIC="""use byteorder::ported_equal;
#[test] fn independent_oracle() {
    assert_eq!(ported_equal([2,5,8], [2,5,8]), true);
    assert_eq!(ported_equal([1,2], [1,3]), false);
    assert_eq!(ported_equal([1,2], [1]), false);
    assert_eq!(ported_equal(["a","b"], ["a","b"]), true);
}
"""
SCENARIOS={
    "cross-repo": (TARGET, "scalar", "jaro winkler", "ported_jaro", JARO_CONTRACT,
                   "textdistance", "str::jaro", 'strsim = "=0.11.1"\ntextdistance = "=1.1.1"\n'),
    "generic": (("https://github.com/BurntSushi/byteorder.git","ec068eefa042d494475db125c4b034bd8e9e34dd"),
                "generic","itertools equal","ported_equal",GENERIC,"itertools","equal",
                'itertools = { version = "=0.15.0", default-features = false }\n'),
}
def main():
    parser=argparse.ArgumentParser()
    parser.add_argument("--scenario",choices=SCENARIOS,required=True)
    scenario=parser.parse_args().scenario
    (url,sha),kind,query,alias,contract,expected,symbol,deps=SCENARIOS[scenario]
    # The pinned byteorder source has nightly-only original benches.
    # Preserve all targets and select the existing digest-pinned nightly.
    if scenario=="generic":
        run("docker","image","inspect",REVERSE_IMAGE)
        os.environ["COMPOSER_VERIFIER_TOOLCHAIN"]=REVERSE_TOOLCHAIN
    else:
        run("docker","image","inspect","rust:1.99-slim")
        os.environ.pop("COMPOSER_VERIFIER_TOOLCHAIN",None)
    with tempfile.TemporaryDirectory(prefix=f"composer-cross-{scenario}-") as temp:
        root=Path(temp)
        original=root/"original"
        clone_exact(url,sha,original)
        inventory=root/"inventory.json"
        inventory.write_text(json.dumps({"schema_version":2,"approved_sources":INVENTORY,"archive_sha256":{k:REVIEWED_PINS[k] for k in {c["package"]+"@"+c["version_requirement"] for c in INVENTORY}}}),encoding="utf-8")
        fetch=root/"fetch"
        shutil.copytree(original,fetch,ignore=shutil.ignore_patterns(".git"))
        manifest=fetch/"Cargo.toml"
        old=manifest.read_text(encoding="utf-8")
        manifest.write_text(old.replace("[dependencies]","[dependencies]\n"+deps,1) if "[dependencies]" in old else old+"\n[dependencies]\n"+deps,encoding="utf-8")
        run("cargo","fetch","--manifest-path",str(manifest),"--target","x86_64-unknown-linux-gnu",timeout=180)
        records=[]
        for i in range(1,4):
            target=root/f"target-{i}"
            shutil.copytree(original,target,ignore=shutil.ignore_patterns(".git"))
            (target/CONTRACT).parent.mkdir(exist_ok=True)
            (target/CONTRACT).write_text(contract,encoding="utf-8")
            before={name:(target/name).read_bytes() for name in ("Cargo.toml","src/lib.rs",CONTRACT)}
            output=root/f"verified-{i}"
            args=["compose-discovered-rust",query,str(target),"--inventory",str(inventory),
                  "--output",str(output),"--target-alias",alias,"--contract-test",CONTRACT,
                  "--registry-cache",str(CACHE),"--exclude-owner","KUNDURUHIMANEESHREDDY",
                  "--api-kind",kind,"--license-reviewed"]
            if scenario=="generic": args.append("--no-default-features")
            result=json.loads(cli(*args,timeout=720).stdout)
            assert result["completed"] and result["discovery"]["function_name"] is None
            integration=result["integration"]
            assert integration["selected_package"]==expected and integration["selected_symbol"]==symbol
            assert integration["tests_passed"] and integration["original_target_unchanged"]
            assert all((target/name).read_bytes()==raw for name,raw in before.items())
            attempts=integration["attempts"]
            if scenario=="cross-repo":
                assert len(attempts)==2 and attempts[0]["package"]=="strsim" and attempts[1]["package"]=="textdistance",attempts
                assert attempts[0]["status"]=="rejected" and "behavioral_failure_reported" in attempts[0]["explanation"],attempts
            assert (output/"composer-cargo-lock-graph.json").is_file()
            proof=json.loads((output/"composer-upstream-crate-evidence.json").read_text(encoding="utf-8"))
            assert proof["network_disabled"] and proof["offline_tests_passed"]
            assert proof["reviewed_archive_verified"] and proof["registry_checksum"]==REVIEWED_PINS[expected+"@"+proof["pinned_version"]]
            if scenario=="generic":
                image_id=run("docker","image","inspect",REVERSE_IMAGE,"--format","{{.Id}}").stdout.strip()
                assert proof["docker_image_id"]==image_id,proof["docker_image_id"]
            row={"trial":i,"scenario":scenario,"target":url,"target_sha":sha,"selected":expected,
                 "selected_symbol":symbol,"attempts":attempts,"live_count":len(result["discovery"]["candidates"]),
                 "cached_candidates":result["cached_reviewed_candidates"],
                 "elapsed_verifier_seconds":proof["elapsed_seconds"],"original_preserved":True}
            print("TRIAL_EVIDENCE "+json.dumps(row),flush=True)
            records.append(row)
        print("EVIDENCE_JSON "+json.dumps({"scenario":scenario,"trials":records,"required":3,"passed":3}),flush=True)

if __name__=="__main__":
    main()
