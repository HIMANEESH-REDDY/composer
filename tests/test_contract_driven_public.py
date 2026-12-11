"""One-command live discovery -> reviewed candidates -> compiler/contract recovery.

No capability alias or requested upstream API name is supplied to the command.
This is bounded, reviewed reuse, not permission to execute arbitrary discoveries.
"""
from __future__ import annotations
import json
import shutil
import tempfile
from pathlib import Path
from test_pinned_public_multifile import CACHE, TARGET_REPOS, cli, clone_exact, run

STRSIM = "https://github.com/rapidfuzz/strsim-rs"
HEX = "https://github.com/RustCrypto/utils"

def candidate(package, version, symbol, repo, commit):
    return dict(package=package, version_requirement=version, public_symbol=symbol,
                upstream_repository=repo, upstream_commit=commit)

INVENTORY = [
    candidate("hex-literal","1.1.0","hex",HEX,"5c88fe4aa935251bb8285b9e8f8c7433c464e833"),
    candidate("strsim","0.11.1","jaro_winkler",STRSIM,"76c5a900e6e12cfc605eee5ab6e36300384c8682"),
    candidate("strsim","0.11.1","jaro",STRSIM,"76c5a900e6e12cfc605eee5ab6e36300384c8682"),
]
REVIEWED_PINS = {'strsim@0.11.1': '7da8b5736845d9f2fcb837ea5d9e2628564b3b043a70948a3f0b778838c5fb4f', 'textdistance@1.1.1': 'aa672c55ab69f787dbc9126cc387dbe57fdd595f585e4524cf89018fa44ab819', 'itertools@0.15.0': '8b4baf93f58d4425749ca49a51c50ebab072c5df6994d08fed93541c331481dc', 'hex-literal@1.1.0': 'e712f64ec3850b98572bffac52e2c6f282b29fe6c5fa6d42334b30be438d95c1'}
CONTRACT = "tests/composer_contract_driven.rs"
SIMILARITY = """use cfg_if::ported_similarity;
#[test] fn oracle() {
    assert_eq!(ported_similarity("abc", "xyz"), 0.0);
    assert_eq!(ported_similarity("abc", "abc"), 1.0);
    assert!(ported_similarity("MARTHA", "MARHTA") > 0.96);
    assert!(ported_similarity("MARTHA", "MARHTA") < 0.962);
}
"""
MACRO = """use cfg_if::ported_hex;
#[test] fn oracle() {
    assert_eq!(ported_hex!("01 aF 80"), [1u8,175,128]);
    assert_eq!(ported_hex!("00" "ff"), [0u8,255]);
}
"""

def main():
    run("docker","image","inspect","rust:1.99-slim")
    with tempfile.TemporaryDirectory(prefix="composer-contract-driven-") as temp:
        root=Path(temp)
        source=root/"original"
        url,sha=TARGET_REPOS["cfg-if"]
        clone_exact(url,sha,source)
        inventory=root/"reviewed-inventory.json"
        inventory.write_text(json.dumps({"schema_version":2,"approved_sources":INVENTORY,"archive_sha256":{k:REVIEWED_PINS[k] for k in {c["package"]+"@"+c["version_requirement"] for c in INVENTORY}}}),encoding="utf-8")
        # Fetch pinned artifacts on a disposable manifest only, never build on host.
        fetch=root/"fetch"
        shutil.copytree(source,fetch,ignore=shutil.ignore_patterns(".git"))
        manifest=fetch/"Cargo.toml"
        old=manifest.read_text(encoding="utf-8")
        deps='strsim = "=0.11.1"\nhex-literal = { version = "=1.1.0", default-features = false }\n'
        manifest.write_text(old.replace("[dependencies]","[dependencies]\n"+deps,1) if "[dependencies]" in old else old+"\n[dependencies]\n"+deps,encoding="utf-8")
        run("cargo","fetch","--manifest-path",str(manifest),"--target","x86_64-unknown-linux-gnu",timeout=180)
        records=[]
        for kind,query,alias,contract,expected in [
            ("scalar","jaro similarity","ported_similarity",SIMILARITY,"jaro_winkler"),
            ("macro","hex-literal","ported_hex",MACRO,"hex"),
        ]:
            target=root/f"{kind}-target"
            shutil.copytree(source,target,ignore=shutil.ignore_patterns(".git"))
            (target/CONTRACT).parent.mkdir(exist_ok=True)
            (target/CONTRACT).write_text(contract,encoding="utf-8")
            before={name:(target/name).read_bytes() for name in ("Cargo.toml","src/lib.rs",CONTRACT)}
            output=root/f"{kind}-out"
            args=["compose-discovered-rust",query,str(target),"--inventory",str(inventory),
                  "--output",str(output),"--target-alias",alias,"--contract-test",CONTRACT,
                  "--registry-cache",str(CACHE),"--exclude-owner","KUNDURUHIMANEESHREDDY",
                  "--api-kind",kind,"--no-default-features"]
            if kind=="scalar": args += ["--target-signature","ported_similarity(&str,&str)->f64"]
            missing_review=cli(*args,require_success=False)
            assert missing_review.returncode!=0 and not output.exists()
            result=json.loads(cli(*args,"--license-reviewed",timeout=720).stdout)
            assert result["completed"] and result["discovery"]["function_name"] is None
            integration=result["integration"]
            assert integration["selected_symbol"]==expected and integration["tests_passed"]
            assert integration["original_target_unchanged"]
            assert all((target/name).read_bytes()==raw for name,raw in before.items())
            attempts=integration["attempts"]
            if kind=="scalar":
                assert len(attempts)==2 and attempts[0]["public_symbol"]=="jaro"
                assert attempts[0]["status"]=="rejected" and attempts[1]["status"]=="verified"
                assert "behavioral_failure_reported" in attempts[0]["explanation"],attempts
            assert (output/"composer-cargo-lock-graph.json").is_file()
            assert (output/"composer-recovery-evidence.json").is_file()
            proof=json.loads((output/"composer-upstream-crate-evidence.json").read_text(encoding="utf-8"))
            assert proof["reviewed_archive_verified"] and proof["reviewed_archive_files_matched"]>0
            assert proof["registry_checksum"]==REVIEWED_PINS[proof["package"]+"@"+proof["pinned_version"]]
            if kind=="scalar":
                assert proof["target_signature"]=="ported_similarity(&str,&str)->f64"
                assert proof["adapter_kind"]=="compiler_checked_explicit_signature"
            row={"kind":kind,"query":query,"selected":expected,"attempts":attempts,
                 "discovery_candidates":len(result["discovery"]["candidates"]),
                 "unreviewed_candidates":result["unreviewed_discovery_count"],
                 "reviewed_candidates":result["reviewed_candidates"],"target_sha":sha,
                 "review_gate":True,"original_preserved":True,"reviewed_archive_verified":True,"matched_files":proof["reviewed_archive_files_matched"]}
            print("CASE_EVIDENCE "+json.dumps(row),flush=True)
            records.append(row)
        print("EVIDENCE_JSON "+json.dumps({"cases":records,"limits":"Reviewed cached API inventory; host Linux tests; no general semantic or freestanding compatibility claim."}),flush=True)

if __name__=="__main__":
    main()
